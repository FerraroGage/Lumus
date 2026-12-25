//! Connects Claude Code in both directions: running it on local models, and
//! offering the local models to it as tools.

use crate::settings::Settings;
use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeStatus {
    pub installed: bool,
    pub version: Option<String>,
    pub path: Option<PathBuf>,
    /// The tools are added and point at the current port and key.
    pub tools_added: bool,
    pub tools_stale: bool,
}

pub fn find() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LUMUS_CLAUDE") {
        return Some(p.into());
    }
    let exe = format!("claude{}", std::env::consts::EXE_SUFFIX);
    // Known places come first: PATH is as old as this process, so it misses a fresh install.
    let mut c: Vec<PathBuf> = vec![];
    if let Some(h) = dirs::home_dir() {
        c.push(h.join(".local").join("bin").join(&exe));
    }
    c.extend(which::which_all("claude").into_iter().flatten());
    if cfg!(windows) {
        if let Some(d) = dirs::config_dir() {
            c.push(d.join("npm").join("claude.cmd"));
        }
        if let Some(d) = dirs::data_local_dir() {
            c.push(d.join("Microsoft").join("WinGet").join("Links").join(&exe));
        }
    }
    c.into_iter().find(|p| p.is_file() && !is_store_link(p))
}

/// The Claude desktop app can put its own `claude.exe` in this folder. It opens a window
/// instead of taking commands.
fn is_store_link(p: &Path) -> bool {
    p.components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case("WindowsApps"))
}

fn run(exe: &Path, args: &[&str]) -> Result<String> {
    let mut c = Command::new(exe);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::proc::hide_window_std(&mut c);
    let mut child = c.spawn().context("Claude Code could not be started")?;
    let read = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut b = vec![];
            let _ = r.map(|mut r| r.read_to_end(&mut b));
            String::from_utf8_lossy(&b).into_owned()
        })
    };
    let out = read(child.stdout.take().map(|r| Box::new(r) as _));
    let err = read(child.stderr.take().map(|r| Box::new(r) as _));
    let began = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if began.elapsed() > Duration::from_secs(30) {
            // The readers are left behind: something it started may still hold the pipes.
            let _ = child.kill();
            let _ = child.wait();
            bail!("Claude Code did not answer. Close it if it is open and try again.");
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    let text = out.join().unwrap_or_default() + &err.join().unwrap_or_default();
    if !status.success() {
        bail!("Claude Code reported: {}", text.trim());
    }
    Ok(text)
}

/// Asking takes a second or more, so the answer is kept until the program changes.
fn version(exe: &Path) -> Option<String> {
    type Known = Option<(PathBuf, Option<SystemTime>, String)>;
    static KNOWN: Mutex<Known> = Mutex::new(None);
    let changed = std::fs::metadata(exe).and_then(|m| m.modified()).ok();
    if let Some((p, t, v)) = KNOWN.lock().as_ref() {
        if p == exe && *t == changed {
            return Some(v.clone());
        }
    }
    let text = run(exe, &["--version"]).ok()?;
    let v = text.split_whitespace().next()?.to_string();
    *KNOWN.lock() = Some((exe.into(), changed, v.clone()));
    Some(v)
}

fn url(s: &Settings) -> String {
    format!("http://127.0.0.1:{}", s.gateway_port)
}

/// What Claude Code keeps in its settings to reach the tools here.
fn entry(s: &Settings) -> Value {
    json!({
        "type": "http",
        "url": format!("{}/mcp", url(s)),
        "headers": {"Authorization": format!("Bearer {}", s.gateway_token)},
    })
}

/// Whether the tools are added, and whether they have the right address and key.
fn added(config: Option<&Path>, s: &Settings) -> (bool, bool) {
    let have = config
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .map(|v| v["mcpServers"]["lumus"].clone())
        .filter(|v| v.is_object());
    let want = entry(s);
    let current = have.as_ref().is_some_and(|h| {
        h["url"] == want["url"] && h["headers"]["Authorization"] == want["headers"]["Authorization"]
    });
    (have.is_some(), current)
}

pub fn status(s: &Settings) -> ClaudeStatus {
    let path = find();
    let (have, current) = added(claude_config().as_deref(), s);
    ClaudeStatus {
        installed: path.is_some(),
        version: path.as_deref().and_then(version),
        path,
        tools_added: current,
        tools_stale: have && !current,
    }
}

