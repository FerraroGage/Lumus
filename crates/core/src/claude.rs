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
    /// Also true with only the Claude desktop app, which has no command to start.
    pub can_add: bool,
    /// The tools are added and start this copy of the app.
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
    // The desktop app keeps a complete Claude Code of its own.
    c.extend(inside_desktop_app());
    c.retain(|p| p.is_file() && !is_desktop_app(p));
    // Something else can be called claude, or be broken, so the first one that answers wins.
    let good = c.iter().find(|p| version(p).is_some()).cloned();
    good.or_else(|| c.into_iter().next())
}

fn inside_desktop_app() -> Vec<PathBuf> {
    let list = |d: PathBuf| std::fs::read_dir(d).into_iter().flatten().flatten();
    let mut homes: Vec<PathBuf> = [dirs::config_dir(), dirs::data_local_dir()]
        .into_iter()
        .flatten()
        .map(|d| d.join("Claude"))
        .collect();
    if let Some(d) = dirs::data_local_dir() {
        // From the Store, or installed like it, its files are moved here.
        homes.extend(
            list(d.join("Packages"))
                .filter(|p| p.file_name().to_string_lossy().starts_with("Claude_"))
                .map(|p| p.path().join("LocalCache").join("Roaming").join("Claude")),
        );
    }
    newest_first(homes)
}

fn newest_first(homes: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut all: Vec<(semver::Version, PathBuf)> = homes
        .into_iter()
        .flat_map(|h| std::fs::read_dir(h.join("claude-code")))
        .flat_map(|d| d.flatten())
        .filter_map(|v| {
            let n = semver::Version::parse(&v.file_name().to_string_lossy()).ok()?;
            let exe = format!("claude{}", std::env::consts::EXE_SUFFIX);
            Some((n, v.path().join(exe)))
        })
        .collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all.into_iter().map(|v| v.1).collect()
}

/// The Claude desktop app can put its own `claude.exe` in this folder. It opens a window
/// instead of taking commands.
fn is_desktop_app(p: &Path) -> bool {
    p.components().any(|c| {
        let c = c.as_os_str();
        c.eq_ignore_ascii_case("WindowsApps") || c.eq_ignore_ascii_case("AnthropicClaude")
    })
}

fn run(exe: &Path, args: &[&str]) -> Result<String> {
    let (ok, text) = output(exe, args)?;
    if !ok {
        bail!("Claude Code reported: {}", text.trim());
    }
    Ok(text)
}

fn output(exe: &Path, args: &[&str]) -> Result<(bool, String)> {
    let mut c = Command::new(exe);
    c.args(args)
        .env_remove("ANTHROPIC_BASE_URL")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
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
    Ok((status.success(), text))
}

/// Whether Claude Code is signed in, if this version can tell.
pub fn signed_in(exe: &Path) -> Option<bool> {
    let (_, text) = output(exe, &["auth", "status"]).ok()?;
    let v: Value = serde_json::from_str(text.get(text.find('{')?..=text.rfind('}')?)?).ok()?;
    v["loggedIn"].as_bool()
}

/// Opens a window for signing in, which leads on to the browser.
pub fn sign_in(exe: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("cmd");
        c.raw_arg(format!(
            "/C \"title Sign in to Claude Code & \"{}\" auth login\"",
            exe.display()
        ));
        crate::proc::spawn_detached(&mut c)?;
        Ok(())
    }
    #[cfg(not(windows))]
    bail!(
        "Claude Code is not signed in. Run this in a terminal: \"{}\" auth login",
        exe.display()
    )
}

/// Starts the connection the way Claude Code does and asks for the tools, so a problem shows
/// up here and not later in Claude.
pub fn test_tools() -> Result<usize> {
    use std::io::{BufRead, BufReader, Write};
    let mut c = Command::new(std::env::current_exe()?);
    c.arg("--mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::proc::hide_window_std(&mut c);
    let mut child = c.spawn().context("Lumus could not start its connection")?;
    let mut to = child.stdin.take().expect("piped");
    let from = child.stdout.take().expect("piped");
    let q = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}});
    let _ = to.write_all(format!("{q}\n").as_bytes());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut l = String::new();
        let _ = BufReader::new(from).read_line(&mut l);
        let _ = tx.send(l);
    });
    let l = rx.recv_timeout(Duration::from_secs(20)).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    let v: Value = serde_json::from_str(&l)
        .context("Lumus did not answer its own test. A virus scanner may be blocking it.")?;
    match v["result"]["tools"].as_array() {
        Some(t) => Ok(t.len()),
        None => bail!(
            "{}",
            v["error"]["message"]
                .as_str()
                .unwrap_or("Lumus answered in an unknown way")
        ),
    }
}

/// Asking takes a second or more, so the answer is kept until the program changes.
fn version(exe: &Path) -> Option<String> {
    type Known = Vec<(PathBuf, Option<SystemTime>, String)>;
    static KNOWN: Mutex<Known> = Mutex::new(vec![]);
    let changed = std::fs::metadata(exe).and_then(|m| m.modified()).ok();
    if let Some(k) = KNOWN.lock().iter().find(|k| k.0 == exe && k.1 == changed) {
        return Some(k.2.clone());
    }
    let text = run(exe, &["--version"]).ok()?;
    let v = text
        .split_whitespace()
        .next()
        .filter(|_| text.contains("Claude Code"))?;
    let v = v.to_string();
    let mut known = KNOWN.lock();
    known.retain(|k| k.0 != exe);
    known.push((exe.into(), changed, v.clone()));
    Some(v)
}

