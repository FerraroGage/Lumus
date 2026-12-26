//! Programs that work on a second desktop, where their windows disturb nobody.
#![cfg(windows)]

use lumus_core::{conductor::shell, proc, CancellationToken};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

fn helper() -> PathBuf {
    let dir = std::env::current_exe().unwrap();
    dir.ancestors()
        .map(|d| d.join("examples").join("stand_in_engine.exe"))
        .find(|p| p.is_file())
        .expect("the stand-in engine is built with the tests")
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_on_its_own_desktop() {
    let exe = helper();
    proc::allow_unseen(exe.clone());
    let place = |unseen| {
        let mut c = proc::command(&exe, unseen);
        proc::prepare(&mut c);
        c.arg("--desktop").output()
    };
    let out = |o: std::process::Output| String::from_utf8_lossy(&o.stdout).trim().to_string();
    assert_eq!(out(place(true).await.unwrap()), "LumusUnseen");
    assert_ne!(out(place(false).await.unwrap()), "LumusUnseen");

    let d = tempfile::tempdir().unwrap();
    let never = CancellationToken::new();
    let long = Duration::from_secs(30);
    let o = shell(d.path(), "echo \"a  b\" & exit 3", true, long, &never).await;
    let o = o.unwrap();
    assert!(o.contains("\"a  b\"") && o.contains("exit code 3"), "{o}");

    // Stopping it stops what it started.
    let mut c = proc::command(&exe, true);
    c.arg("--strict-mcp-config")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    proc::prepare(&mut c);
    let mut child = c.spawn().unwrap();
    let mut out = child.stdout.take().unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    child.kill().await.unwrap();
    let mut b = vec![];
    let end = tokio::io::AsyncReadExt::read_to_end(&mut out, &mut b);
    tokio::time::timeout(Duration::from_secs(10), end)
        .await
        .expect("it still runs")
        .unwrap();
}