fn claude_config() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(d) => Some(PathBuf::from(d).join(".claude.json")),
        None => Some(dirs::home_dir()?.join(".claude.json")),
    }
}

pub fn add_tools(s: &Settings) -> Result<()> {
    let exe = find().context("Claude Code is not installed")?;
    let config = claude_config().context("Your user folder could not be found")?;
    let _ = run(&exe, &["mcp", "remove", "--scope", "user", "lumus"]);
    let r = run(
        &exe,
        &[
            "mcp",
            "add",
            "--scope",
            "user",
            "--transport",
            "http",
            "lumus",
            &format!("{}/mcp", url(s)),
            "--header",
            &format!("Authorization: Bearer {}", s.gateway_token),
        ],
    );
    if added(Some(&config), s).1 {
        return Ok(());
    }
    if let Err(e) = r {
        // The key is part of the command, so the reason must not repeat it.
        let why = format!("{e:#}").replace(&s.gateway_token, "...");
        tracing::warn!("claude mcp add did not work, writing its settings instead: {why}");
    }
    write_entry(&config, Some(entry(s)))
}

/// Changes only our own entry and leaves a file it cannot understand alone.
fn write_entry(config: &Path, entry: Option<Value>) -> Result<()> {
    // Follows a link, or the file behind it would be left out of date.
    let real = std::fs::canonicalize(config).unwrap_or_else(|_| config.into());
    let config = real.as_path();
    let mut v: Value = match std::fs::read(config) {
        Ok(b) => serde_json::from_slice(&b).with_context(|| {
            format!(
                "The settings of Claude Code could not be read: {}",
                config.display()
            )
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e).context("The settings of Claude Code could not be read"),
    };
    let top = v
        .as_object_mut()
        .context("The settings of Claude Code look damaged")?;
    let servers = top.entry("mcpServers").or_insert_with(|| json!({}));
    let servers = servers
        .as_object_mut()
        .context("The settings of Claude Code look damaged")?;
    match entry {
        Some(e) => servers.insert("lumus".into(), e),
        None => servers.shift_remove("lumus"),
    };
    crate::paths::write_atomic(config, &serde_json::to_vec_pretty(&v)?)?;
    Ok(())
}

pub fn remove_tools() -> Result<()> {
    if let Some(exe) = find() {
        if let Err(e) = run(&exe, &["mcp", "remove", "--scope", "user", "lumus"]) {
            tracing::warn!("claude mcp remove: {e:#}");
        }
    }
    let config = claude_config().context("Your user folder could not be found")?;
    if std::fs::read_to_string(&config).is_ok_and(|t| t.contains("\"lumus\"")) {
        write_entry(&config, None)?;
    }
    Ok(())
}

/// Brings an existing connection up to date after the port or key changed. Never adds one.
pub fn repair(s: &Settings) {
    let (have, current) = added(claude_config().as_deref(), s);
    if have && !current {
        match add_tools(s) {
            Ok(()) => tracing::info!("updated the connection in Claude Code"),
            Err(e) => tracing::warn!("could not update the connection in Claude Code: {e:#}"),
        }
    }
}

/// Applies to the one window it is set in. The user's normal Claude Code setup is not touched.
pub fn env(s: &Settings) -> Vec<(&'static str, String)> {
    let m = "lumus-code".to_string();
    vec![
        ("ANTHROPIC_BASE_URL", url(s)),
        ("ANTHROPIC_AUTH_TOKEN", s.gateway_token.clone()),
        ("ANTHROPIC_API_KEY", String::new()),
        ("ANTHROPIC_MODEL", m.clone()),
        ("ANTHROPIC_DEFAULT_OPUS_MODEL", m.clone()),
        ("ANTHROPIC_DEFAULT_SONNET_MODEL", m.clone()),
        ("ANTHROPIC_DEFAULT_HAIKU_MODEL", m.clone()),
        ("ANTHROPIC_DEFAULT_FABLE_MODEL", m.clone()),
        ("CLAUDE_CODE_SUBAGENT_MODEL", m),
        (
            "CLAUDE_CODE_MAX_CONTEXT_TOKENS",
            s.claude_context.to_string(),
        ),
        (
            "CLAUDE_CODE_AUTO_COMPACT_WINDOW",
            s.claude_context.to_string(),
        ),
        (
            "CLAUDE_CODE_MAX_OUTPUT_TOKENS",
            (s.claude_context / 4).clamp(4096, 16384).to_string(),
        ),
        // Both change the start of every request, which would throw away the engine's cache.
        ("CLAUDE_CODE_ATTRIBUTION_HEADER", "0".into()),
        ("CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS", "1".into()),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1".into()),
        ("API_TIMEOUT_MS", "3000000".into()),
    ]
}

pub fn command_text(s: &Settings, shell: &str) -> String {
    let e = env(s);
    let e = e.iter().filter(|(_, v)| !v.is_empty());
    if shell == "powershell" {
        e.map(|(k, v)| format!("$env:{k}=\"{v}\""))
            .chain(["claude".into()])
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        e.map(|(k, v)| format!("export {k}={v}"))
            .chain(["claude".into()])
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub fn launch(s: &Settings, folder: &Path) -> Result<()> {
    let exe = find().context("Claude Code is not installed")?;
    anyhow::ensure!(folder.is_dir(), "That folder no longer exists");
    #[cfg(windows)]
    {
        let mut c = Command::new("cmd");
        use std::os::windows::process::CommandExt;
        c.raw_arg(format!(
            "/K \"title Claude Code on local models & \"{}\"\"",
            exe.display()
        ));
        c.current_dir(folder).envs(env(s));
        crate::proc::open_terminal(&mut c)?;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = &exe;
        bail!("Copy the command below into Terminal instead.");
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for (t, args) in [
            ("x-terminal-emulator", &["-e"][..]),
            ("gnome-terminal", &["--"]),
            ("konsole", &["-e"]),
            ("xterm", &["-e"]),
        ] {
            if which::which(t).is_ok() {
                let mut c = Command::new(t);
                c.args(args).arg(&exe).current_dir(folder).envs(env(s));
                crate::proc::open_terminal(&mut c)?;
                return Ok(());
            }
        }
        bail!("No terminal program was found. Copy the command and run it yourself.");
    }
    #[allow(unreachable_code)]
    Ok(())
}

/// Opens a visible window running Anthropic's own installer.
pub fn install() -> Result<()> {
    #[cfg(windows)]
    {
        let mut c = Command::new("powershell");
        c.args([
            "-NoExit",
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "irm https://claude.ai/install.ps1 | iex",
        ]);
        crate::proc::open_terminal(&mut c)?;
        Ok(())
    }
    #[cfg(not(windows))]
    bail!("Run this in a terminal: curl -fsSL https://claude.ai/install.sh | bash")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_sets_the_address_and_key() {
        let s = Settings {
            gateway_token: "pl-abc".into(),
            ..Default::default()
        };
        let t = command_text(&s, "powershell");
        assert!(t.contains("$env:ANTHROPIC_BASE_URL=\"http://127.0.0.1:4517\""));
        assert!(t.contains("$env:ANTHROPIC_AUTH_TOKEN=\"pl-abc\""));
        assert!(t.ends_with("\nclaude"));
    }

    #[test]
    fn keeps_everything_else_in_its_settings() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join(".claude.json");
        let mut s = Settings {
            gateway_token: "pl-abc".into(),
            ..Default::default()
        };
        write_entry(&f, Some(entry(&s))).unwrap();
        assert_eq!(added(Some(&f), &s), (true, true));

        std::fs::write(
            &f,
            r#"{"theme":"dark","mcpServers":{"other":{"url":"x"}},"n":1}"#,
        )
        .unwrap();
        assert_eq!(added(Some(&f), &s), (false, false));
        write_entry(&f, Some(entry(&s))).unwrap();
        s.gateway_port += 1;
        assert_eq!(added(Some(&f), &s), (true, false), "the port has moved");
        write_entry(&f, None).unwrap();
        let v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!(
            v,
            json!({"theme":"dark","mcpServers":{"other":{"url":"x"}},"n":1})
        );

        std::fs::write(&f, "{ broken").unwrap();
        assert!(write_entry(&f, Some(entry(&s))).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{ broken");
    }

    #[test]
    fn the_desktop_app_is_not_claude_code() {
        assert!(is_store_link(Path::new(
            "/u/Microsoft/WindowsApps/claude.exe"
        )));
        assert!(!is_store_link(Path::new("/u/.local/bin/claude.exe")));
    }
}
