//! Asks Claude through the Claude Code that is installed and signed in on this PC.

use super::ToolInfo;
use crate::{claude, proc, tools};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

pub async fn check() -> Result<()> {
    let look = || async {
        tokio::task::spawn_blocking(|| {
            let exe = claude::find()?;
            let ok = claude::signed_in(&exe);
            Some((exe, ok))
        })
        .await
        .ok()
        .flatten()
    };
    let Some((exe, ok)) = look().await else {
        bail!("Claude Code is not installed on this PC. Press Connect under Claude Code to get it.")
    };
    // Versions that cannot tell are tried when there is a question.
    if ok != Some(false) {
        return Ok(());
    }
    claude::sign_in(&exe)?;
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_secs(4)).await;
        if matches!(look().await, Some((_, Some(true)))) {
            return Ok(());
        }
    }
    bail!("Claude Code is not signed in yet. Finish signing in and press Connect again.")
}

pub fn tool_list() -> Vec<ToolInfo> {
    vec![ToolInfo {
        name: "ask_claude".into(),
        about: "Send a question to Claude, a much stronger model on the internet, and get the answer. It knows nothing about this conversation, so include everything it needs.".into(),
        schema: json!({"type": "object", "properties": {"question": {"type": "string"}}, "required": ["question"]}),
        free: false,
    }]
}

pub async fn ask(question: &str, cancel: &CancellationToken) -> Result<String> {
    let exe = claude::find().context("Claude Code is not installed on this PC.")?;
    // An empty folder and no tools: this is a question, not a job on this PC.
    let dir = std::env::temp_dir().join("lumus-claude");
    std::fs::create_dir_all(&dir)?;
    let mut cmd = Command::new(exe);
    cmd.args([
        "-p",
        "--output-format",
        "json",
        "--no-session-persistence",
        "--strict-mcp-config",
        "--tools",
        "",
    ])
    .current_dir(&dir)
    .env_remove("ANTHROPIC_BASE_URL")
    .env_remove("ANTHROPIC_AUTH_TOKEN")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    proc::prepare(&mut cmd);
    let mut child = cmd.spawn().context("Claude Code could not be started.")?;
    let mut to = child.stdin.take().expect("piped");
    // The question goes in this way because command lines are short on Windows and visible to others.
    to.write_all(question.as_bytes()).await?;
    drop(to);
    let o = tokio::select! {
        _ = cancel.cancelled() => bail!("stopped"),
        _ = tokio::time::sleep(Duration::from_secs(300)) => bail!("Claude did not answer within five minutes."),
        o = child.wait_with_output() => o?,
    };
    let text = String::from_utf8_lossy(&o.stdout);
    let v: Value = text
        .trim()
        .lines()
        .last()
        .and_then(|l| serde_json::from_str(l).ok())
        .unwrap_or_default();
    let said = v["result"].as_str().unwrap_or("").trim();
    if !o.status.success() || v["is_error"] == true || said.is_empty() {
        let why = if said.is_empty() {
            String::from_utf8_lossy(&o.stderr).trim().to_string()
        } else {
            said.to_string()
        };
        tracing::warn!("claude: {why}");
        bail!("Claude could not answer. {}", tools::shorten(&why, 300));
    }
    Ok(tools::shorten(said, 12_000))
}