fn url(s: &Settings) -> String {
    format!("http://127.0.0.1:{}", s.gateway_port)
}

/// What Claude Code keeps in its settings: it starts this program itself, so it needs neither
/// the port nor the key.
fn entry(exe: &Path) -> Value {
    json!({"type": "stdio", "command": exe, "args": ["--mcp"], "env": {}})
}

fn read_config() -> Option<Value> {
    serde_json::from_slice(&std::fs::read(claude_config()?).ok()?).ok()
}

/// Our own entry, and whether it starts this copy of the app.
fn added(config: Option<&Value>, exe: &Path) -> (Option<Value>, bool) {
    let have = config
        .map(|v| v["mcpServers"]["lumus"].clone())
        .filter(|v| v.is_object());
    let want = entry(exe);
    let current = have
        .as_ref()
        .is_some_and(|h| h["command"] == want["command"] && h["args"] == want["args"]);
    (have, current)
}

pub fn status() -> ClaudeStatus {
    let path = find();
    let config = read_config();
    let exe = std::env::current_exe().unwrap_or_default();
    let (have, current) = added(config.as_ref(), &exe);
    ClaudeStatus {
        installed: path.is_some(),
        can_add: path.is_some() || config.is_some(),
        version: path.as_deref().and_then(version),
        path,
        tools_added: current,
        tools_stale: have.is_some() && !current,
    }
}

fn claude_config() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(d) => Some(PathBuf::from(d).join(".claude.json")),
        None => Some(dirs::home_dir()?.join(".claude.json")),
    }
}

const NO_CLAUDE: &str = "Claude Code was not found on this PC";

pub fn add_tools() -> Result<()> {
    let exe = std::env::current_exe()?;
    let config = claude_config().context(NO_CLAUDE)?;
    let Some(claude) = find() else {
        // The desktop app has no command to add tools with, but reads the same file.
        anyhow::ensure!(config.is_file(), NO_CLAUDE);
        return write_entry(&config, Some(entry(&exe)));
    };
    let _ = run(&claude, &["mcp", "remove", "--scope", "user", "lumus"]);
    let me = exe.to_string_lossy();
    let r = run(
        &claude,
        &["mcp", "add", "--scope", "user", "lumus", "--", &me, "--mcp"],
    );
    if added(read_config().as_ref(), &exe).1 {
        return Ok(());
    }
    if let Err(e) = r {
        tracing::warn!("claude mcp add did not work, writing its settings instead: {e:#}");
    }
    write_entry(&config, Some(entry(&exe)))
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
    let config = claude_config().context(NO_CLAUDE)?;
    if std::fs::read_to_string(&config).is_ok_and(|t| t.contains("\"lumus\"")) {
        write_entry(&config, None)?;
    }
    Ok(())
}

/// Older versions were added by address and key, which stop working when those change. A
/// connection to another copy of the app is left alone.
pub fn repair() {
    let have = added(read_config().as_ref(), Path::new("")).0;
    if have.is_some_and(|h| h["url"].is_string()) {
        match add_tools() {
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
        crate::proc::spawn_detached(&mut c)?;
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
                crate::proc::spawn_detached(&mut c)?;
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
        crate::proc::spawn_detached(&mut c)?;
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
        let old = r#"{"z":1.5,"mcpServers":{"other":{"command":"x"}},"a":{"b":[1]}}"#;
        std::fs::write(&f, old).unwrap();
        let read = || serde_json::from_slice::<Value>(&std::fs::read(&f).unwrap()).unwrap();
        let me = Path::new("lumus");
        assert!(added(Some(&read()), me).0.is_none());
        write_entry(&f, Some(entry(me))).unwrap();
        assert!(added(Some(&read()), me).1);
        assert!(!added(Some(&read()), Path::new("moved")).1);
        write_entry(&f, None).unwrap();
        assert_eq!(read().to_string(), old);

        std::fs::write(&f, "{ broken").unwrap();
        assert!(write_entry(&f, Some(entry(me))).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{ broken");
    }

    #[test]
    fn finds_the_newest_one_in_the_desktop_app() {
        let d = tempfile::tempdir().unwrap();
        for v in ["2.1.9", "2.1.41", "tmp"] {
            std::fs::create_dir_all(d.path().join("claude-code").join(v)).unwrap();
        }
        let l = newest_first(vec![d.path().join("missing"), d.path().into()]);
        assert_eq!(l.len(), 2);
        assert!(l[0].parent().unwrap().ends_with("2.1.41"));
    }

    #[test]
    fn the_desktop_app_is_not_claude_code() {
        assert!(is_desktop_app(Path::new(
            "/u/Microsoft/WindowsApps/claude.exe"
        )));
        assert!(!is_desktop_app(Path::new("/u/.local/bin/claude.exe")));
    }
}
