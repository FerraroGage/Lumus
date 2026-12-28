//! Whole turns against the stand-in engine, through the same calls the app makes.

use lumus_core::catalog::{Model, Role};
use lumus_core::settings::{EditMode, Thinking};
use lumus_core::store::{Chat, MediaKind, Message, Part};
use lumus_core::{Core, Decision, Doing, Event, Route};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

struct World {
    dir: tempfile::TempDir,
    core: Arc<Core>,
    rx: UnboundedReceiver<Event>,
}

/// Cargo has changed where it puts test programs, so this looks upwards for the examples folder.
fn engine() -> PathBuf {
    example("stand_in_engine")
}

fn example(name: &str) -> PathBuf {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .unwrap()
        .ancestors()
        .map(|d| d.join("examples").join(&name))
        .find(|p| p.is_file())
        .expect("the stand-in engine is built with the tests")
}

async fn world() -> World {
    if std::env::var_os("SHOW").is_some() {
        let _ = tracing_subscriber::fmt().with_test_writer().with_max_level(tracing::Level::DEBUG).try_init();
    }
    std::env::set_var("LUMUS_TEXT_ENGINE", engine());
    std::env::set_var("LUMUS_IMAGE_ENGINE", engine());
    std::env::set_var("LUMUS_SPEECH_ENGINE", engine());
    std::env::set_var("LUMUS_CLAUDE", engine());
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = unbounded_channel();
    let core = Core::new(dir.path().join("data"), move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    let mut s = core.settings();
    s.projects_dir = dir.path().join("projects");
    for (n, r) in [
        ("talker.gguf", Role::Chat),
        ("maker.gguf", Role::Code),
        ("painter.safetensors", Role::Image),
    ] {
        let p = dir.path().join(n);
        std::fs::write(&p, "weights").unwrap();
        let id = core.add_file(p, r).unwrap();
        match r {
            Role::Chat => s.conductor = Some(id),
            Role::Code => s.coder = Some(id),
            _ => s.image = Some(id),
        }
    }
    core.set_settings(s).await.unwrap();
    World { dir, core, rx }
}

impl World {
    /// Follows a turn to its end, answering every approval the same way.
    async fn finish(&mut self, chat: &Chat, d: Decision) -> (Message, usize) {
        let mut asked = 0;
        loop {
            let e = tokio::time::timeout(Duration::from_secs(30), self.rx.recv())
                .await
                .expect("turn hangs")
                .unwrap();
            match e {
                Event::Part {
                    part: Part::Tool { id, status, .. },
                    ..
                } if status == "waiting" => {
                    asked += 1;
                    self.core.answer(&id, d);
                }
                Event::TurnDone {
                    chat: c, message, ..
                } if c == chat.id => {
                    while self.core.busy().contains(&c) {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                    return (message, asked);
                }
                _ => {}
            }
        }
    }
    fn send(&self, t: &str) -> Chat {
        self.core.send(None, t.into(), vec![], None, None).unwrap()
    }
}

fn kinds(m: &Message) -> Vec<String> {
    m.parts
        .iter()
        .map(|p| {
            serde_json::to_value(p).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn effort_and_stages() {
    let mut w = world().await;
    for (effort, want) in [
        (
            Thinking::Low,
            vec![Doing::Read, Doing::Load, Doing::Read, Doing::Write],
        ),
        (
            Thinking::High,
            vec![Doing::Read, Doing::Think, Doing::Write],
        ),
    ] {
        let mut s = w.core.settings();
        s.thinking = effort;
        w.core.set_settings(s).await.unwrap();
        w.send("How do heat pumps work?");
        let mut seen = vec![];
        loop {
            match w.rx.recv().await.unwrap() {
                Event::Status { doing, text, .. }
                    if !text.is_empty() && seen.last() != Some(&doing) =>
                {
                    seen.push(doing)
                }
                Event::TurnDone { .. } => break,
                _ => {}
            }
        }
        assert_eq!(seen, want);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_a_question() {
    let mut w = world().await;
    let c = w.send("How do heat pumps work?");
    let (m, _) = w.finish(&c, Decision::Allow).await;
    // An easy question is answered without thinking first.
    assert_eq!(kinds(&m), ["text"]);
    let c = w
        .core
        .send(
            None,
            "How do heat pumps work?".into(),
            vec![],
            None,
            Some(Role::Chat.into()),
        )
        .unwrap();
    let (m, _) = w.finish(&c, Decision::Allow).await;
    assert_eq!(kinds(&m), ["thinking", "text"]);
    assert_eq!(m.text(), "Here is **the answer** é to that.");
    let saved = lumus_core::store::load_chat(&w.core.paths, &c.id).unwrap();
    assert_eq!(saved.messages.len(), 2);
    let again = w.core.retry(&c.id, None, None).unwrap();
    assert_eq!(again.messages.len(), 1);
    w.finish(&c, Decision::Allow).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn draws_a_picture() {
    let mut w = world().await;
    let c = w.send("Draw a night train");
    let (m, _) = w.finish(&c, Decision::Allow).await;
    let Some(Part::Image(i)) = m.parts.last() else {
        panic!("{:?}", m.parts)
    };
    assert_eq!((i.width, i.height), (1216, 832));
    assert!(i.path.is_file());
    assert_eq!(lumus_core::images::list(&w.core.paths).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn copes_with_a_model_that_ignores_formats() {
    let mut w = world().await;
    let c = w.send("Draw a fussy cat");
    let (m, _) = w.finish(&c, Decision::Allow).await;
    assert!(
        matches!(m.parts.last(), Some(Part::Image(_))),
        "{:?}",
        m.parts
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn builds_a_game_with_approval_and_undo() {
    let mut w = world().await;
    let c = w.send("Make a lander game");
    let (m, asked) = w.finish(&c, Decision::Allow).await;
    assert_eq!(asked, 2, "one file change and one command");
    assert!(!kinds(&m).contains(&"error".into()), "{:?}", m.parts);
    let p = w.dir.path().join("projects/lander-game");
    assert!(p.join("index.html").is_file() && p.join("art/ship.png").is_file());
    assert_eq!(
        m.changed,
        ["index.html", "art/ship.png", "sounds/start.wav"]
    );
    assert!(p.join("sounds/start.wav").is_file());
    let out = m
        .parts
        .iter()
        .find_map(|p| match p {
            Part::Tool { name, output, .. } if name == "run_command" => Some(output.clone()),
            _ => None,
        })
        .unwrap();
    assert!(out.contains("checked"), "{out}");

    let u = w.core.preview(p.clone()).await.unwrap();
    let r = w
        .core
        .local
        .get(&u)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(r.contains("Press space") && r.contains("lumus:'error'"));
    assert_eq!(
        w.core
            .local
            .get(format!("{u}%2e%2e/%2e%2e/data/settings.json"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    w.core.undo(&c.id, &m.id).unwrap();
    assert!(!p.join("index.html").exists());
    assert!(w.core.undo(&c.id, &m.id).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_changes_nothing() {
    let mut w = world().await;
    let c = w.send("Make a lander game");
    let (m, asked) = w.finish(&c, Decision::Deny).await;
    assert_eq!(asked, 2);
    assert!(!w
        .dir
        .path()
        .join("projects/lander-game/index.html")
        .exists());
    assert_eq!(m.changed, ["art/ship.png", "sounds/start.wav"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn cannot_write_outside_the_project_and_commands_still_ask() {
    let mut w = world().await;
    let mut s = w.core.settings();
    s.edit_mode = EditMode::Auto;
    w.core.set_settings(s).await.unwrap();
    let c = w.send("escape from this file");
    let (m, _) = w.finish(&c, Decision::Allow).await;
    assert!(
        m.text().contains("outside the project folder"),
        "{}",
        m.text()
    );
    assert!(!w.dir.path().join("projects/outside.txt").exists());
    let c = w.send("Make a lander game");
    let (_, asked) = w.finish(&c, Decision::Allow).await;
    assert_eq!(asked, 1, "only the command");
}

#[tokio::test(flavor = "multi_thread")]
async fn stops_while_waiting() {
    let mut w = world().await;
    let c = w.send("Make a lander game");
    loop {
        if let Event::Part {
            part: Part::Tool { status, .. },
            ..
        } = w.rx.recv().await.unwrap()
        {
            if status == "waiting" {
                break;
            }
        }
    }
    w.core.stop(&c.id);
    let (m, _) = w.finish(&c, Decision::Allow).await;
    assert!(matches!(m.parts.last(), Some(Part::Error { text, .. }) if text == "Stopped."));
}

#[tokio::test(flavor = "multi_thread")]
async fn explains_running_out_of_memory() {
    let mut w = world().await;
    let p = w.dir.path().join("broken.gguf");
    std::fs::write(&p, "x").unwrap();
    let id = w.core.add_file(p, Role::Chat).unwrap();
    let mut s = w.core.settings();
    s.conductor = Some(id);
    w.core.set_settings(s).await.unwrap();
    let c = w.send("Hello");
    let (m, _) = w.finish(&c, Decision::Allow).await;
    assert!(
        matches!(m.parts.last(), Some(Part::Error { text, .. }) if text.contains("ran out of memory")),
        "{:?}",
        m.parts
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_claude_code() {
    let w = world().await;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let app = lumus_core::gateway::router(w.core.clone());
    tokio::spawn(async move { axum::serve(l, app).await });
    let key = w.core.settings().gateway_token;
    let post = |path: &str, key: &str, b: Value| {
        w.core
            .local
            .post(format!("{base}{path}"))
            .bearer_auth(key)
            .json(&b)
            .send()
    };

    let q = json!({"model":"claude-anything","max_tokens":5,"messages":[{"role":"user","content":"hi"}]});
    assert_eq!(
        post("/v1/messages", "wrong", q.clone())
            .await
            .unwrap()
            .status(),
        401
    );
    let bad = w
        .core
        .local
        .post(format!("{base}/v1/messages"))
        .header("Host", "evil.example")
        .bearer_auth(&key)
        .json(&q)
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 403);
    let r: Value = post("/v1/messages", &key, q.clone())
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r["content"][0]["text"], "local");
    assert_eq!(r["model"], w.core.pick(Role::Code).unwrap().id);
    let r: Value = post("/v1/messages/count_tokens", &key, q)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r["input_tokens"], 7);

    // A slow start does not leave Claude Code in silence.
    let q = json!({"model":"claude-anything","stream":true,"messages":[{"role":"user","content":"take your time"}]});
    let t = post("/v1/messages", &key, q).await.unwrap();
    assert_eq!(t.headers()["content-type"], "text/event-stream");
    let t = t.text().await.unwrap();
    assert!(t.starts_with("event: ping\n"), "{t}");
    assert!(t.trim_end().ends_with("message_stop\"}"), "{t}");
    let q = json!({"model":"claude-anything","stream":true,"messages":[{"role":"user","content":"take your time and fail"}]});
    let t = post("/v1/messages", &key, q)
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        t.contains("event: error\n") && t.contains("too long"),
        "{t}"
    );

    let rpc = |m: &str, p: Value| {
        post(
            "/mcp",
            &key,
            json!({"jsonrpc":"2.0","id":1,"method":m,"params":p}),
        )
    };
    let r: Value = rpc("tools/list", json!({}))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r["result"]["tools"].as_array().unwrap().len(), 9);
    let r: Value = rpc(
        "tools/call",
        json!({"name":"generate_image","arguments":{"prompt":"a fox"}}),
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(r["result"]["content"][0]["type"], "image", "{r}");
    let r: Value = rpc("tools/call", json!({"name":"nope","arguments":{}}))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r["result"]["isError"], true);
}

/// The way Claude Code makes things: straight into a project, and as jobs when it takes long.
#[tokio::test(flavor = "multi_thread")]
async fn claude_code_makes_media() {
    let w = world().await;
    let use_tool = |name: &'static str, args: Value| {
        let core = w.core.clone();
        async move {
            let q = json!({"id":1,"method":"tools/call","params":{"name":name,"arguments":args}});
            let r = lumus_core::mcp::handle(&core, &q).await.unwrap()["result"].take();
            let c = r["content"].as_array().unwrap();
            let t = c.last().unwrap()["text"].as_str().unwrap().to_string();
            (r["isError"] == true, t)
        }
    };
    let id = |t: &str| t.split("job ").nth(1).unwrap()[..8].to_string();
    let art = w.dir.path().join("game").join("art");

    let to = art.join("ship.png");
    let ask = json!({"prompt":"a ship","count":3,"shape":"wide","seed":5,"save_to":to});
    let (bad, t) = use_tool("generate_image", ask.clone()).await;
    assert!(!bad && t.contains("seed 5") && t.contains("seed 7") && t.contains("1216x832"));
    assert_eq!(std::fs::read_dir(&art).unwrap().count(), 3);
    let (bad, t) = use_tool("generate_image", ask).await;
    assert!(bad && t.contains("already exists"), "{t}");

    let slow = json!({"prompt":"a long one","steps":100,"wait":0});
    let (_, first) = use_tool("generate_image", slow.clone()).await;
    let (_, second) = use_tool("generate_image", slow).await;
    let (_, t) = use_tool("cancel_job", json!({"job": id(&first)})).await;
    assert_eq!(t, "Stopped.");
    let (bad, t) = use_tool("wait_for_job", json!({"job": id(&first)})).await;
    assert!(bad && t == "stopped", "{t}");
    let (bad, t) = use_tool("wait_for_job", json!({"job": id(&second)})).await;
    assert!(!bad && t.starts_with("Saved to"), "{t}");
    assert!(use_tool("wait_for_job", json!({"job":"nope"})).await.0);

    let to = art.join("coin.wav");
    let (bad, _) = use_tool("make_game_sound", json!({"kind":"coin","save_to":to})).await;
    assert!(!bad && to.is_file());
    let (_, t) = use_tool("list_media", json!({"kind":"audio"})).await;
    assert_eq!(t.lines().count(), 1, "{t}");
    let (_, t) = use_tool("list_media", json!({"search":"ship"})).await;
    assert_eq!(t.lines().count(), 3, "{t}");
    let (bad, t) = use_tool("generate_video", json!({"prompt":"waves"})).await;
    assert!(bad && t.contains("No video model"), "{t}");
}

/// Hanging up on a picture that nobody waits for any more frees the graphics card.
#[tokio::test(flavor = "multi_thread")]
async fn hanging_up_stops_the_drawing() {
    let mut w = world().await;
    let core = w.core.clone();
    let q = json!({"id":1,"method":"tools/call","params":{"name":"generate_image","arguments":{"prompt":"x","steps":100}}});
    let t = tokio::spawn(async move { lumus_core::mcp::handle(&core, &q).await });
    while !matches!(w.rx.recv().await, Some(Event::Drawing { step: 2.., .. })) {}
    t.abort();
    let r = lumus_core::images::ImageRequest {
        prompt: "next".into(),
        ..Default::default()
    };
    let go = Default::default();
    w.core.clone().draw(r, None, &go).await.unwrap();
    assert_eq!(lumus_core::images::list(&w.core.paths).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_your_own_file_keeps_it() {
    let w = world().await;
    let m: Model = w.core.pick(Role::Chat).unwrap();
    w.core.delete_model(&m.id).await.unwrap();
    assert!(m.external_path.unwrap().is_file());
    assert!(w.core.models().iter().all(|x| x.id != m.id));
}

/// Asks, gets offered a voice, says yes, and hears it without asking again.
#[tokio::test(flavor = "multi_thread")]
async fn offers_a_missing_model_and_carries_on() {
    let mut w = world().await;
    let c = w.send("Say aloud that dinner is ready");
    let (m, _) = w.finish(&c, Decision::Allow).await;
    let Some(Part::Offer {
        role,
        status,
        options,
        ..
    }) = m.parts.last()
    else {
        panic!("{:?}", m.parts)
    };
    assert_eq!((*role, status.as_str()), (Role::Speech, "waiting"));
    let id = options[0].id.clone();
    assert!(w
        .core
        .answer_offer(&c.id, &m.id, Some("made-up".into()))
        .is_err());

    // Put the files in place, as a download would.
    let dir = w.core.settings().models_dir;
    for f in &w.core.models().iter().find(|m| m.id == id).unwrap().files {
        let p = f.local(&dir);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "x").unwrap();
    }
    w.core.answer_offer(&c.id, &m.id, Some(id)).unwrap();
    let (m, _) = w.finish(&c, Decision::Allow).await;
    assert_eq!(kinds(&m), ["text", "handoff", "image"]);
    let Some(Part::Image(i)) = m.parts.last() else {
        panic!()
    };
    assert!(i.seconds == 1.0 && i.path.extension().unwrap() == "wav");
    let saved = roundtrip(&w, &c);
    assert_eq!(
        saved.messages.len(),
        2,
        "the offer is replaced by the answer"
    );
    // No leftovers next to the recording.
    assert_eq!(
        std::fs::read_dir(i.path.parent().unwrap()).unwrap().count(),
        2
    );
}

fn roundtrip(w: &World, c: &Chat) -> Chat {
    lumus_core::store::load_chat(&w.core.paths, &c.id).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_declined_offer_downloads_nothing() {
    let mut w = world().await;
    let c = w.send("Read this aloud: good night");
    let (m, _) = w.finish(&c, Decision::Allow).await;
    w.core.answer_offer(&c.id, &m.id, None).unwrap();
    assert!(w.core.progress().is_empty());
    let last = roundtrip(&w, &c).messages.pop().unwrap();
    assert!(matches!(last.parts.last(), Some(Part::Offer { status, .. }) if status == "declined"));
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_and_suggests_models() {
    let mut w = world().await;
    let c = w.send("Which models do I have for speaking?");
    let (m, _) = w.finish(&c, Decision::Allow).await;
    assert!(
        m.text().starts_with("You have no voice models yet."),
        "{}",
        m.text()
    );
    assert!(matches!(
        m.parts.last(),
        Some(Part::Offer { plan: None, .. })
    ));
}

/// With nothing installed at all, the chat still answers with an offer.
#[tokio::test(flavor = "multi_thread")]
async fn first_message_without_any_model() {
    let mut w = world().await;
    for m in w.core.models().iter().filter(|m| m.custom) {
        w.core.delete_model(&m.id).await.unwrap();
    }
    for (ask, want) in [
        ("Hello there", Role::Chat),
        ("Make me a snake game", Role::Code),
        ("Read this aloud: hi", Role::Speech),
    ] {
        let c = w.send(ask);
        let (m, _) = w.finish(&c, Decision::Allow).await;
        assert!(
            matches!(m.parts.last(), Some(Part::Offer { role, .. }) if *role == want),
            "{ask}: {:?}",
            m.parts
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lead_model_divides_a_job() {
    let mut w = world().await;
    let c = w
        .core
        .send(
            None,
            "Make a game with art and a story".into(),
            vec![],
            None,
            Some(Route::Team),
        )
        .unwrap();
    let (m, asked) = w.finish(&c, Decision::Allow).await;
    let steps: Vec<_> = m
        .parts
        .iter()
        .filter_map(|p| match p {
            Part::Step {
                title,
                job,
                model,
                status,
                output,
            } => Some((
                title.as_str(),
                job.as_str(),
                model.as_str(),
                status.as_str(),
                output.clone(),
            )),
            _ => None,
        })
        .collect();
    let jobs: Vec<_> = steps.iter().map(|s| s.1).collect();
    assert_eq!(jobs.len(), 3, "{:?}", m.parts);
    assert!(steps.iter().all(|s| s.3 == "done"), "{steps:?}");
    // The plan named models that do not exist, so each job went to one that can do it.
    assert!(steps[0].2.contains("painter"), "{steps:?}");
    assert!(steps[1].2.contains("maker"), "{steps:?}");
    assert!(
        steps[1].4.contains("index.html"),
        "the lead is told which files there are"
    );
    assert!(asked > 0, "file changes are still approved by the user");
    let saved = lumus_core::store::load_chat(&w.core.paths, &c.id).unwrap();
    assert!(
        saved.project.unwrap().join("assets").is_dir(),
        "art lands in the project"
    );
    assert!(matches!(m.parts.last(), Some(Part::Text { .. })));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_step_gets_one_repair() {
    let mut w = world().await;
    let broken = w.dir.path().join("broken.gguf");
    std::fs::write(&broken, "weights").unwrap();
    let mut s = w.core.settings();
    s.coder = Some(w.core.add_file(broken, Role::Code).unwrap());
    w.core.set_settings(s).await.unwrap();
    let c = w
        .core
        .send(
            None,
            "Make a game with art and a story".into(),
            vec![],
            None,
            Some(Route::Team),
        )
        .unwrap();
    let (m, _) = w.finish(&c, Decision::Allow).await;
    let how: Vec<_> = m
        .parts
        .iter()
        .filter_map(|p| match p {
            Part::Step { status, .. } => Some(status.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(how, ["done", "failed", "done", "done"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn switched_off_means_off() {
    let mut w = world().await;
    let mut s = w.core.settings();
    s.can.draw = false;
    s.can.run_commands = false;
    w.core.set_settings(s).await.unwrap();
    let c = w.send("Draw a night train");
    let (m, _) = w.finish(&c, Decision::Allow).await;
    assert_eq!(kinds(&m), ["text"]);
    assert!(m.text().contains("switched off"));
    // The stand-in asks for the drawing and command tools anyway.
    let c = w.send("Make a game");
    let (m, _) = w.finish(&c, Decision::Allow).await;
    let drawn = |p: &Part| matches!(p, Part::Image(i) if i.kind == MediaKind::Image);
    assert!(!m.parts.iter().any(drawn));
    assert!(!m
        .parts
        .iter()
        .any(|p| matches!(p, Part::Tool { name, .. } if name == "run_command")));
}

#[tokio::test(flavor = "multi_thread")]
async fn rewrites_its_own_prompt_only_when_allowed_and_agreed() {
    let mut w = world().await;
    let ask = "Talk like a pirate from now on";
    let c = w.send(ask);
    w.finish(&c, Decision::Allow).await;
    assert_eq!(w.core.settings().chat_prompt, "", "off unless switched on");

    let mut s = w.core.settings();
    s.can.change_prompt = true;
    w.core.set_settings(s).await.unwrap();
    let c = w.send(ask);
    let (_, asked) = w.finish(&c, Decision::Deny).await;
    assert_eq!((asked, w.core.settings().chat_prompt.as_str()), (1, ""));
    let c = w.send(ask);
    w.finish(&c, Decision::Allow).await;
    assert!(w.core.settings().chat_prompt.contains("pirate"));

    // The user can also let it do this without a question. Other things are still asked.
    let mut s = w.core.settings();
    s.chat_prompt = String::new();
    s.free.prompt = true;
    assert!(!s.free.covers("run_command") && !s.free.covers("download"));
    w.core.set_settings(s).await.unwrap();
    let c = w.send(ask);
    let (_, asked) = w.finish(&c, Decision::Deny).await;
    assert_eq!(asked, 0);
    assert!(w.core.settings().chat_prompt.contains("pirate"));

    // Saving the built-in text means "use the built-in one".
    let mut s = w.core.settings();
    s.chat_prompt = w.core.overview().chat_prompt.into();
    w.core.set_settings(s).await.unwrap();
    assert_eq!(w.core.settings().chat_prompt, "");
}

#[tokio::test(flavor = "multi_thread")]
async fn asks_the_user_and_goes_on_with_the_answers() {
    let mut w = world().await;
    let c = w.send("Interview me about colours");
    let mut n = 0;
    let m = loop {
        match w.rx.recv().await.unwrap() {
            Event::Part {
                part: Part::Question { id, status, asks },
                ..
            } if status == "waiting" => {
                assert_eq!(asks[0].options, ["Red", "Blue"]);
                n += 1;
                let said = if n == 1 { vec!["Green".into()] } else { vec![] };
                w.core.reply(&id, said);
            }
            Event::TurnDone { chat, message, .. } if chat == c.id => break message,
            _ => {}
        }
    };
    assert_eq!(n, 2);
    assert!(m.text().contains("Noted: The user skipped"), "{}", m.text());
    let said = serde_json::to_string(&m).unwrap();
    assert!(said.contains("Green") && said.contains("skipped"), "{said}");

    let mut s = w.core.settings();
    s.ask_me = false;
    w.core.set_settings(s).await.unwrap();
    let c = w.send("Interview me about colours");
    let (m, _) = w.finish(&c, Decision::Deny).await;
    assert!(!kinds(&m).iter().any(|k| k == "question"));
}

#[tokio::test(flavor = "multi_thread")]
async fn finds_the_best_card_first() {
    let e = lumus_core::engines::Installed {
        engine: lumus_core::engines::Engine::Text,
        tag: "test".into(),
        backend: lumus_core::settings::Backend::Cuda,
        exe: engine(),
    };
    let cards = lumus_core::cards::find(&e, 5).await;
    let numbers: Vec<_> = cards
        .iter()
        .map(|c| (c.number, c.name.as_str(), c.mb))
        .collect();
    assert_eq!(numbers, [(2, "Big card", 24576), (0, "Small card", 12288)]);
}

/// Turns on a small service that keeps its notes in a file.
async fn notes(w: &World) -> PathBuf {
    let file = w.dir.path().join("all.notes");
    let kind = lumus_core::connect::Kind::Local {
        command: example("stand_in_service").to_string_lossy().into(),
        args: vec![file.to_string_lossy().into()],
    };
    let id = w.core.add_connector("Notes", kind).await.unwrap();
    w.core.connect(&id, None, |_| {}).await.unwrap();
    file
}

fn cards(m: &Message) -> Vec<(String, String)> {
    m.parts
        .iter()
        .filter_map(|p| match p {
            Part::Tool { title, status, .. } => Some((title.clone(), status.clone())),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn uses_a_service_and_asks_before_changing() {
    let mut w = world().await;
    let c = w.send("Please use my notes");
    let (m, _) = w.finish(&c, Decision::Allow).await;
    assert!(cards(&m).is_empty(), "nothing is connected yet");

    let file = notes(&w).await;
    let c = w.send("Please use my notes");
    let (m, asked) = w.finish(&c, Decision::Deny).await;
    assert_eq!(asked, 1);
    assert!(!file.exists(), "no means no");
    assert_eq!(m.text(), "What would you like instead?");

    let c = w.send("Please use my notes");
    let (m, asked) = w.finish(&c, Decision::Allow).await;
    // Reading asks too, because nobody vouches for a service the user added.
    assert_eq!(asked, 3);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "milk 1\nmilk 2");
    assert!(cards(&m).iter().all(|c| c.1 == "done"), "{:?}", cards(&m));
    // The service offers 62 tools.
    assert!(m.text().contains("Done with 2 tools"), "{}", m.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn allow_in_this_chat_holds_for_that_tool_only() {
    let mut w = world().await;
    notes(&w).await;
    let c = w.send("Please use my notes");
    let (_, asked) = w.finish(&c, Decision::Always).await;
    assert_eq!(asked, 2, "once for listing, once for adding");
    let c = w.send("Please use my notes");
    let (_, asked) = w.finish(&c, Decision::Always).await;
    assert_eq!(asked, 2, "another chat asks again");
}

#[tokio::test(flavor = "multi_thread")]
async fn asks_claude() {
    let mut w = world().await;
    w.core.connect("claude", None, |_| {}).await.unwrap();
    let c = w
        .core
        .send(
            None,
            "Ask Claude".into(),
            vec![],
            None,
            Some(Route::Connect),
        )
        .unwrap();
    let (m, asked) = w.finish(&c, Decision::Allow).await;
    assert_eq!(asked, 1, "the question leaves this PC");
    assert!(
        m.text().contains("You asked: What is six times seven?"),
        "{}",
        m.text()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_site_asks_first() {
    if lumus_core::connect::browser::found().is_empty() {
        eprintln!("no browser here, nothing to try");
        return;
    }
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port());
    let page = "<title>Tea</title><label>Tea <input name=t></label><button onclick=\"document.body.append(' Ordered '+document.querySelector('input').value)\">Order</button>";
    let app = axum::Router::new().route(
        "/",
        axum::routing::get(move || async move { axum::response::Html(page) }),
    );
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let mut w = world().await;
    w.core.connect("browser", None, |_| {}).await.unwrap();
    let ask = format!("Please use {url}");
    let c = w.send(&ask);
    let (m, asked) = w.finish(&c, Decision::Deny).await;
    assert_eq!(
        (asked, m.text().as_str()),
        (1, "What would you like instead?")
    );
    let c = w.send(&ask);
    let (m, asked) = w.finish(&c, Decision::Allow).await;
    assert_eq!(
        asked,
        3,
        "the site, the text and the button: {:?}",
        cards(&m)
    );
    assert!(m.text().contains("Ordered Oolong"), "{}", m.text());
    // The user closes the window; the next request opens it again.
    w.core.close_browser().await;
    let c = w.send(&ask);
    let (m, _) = w.finish(&c, Decision::Always).await;
    assert!(m.text().contains("Ordered Oolong"), "{}", m.text());
    w.core.close_browser().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_download_asks() {
    if lumus_core::connect::browser::found().is_empty() {
        eprintln!("no browser here, nothing to try");
        return;
    }
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port());
    let app = axum::Router::new()
        .route(
            "/",
            axum::routing::get(|| async { axum::response::Html("<a href=/tool.bin>Tool</a>") }),
        )
        .route(
            "/tool.bin",
            axum::routing::get(|| async { vec![7u8; 3000] }),
        );
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let to = tempfile::tempdir().unwrap();
    std::env::set_var("LUMUS_DOWNLOADS", to.path());
    let mut w = world().await;
    w.core.connect("browser", None, |_| {}).await.unwrap();
    let ask = format!("Please use {url} and save the file");
    let c = w.send(&ask);
    let (m, asked) = w.finish(&c, Decision::Always).await;
    assert_eq!(asked, 2, "the site and the file: {:?}", cards(&m));
    assert!(m.text().contains("tool.bin"), "{}", m.text());
    assert_eq!(
        std::fs::read(to.path().join("tool.bin")).unwrap().len(),
        3000
    );
    // "Always" is not kept for files, and a no saves nothing.
    let c = w
        .core
        .send(Some(c.id.clone()), ask, vec![], None, None)
        .unwrap();
    let (_, asked) = w.finish(&c, Decision::Deny).await;
    assert_eq!(asked, 1);
    assert_eq!(std::fs::read_dir(to.path()).unwrap().count(), 1);
    w.core.close_browser().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_as_an_own_model() {
    let mut w = world().await;
    let mut s = w.core.settings();
    s.own_models = vec![lumus_core::settings::OwnModel {
        name: "Parrot".into(),
        base: s.coder.clone(),
        prompt: "Please repeat the request.".into(),
        temperature: Some(0.25),
        ..Default::default()
    }];
    s.own = Some("my-parrot".into());
    w.core.set_settings(s).await.unwrap();
    let c = w
        .core
        .send(
            None,
            "Hello".into(),
            vec![],
            None,
            Some(Route::One(Role::Chat)),
        )
        .unwrap();
    let (m, _) = w.finish(&c, Decision::Allow).await;
    assert_eq!(m.model.as_deref(), Some("Parrot (maker)"));
    let q: Value = serde_json::from_str(&m.text()).unwrap();
    assert_eq!(q["temperature"], 0.25);
    assert!(q["messages"][0]["content"]
        .as_str()
        .unwrap()
        .starts_with("Please repeat the request."));
    // Without it, plain Lumus is back.
    let mut s = w.core.settings();
    s.own_models.clear();
    w.core.set_settings(s).await.unwrap();
    assert_eq!(w.core.settings().own, None);
}
