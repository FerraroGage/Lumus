//! Connects Claude Code in both directions: running it on local models, and
//! offering the local models to it as tools.

use crate::settings::Settings;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;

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
    if let Ok(p) = which::which("claude") {
        return Some(p);
    }
    let home = dirs::home_dir()?;
    let mut c = vec![home
        .join(".local/bin")
        .join(format!("claude{}", std::env::consts::EXE_SUFFIX))];
    if let Some(d) = dirs::config_dir() {
        c.push(d.join("npm").join("claude.cmd"));
    }
    c.into_iter().find(|p| p.is_file())
}

fn run(exe: &Path, args: &[&str]) -> Result<String> {
    let mut c = Command::new(exe);
    c.args(args);
    crate::proc::hide_window_std(&mut c);
    let o = c.output().context("Claude Code could not be started")?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    if !o.status.success() {
        bail!("Claude Code reported: {}", text.trim());
    }
    Ok(text)
}

fn url(s: &Settings) -> String {
    format!("http://127.0.0.1:{}", s.gateway_port)
}

pub fn status(s: &Settings) -> ClaudeStatus {
    let path = find();
    let version = path
        .as_deref()
        .and_then(|p| run(p, &["--version"]).ok())
        .map(|v| v.split_whitespace().next().unwrap_or("").to_string());
    let entry = claude_config()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .map(|v| v["mcpServers"]["lumus"].clone())
        .filter(|v| v.is_object());
    let current = entry.as_ref().is_some_and(|e| {
        e["url"] == format!("{}/mcp", url(s))
            && e["headers"]["Authorization"] == format!("Bearer {}", s.gateway_token)
    });
    ClaudeStatus {
        installed: path.is_some(),
        version,
        path,
        tools_added: current,
        tools_stale: entry.is_some() && !current,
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
    let _ = run(&exe, &["mcp", "remove", "--scope", "user", "lumus"]);
    run(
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
    )?;
    Ok(())
}

pub fn remove_tools() -> Result<()> {
    let exe = find().context("Claude Code is not installed")?;
    run(&exe, &["mcp", "remove", "--scope", "user", "lumus"])?;
    Ok(())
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
}
