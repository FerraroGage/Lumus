//! Borrowing a graphics card, with the real program for the other computer in front of the
//! stand-in engine.

use lumus_core::catalog::Role;
use lumus_core::store::{Message, Part};
use lumus_core::{Core, Decision, Event, Route};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

struct Other {
    child: Child,
    link: String,
}

impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn other_computer(dir: &std::path::Path) -> Other {
    start(dir, &[])
}

fn start(dir: &std::path::Path, more: &[&str]) -> Other {
    let name = format!("stand_in_engine{}", std::env::consts::EXE_SUFFIX);
    let engine = std::env::current_exe()
        .unwrap()
        .ancestors()
        .map(|d| d.join("examples").join(&name))
        .find(|p| p.is_file())
        .expect("the stand-in engine is built with the tests");
    let model = dir.join("far.gguf");
    std::fs::write(&model, "weights").unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../remote/lumus_remote.py");
    let python = if cfg!(windows) { "python" } else { "python3" };
    let mut child = Command::new(python)
        .arg(script)
        .arg("--model")
        .arg(model)
        .arg("--engine")
        .arg(engine)
        .args(["--cpu", "--no-tunnel", "--name", "Far model"])
        .args(more)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .expect("Python is needed for this test");
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let link = lines
        .by_ref()
        .map_while(Result::ok)
        .find(|l| l.starts_with("lumus://"))
        .expect("it shows a link");
    // It goes on talking, and would end if nobody listened.
    std::thread::spawn(move || lines.count());
    Other { child, link }
}

/// A PC without any model of its own.
fn world() -> (tempfile::TempDir, Arc<Core>, UnboundedReceiver<Event>) {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = unbounded_channel();
    let core = Core::new(dir.path().join("data"), move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    (dir, core, rx)
}

async fn turn(core: &Arc<Core>, rx: &mut UnboundedReceiver<Event>, ask: &str) -> Message {
    let c = core
        .send(None, ask.into(), vec![], None, Some(Route::One(Role::Chat)))
        .unwrap();
    loop {
        let e = tokio::time::timeout(Duration::from_secs(30), rx.recv())
            .await
            .expect("turn hangs")
            .unwrap();
        match e {
            Event::Part {
                part: Part::Tool { id, status, .. },
                ..
            } if status == "waiting" => core.answer(&id, Decision::Allow),
            Event::TurnDone { chat, message, .. } if chat == c.id => return message,
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_far_model_answers_for_a_pc_without_models() {
    let (dir, core, mut rx) = world();
    assert!(core.pick(Role::Chat).is_err());
    let mut other = other_computer(dir.path());

    let wrong = other.link.replace("&key=", "&key=0");
    let e = core.connect_remote(&wrong).await.unwrap_err();
    assert!(e.to_string().contains("does not accept"), "{e}");
    assert!(core.settings().remote_url.is_none(), "nothing is kept");

    let i = core.connect_remote(&other.link).await.unwrap();
    assert_eq!(i.model, "Far model");
    let m = turn(&core, &mut rx, "How do heat pumps work?").await;
    assert!(m.text().contains("the answer** é to that."), "{}", m.text());
    assert_eq!(m.model.as_deref(), Some("Far model"));
    let key = other.link.split("key=").nth(1).unwrap();
    let saved = std::fs::read_to_string(core.paths.settings()).unwrap();
    assert!(!saved.contains(key), "the key is not in plain sight");

    // It ends. The app says so once and then stops counting on it.
    other.child.kill().unwrap();
    *core.remote_patience.lock() = Duration::from_millis(500);
    let m = turn(&core, &mut rx, "Still there?").await;
    let said = serde_json::to_string(&m).unwrap();
    assert!(said.contains("stopped answering"), "{said}");
    let o = core.overview();
    assert!(!o.remote.unwrap().up);
    assert!(core.pick(Role::Chat).is_err());
    assert!(
        core.stop_remote().await.is_err(),
        "it says when it cannot be stopped"
    );
    core.disconnect_remote().unwrap();
    assert!(core.overview().remote.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_card_is_given_back_from_here_or_when_nobody_asks() {
    let (dir, core, _rx) = world();
    let mut other = other_computer(dir.path());
    assert_eq!(core.connect_remote(&other.link).await.unwrap().idle, 30.0);
    core.stop_remote().await.unwrap();
    assert!(core.overview().remote.is_none());
    ends(&mut other.child).await;
    let mut idle = start(dir.path(), &["--idle", "0.03"]);
    ends(&mut idle.child).await;
}

async fn ends(c: &mut Child) {
    for _ in 0..150 {
        if c.try_wait().unwrap().is_some() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("it goes on");
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_code_can_use_it_and_stopping_reaches_it() {
    let (dir, core, _rx) = world();
    let other = other_computer(dir.path());
    core.connect_remote(&other.link).await.unwrap();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let app = lumus_core::gateway::router(core.clone());
    tokio::spawn(async move { axum::serve(l, app).await });
    let key = core.settings().gateway_token;
    let ask = |words: &str, path: &str| {
        let q = json!({"model": "lumus-code", "stream": true, "messages": [{"role": "user", "content": words}]});
        core.local
            .post(format!("{base}{path}"))
            .bearer_auth(&key)
            .json(&q)
            .send()
    };
    let t = ask("take your time", "/v1/messages").await.unwrap();
    let t = t.text().await.unwrap();
    assert!(
        t.starts_with("event: ping\n") && t.contains("message_stop"),
        "{t}"
    );
    let t = ask("take your time and fail", "/v1/messages")
        .await
        .unwrap();
    assert!(t.text().await.unwrap().contains("too long"));
    let r: Value = ask("hi", "/v1/messages/count_tokens")
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r["input_tokens"], 7);

    // Hanging up in the middle does not hold up the next one.
    let slow = ask("take your time", "/v1/messages");
    assert!(tokio::time::timeout(Duration::from_secs(1), slow)
        .await
        .is_err());
    let began = Instant::now();
    let r = ask("hi", "/v1/messages").await.unwrap();
    assert_eq!(r.status(), 200);
    assert!(began.elapsed() < Duration::from_secs(3));
}
