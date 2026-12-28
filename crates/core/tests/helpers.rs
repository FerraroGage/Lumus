//! The newer abilities of the chat, against the stand-in engine.

use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use lumus_core::catalog::Role;
use lumus_core::services::Use;
use lumus_core::store::{load_chat, search_chats, Chat, Message, Part};
use lumus_core::{Core, Event, Route};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

struct World {
    dir: tempfile::TempDir,
    core: Arc<Core>,
    rx: UnboundedReceiver<Event>,
}

fn engine() -> PathBuf {
    let name = format!("stand_in_engine{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .unwrap()
        .ancestors()
        .map(|d| d.join("examples").join(&name))
        .find(|p| p.is_file())
        .expect("the stand-in engine is built with the tests")
}

/// Two chat models of different size, as on a PC with a small and a big one.
async fn world() -> World {
    if std::env::var_os("SHOW").is_some() {
        let _ = tracing_subscriber::fmt().with_test_writer().with_max_level(tracing::Level::DEBUG).try_init();
    }
    for k in ["LUMUS_TEXT_ENGINE", "LUMUS_IMAGE_ENGINE", "LUMUS_SPEECH_ENGINE"] {
        std::env::set_var(k, engine());
    }
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = unbounded_channel();
    let core = Core::new(dir.path().join("data"), move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    for (n, size) in [("little.gguf", 10_000), ("large.gguf", 900_000)] {
        let p = dir.path().join(n);
        std::fs::write(&p, vec![0u8; size]).unwrap();
        core.add_file(p, Role::Chat).unwrap();
    }
    let mut s = core.settings();
    s.conductor = Some("my-file-little".into());
    s.sizes.on = false;
    core.set_settings(s).await.unwrap();
    World { dir, core, rx }
}

impl World {
    async fn finish(&mut self, chat: &Chat) -> Message {
        loop {
            let e = tokio::time::timeout(Duration::from_secs(30), self.rx.recv()).await.expect("turn hangs").unwrap();
            let (c, message) = match e {
                Event::Part { part: Part::Tool { id, status, .. }, .. } if status == "waiting" => {
                    self.core.answer(&id, lumus_core::Decision::Allow);
                    continue;
                }
                Event::TurnDone { chat, message, .. } => (chat, message),
                _ => continue,
            };
            if c == chat.id {
                while self.core.busy().contains(&c) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                return message;
            }
        }
    }
    async fn ask(&mut self, chat: Option<&str>, text: &str, route: Option<Route>) -> (Chat, Message) {
        let c = self.core.send(chat.map(String::from), text.into(), vec![], None, route).unwrap();
        let m = self.finish(&c).await;
        (c, m)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn remembers_across_chats_and_looks_into_files() {
    let mut w = world().await;
    let (_, m) = w.ask(None, "Please remember that my dog is called Biscuit", None).await;
    assert!(matches!(&m.parts[0], Part::Tool { title, status, .. } if title.contains("biscuit") && status == "done"), "{m:?}");
    let (_, m) = w.ask(None, "What do you know about me?", None).await;
    assert!(m.text().contains("- my dog is called biscuit"), "{}", m.text());

    let notes = w.dir.path().join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    std::fs::write(notes.join("history.md"), "The canal opened in 1914.").unwrap();
    let mut s = w.core.settings();
    s.shelf = vec![notes];
    s.memory = false;
    w.core.set_settings(s).await.unwrap();
    let (_, m) = w.ask(None, "When did it open? It is in my notes", None).await;
    assert!(m.text().contains("From history.md:") && m.text().contains("1914"), "{}", m.text());
    let (_, m) = w.ask(None, "What do you know about me?", None).await;
    assert!(!m.text().contains("biscuit"), "memory is off");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_small_and_a_big_model_share_the_work() {
    let mut w = world().await;
    let mut s = w.core.settings();
    s.sizes.on = true;
    s.sizes.quick = Some("my-file-little".into());
    s.sizes.strong = Some("my-file-large".into());
    w.core.set_settings(s).await.unwrap();
    let (c, m) = w.ask(None, "Hello there", None).await;
    let little = m.model.clone().unwrap();
    let st = m.stats.unwrap();
    assert!(st.speed > 1.0 && st.tokens > 0, "{st:?}");
    // The user can ask for a certain one, and long texts go to the big one.
    let c = w.core.retry(&c.id, None, Some("my-file-large".into())).unwrap();
    let m = w.finish(&c).await;
    assert_ne!(m.model.as_ref(), Some(&little));
    let (_, m) = w.ask(None, &"A long story. ".repeat(500), None).await;
    assert_ne!(m.model.as_ref(), Some(&little));
}

#[tokio::test(flavor = "multi_thread")]
async fn compares_models() {
    let mut w = world().await;
    let (_, m) = w.ask(None, "Which season is best?", Some(Route::Compare)).await;
    let all: Vec<_> = m
        .parts
        .iter()
        .filter_map(|p| match p {
            Part::Step { title, output, status, model, .. } => Some((title.clone(), output.clone(), status.clone(), model.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(all.len(), 2, "{m:?}");
    assert!(all.iter().all(|s| s.1 == "Good evening. Dinner is ready." && s.2 == "done" && s.3.contains("words a second")), "{all:?}");
    assert_ne!(all[0].0, all[1].0);
}

#[tokio::test(flavor = "multi_thread")]
async fn changes_copies_and_finds_chats() {
    let mut w = world().await;
    let f = w.dir.path().join("list.txt");
    std::fs::write(&f, "eggs, flour").unwrap();
    let c = w.core.send(None, "Bake a cake".into(), vec![f], None, Some(Role::Chat.into())).unwrap();
    w.finish(&c).await;
    w.ask(Some(&c.id), "And a pie", Some(Role::Chat.into())).await;
    let copy = w.core.fork(&c.id, &c.messages[0].id).unwrap();
    assert_eq!((copy.messages.len(), copy.title.as_str()), (1, "Bake a cake (copy)"));
    let new = w.core.edit(&c.id, &c.messages[0].id, "Bake bread").unwrap();
    assert_eq!((new.messages.len(), new.title.as_str()), (1, "Bake bread"));
    assert!(matches!(new.messages[0].parts[0], Part::Attachment { .. }), "keeps the file");
    w.finish(&new).await;
    lumus_core::store::delete_chat(&w.core.paths, &c.id).unwrap();
    let copy = load_chat(&w.core.paths, &copy.id).unwrap();
    assert!(matches!(&copy.messages[0].parts[0], Part::Attachment { path, .. } if path.is_file()));
    assert_eq!(search_chats(&w.core.paths, "bake cake").len(), 1);

    let p = w.core.paste_image(b"\x89PNG picture", "png").unwrap();
    assert!(p.is_file());
    assert!(w.core.paste_image(b"x", "../exe").is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn gets_ready_and_finds_the_quickest_way() {
    let w = world().await;
    w.core.get_ready(None).await;
    assert_eq!(w.core.stage.current().len(), 1);
    let t = w.core.tune("my-file-little").await.unwrap();
    assert!(t.after.write >= t.before.write);
    assert!(w.core.overview().models.iter().any(|m| m.tuned.is_some()));
}

/// A service on this PC that answers until it has had enough.
async fn service(limit: u32) -> (String, Arc<AtomicU32>) {
    let asked = Arc::new(AtomicU32::new(0));
    let n = asked.clone();
    let app = Router::new()
        .route("/v1/models", get(|| async { Json(json!({"data": [{"id": "auto"}, {"id": "whisper-1"}]})) }))
        .route(
            "/v1/chat/completions",
            post(move |Json(q): Json<Value>| async move {
                assert!(q.get("id_slot").is_none() && q.get("chat_template_kwargs").is_none(), "{q}");
                if q.get("response_format").is_some() {
                    return (StatusCode::BAD_REQUEST, "no formats here").into_response();
                }
                if n.fetch_add(1, Ordering::SeqCst) >= limit {
                    return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "3000")], "enough").into_response();
                }
                let words = if q.to_string().contains("in this shape") { "```json\n{\"route\": \"chat\", \"prompt\": \"\"}\n```" } else { "From far away." };
                let a = json!({"choices": [{"delta": {"content": words}, "finish_reason": "stop"}]});
                ([("content-type", "text/event-stream")], format!("data: {a}\n\ndata: [DONE]\n\n")).into_response()
            }),
        );
    let l = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("http://{}/v1", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await });
    (url, asked)
}

#[tokio::test(flavor = "multi_thread")]
async fn free_services_answer_until_they_are_used_up() {
    let mut w = world().await;
    let (url, asked) = service(2).await;
    w.core.join_service("freellmapi", None, Some(url)).await.unwrap();
    let s = w.core.settings();
    assert_eq!((s.services[0].model.as_str(), s.services[0].models.len()), ("auto", 1));
    let (_, m) = w.ask(None, "Hello", None).await;
    assert_eq!(m.text(), "Good evening. Dinner is ready.", "nothing leaves this PC by itself");
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    let mut s = w.core.settings();
    s.cloud = Use::All;
    w.core.set_settings(s).await.unwrap();
    let (_, m) = w.ask(None, "Hello", None).await;
    assert_eq!((m.text().as_str(), m.model.as_deref()), ("From far away.", Some("FreeLLMAPI (auto)")));
    let (_, m) = w.ask(None, "Hello", None).await;
    assert_eq!(m.text(), "Good evening. Dinner is ready.", "a model here takes over");
    assert!(w.core.services().iter().any(|s| s.resting.is_some()));
    w.core.leave_service("freellmapi").await.unwrap();
    assert_eq!(w.core.settings().cloud, Use::Picked);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_connects_with_the_code() {
    let w = world().await;
    w.core.start();
    let mut s = w.core.settings();
    s.phone.on = true;
    w.core.set_settings(s).await.unwrap();
    let mut link = None;
    for _ in 0..100 {
        link = w.core.phone_view().link;
        if link.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let link = link.expect("the door opens");
    assert!(w.core.phone_view().code.unwrap().starts_with("<svg"));
    let u = reqwest::Url::parse(&link).unwrap();
    let get = |k: &str| u.query_pairs().find(|p| p.0 == k).map(|p| p.1.into_owned()).unwrap_or_default();
    let port = get("lan").split(',').next().unwrap().rsplit(':').next().unwrap().to_string();
    let base = format!("https://127.0.0.1:{port}");
    // The phone checks the certificate against the code; here it is enough that there is one.
    let http = reqwest::Client::builder().danger_accept_invalid_certs(true).build().unwrap();
    let no = http.get(format!("{base}/lumus/info")).bearer_auth("wrong").send().await.unwrap();
    assert_eq!(no.status(), 401);
    assert_eq!(http.get(format!("{base}/v1/models")).bearer_auth(get("key")).send().await.unwrap().status(), 404, "nothing else is behind this door");
    let i: Value = http.get(format!("{base}/lumus/info")).bearer_auth(get("key")).header("x-lumus-phone", "Pixel").send().await.unwrap().json().await.unwrap();
    assert_eq!((i["app"].as_str(), i["pc"].as_bool(), i["models"].as_array().map(Vec::len)), (Some("lumus-remote"), Some(true), Some(2)));
    assert_eq!(w.core.phone_view().name.as_deref(), Some("Pixel"));
    let job = format!("{base}/lumus/jobs/abcdefgh1");
    let body = json!({"path": "/v1/chat/completions", "body": {"stream": true, "messages": [{"role": "user", "content": "Hello"}], "chat_template_kwargs": {"enable_thinking": false}}});
    for _ in 0..2 {
        assert!(http.post(&job).bearer_auth(get("key")).json(&body).send().await.unwrap().status().is_success());
    }
    let (mut at, mut all) = (0, String::new());
    loop {
        let p: Value = http.get(format!("{job}?at={at}&wait=5")).bearer_auth(get("key")).send().await.unwrap().json().await.unwrap();
        all.push_str(p["text"].as_str().unwrap());
        at = p["at"].as_u64().unwrap();
        if p["done"] == true {
            assert_eq!(p["status"], 200);
            break;
        }
    }
    assert!(all.contains("Dinner") && all.contains("[DONE]"), "{all}");
    w.core.new_phone_key().unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!w.core.phone_view().link.unwrap_or_default().contains(&get("key")));
}
