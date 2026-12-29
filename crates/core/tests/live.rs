//! Uses the real engines and a real small model. Downloads about 700 MB, so it
//! only runs when asked: cargo test --test live -- --ignored

use lumus_core::catalog::Role;
use lumus_core::engines::{self, Engine};
use lumus_core::settings::Backend;
use lumus_core::store::Part;
use lumus_core::{CancellationToken, Core, Event, HubPick};
use std::time::Duration;
use tokio::sync::mpsc::unbounded_channel;

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn chats_with_a_real_model() {
    let dir = std::env::var_os("LIVE_DIR")
        .map(Into::into)
        .unwrap_or_else(|| std::env::temp_dir().join("lumus-live"));
    let (tx, mut rx) = unbounded_channel();
    let core = Core::new(dir, move |e| {
        let _ = tx.send(e);
    })
    .unwrap();
    let mut s = core.settings();
    s.backend = Backend::Cpu;
    s.context = 8192;
    core.set_settings(s).await.unwrap();
    core.start();

    let files = lumus_core::downloads::hub_files(&core.http, "Qwen/Qwen2.5-0.5B-Instruct-GGUF", "")
        .await
        .unwrap();
    let f = files.iter().find(|f| f.path.contains("q4_k_m")).unwrap();
    let id = core
        .add_from_hub(HubPick {
            repo: "Qwen/Qwen2.5-0.5B-Instruct-GGUF".into(),
            path: f.path.clone(),
            size: f.size,
            more: vec![],
            vision: None,
            role: Role::Chat,
        })
        .unwrap();
    let ready = async {
        loop {
            let p = core.progress();
            if let Some(e) = p.iter().find_map(|p| p.error.clone()) {
                panic!("download failed: {e}");
            }
            if core.installed_model(&id).is_ok()
                && engines::installed(&core.paths, Engine::Text).is_some()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(900), ready)
        .await
        .expect("download took too long");

    let c = core
        .send(
            None,
            "What is the capital of France? Answer in one short sentence.".into(),
            vec![],
            None,
            None,
        )
        .unwrap();
    let m = tokio::time::timeout(Duration::from_secs(300), async {
        loop {
            if let Some(Event::TurnDone { message, chat, .. }) = rx.recv().await {
                if chat == c.id {
                    return message;
                }
            }
        }
    })
    .await
    .expect("answer took too long");
    println!("{:?}", m.parts);
    assert!(!m.parts.iter().any(|p| matches!(p, Part::Error { .. })));

    // A long chat is read once. The next question must not make the engine read it all again,
    // also not after the longer request that decides who answers.
    let long = (1..=170).map(|n| format!("Box {n} holds {} spoons.", n * 7 % 31)).collect::<Vec<_>>().join(" ");
    let mut waits = vec![];
    let mut chat = None;
    for q in [format!("Keep this list in mind and say OK. {long}"), "How many spoons are in box 3?".into(), "And in box 5?".into()] {
        let c = core.send(chat.clone(), q, vec![], None, Some(Role::Chat.into())).unwrap();
        let m = tokio::time::timeout(Duration::from_secs(400), async {
            loop {
                if let Some(Event::TurnDone { message, chat, .. }) = rx.recv().await {
                    if chat == c.id {
                        return message;
                    }
                }
            }
        })
        .await
        .expect("answer took too long");
        let s = m.stats.expect("every answer is timed");
        println!("first word after {:.1} s, {:.0} tokens a second", s.first, s.speed);
        waits.push(s.first);
        while core.busy().contains(&c.id) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        core.get_ready(Some(&c.id)).await;
        chat = Some(c.id);
    }
    assert!(waits[1] < waits[0] / 2.0 && waits[2] < waits[0] / 2.0, "the chat was read again: {waits:?}");
    core.shutdown().await;
}

#[tokio::test]
#[ignore]
async fn image_engine_accepts_our_options() {
    let t = tempfile::tempdir().unwrap();
    let paths = lumus_core::paths::Paths::new(t.path().into()).unwrap();
    let http = lumus_core::downloads::client();
    let e = engines::install(
        &http,
        &paths,
        Engine::Image,
        Backend::Cpu,
        &CancellationToken::new(),
        &mut |_, _| {},
    )
    .await
    .unwrap();
    println!("{e:?}");
    let o = std::process::Command::new(&e.exe)
        .arg("--help")
        .output()
        .unwrap();
    let help = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    for f in [
        "--diffusion-model",
        "--vae",
        "--llm",
        "--cfg-scale",
        "--steps",
        "--seed",
        "--sampling-method",
        "--diffusion-fa",
        "--offload-to-cpu",
        "--vae-tiling",
        "--video-frames",
        "--fps",
        "--t5xxl",
        "--flow-shift",
        "vid_gen",
    ] {
        assert!(
            help.contains(f),
            "{f} is gone from the image engine:\n{help}"
        );
    }
    for b in [Backend::Vulkan, Backend::Cuda] {
        for (engine, os) in [(Engine::Text, "windows"), (Engine::Image, "windows")] {
            let r = engines::releases(&http, engine.repo(), 8).await.unwrap();
            let hit = r
                .iter()
                .map(|r| engines::choose(&r.assets, engine, b, os, "x86_64"))
                .find(|c| !c.is_empty())
                .expect("no download");
            assert!(
                hit.iter().all(|a| a.name.to_lowercase().contains("-win-")),
                "a file for another system"
            );
            println!(
                "{engine:?} {b:?}: {:?}",
                hit.iter().map(|a| &a.name).collect::<Vec<_>>()
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn speaks_with_a_real_voice() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let t = tempfile::tempdir().unwrap();
    let core = Core::new(t.path().into(), |_| {}).unwrap();
    core.start();
    core.enqueue_model("supertonic-3").unwrap();
    for _ in 0..600 {
        if core.installed_model("supertonic-3").is_ok()
            && engines::installed(&core.paths, Engine::Speech).is_some()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let r = lumus_core::speech::SpeechRequest {
        text: "The porch light is on.\nCome on in, it\u{2019}s caf\u{e9} time.".into(),
        voice: "male".into(),
    };
    let i = core
        .speak(r, None, &CancellationToken::new())
        .await
        .unwrap();
    println!("{i:?}");
    assert!((2.0..12.0).contains(&i.seconds));
}

/// The models of live mode stay loaded in a helper. What the voice says has to come back as text.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn hears_what_it_says_without_loading_again() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let here = std::env::current_exe().unwrap();
    let helper = here.ancestors().map(|d| d.join("examples").join("stand_in_engine.exe")).find(|p| p.is_file());
    lumus_core::proc::allow_unseen(helper.expect("build the example stand_in_engine first"));
    let t = tempfile::tempdir().unwrap();
    let core = Core::new(t.path().into(), |_| {}).unwrap();
    core.start();
    for m in ["supertonic-3", "parakeet-v3"] {
        core.enqueue_model(m).unwrap();
    }
    let ready = || ["supertonic-3", "parakeet-v3"].iter().all(|m| core.installed_model(m).is_ok());
    for _ in 0..1200 {
        if ready() && engines::installed(&core.paths, Engine::Speech).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let never = CancellationToken::new();
    use lumus_core::live::guard;
    let mut long = std::collections::HashMap::new();
    let mut lost = vec![];
    for text in [
        "Hey Lumus, open the calculator.",
        "Yes, go ahead.",
        "Yes, but not that one.",
        "No, leave it.",
        "Stop.",
        "Scroll down a little and click the second link.",
    ] {
        let at = std::time::Instant::now();
        let wav = core.live_voice(text, &never).await.unwrap();
        let spoken = at.elapsed();
        long.insert(text, lumus_core::speech::seconds(&wav).unwrap());
        println!("said {text:?} in {spoken:?}, {:.2} s long", long[text]);
        for ms in [0, 300, 650, 1000] {
            let at = std::time::Instant::now();
            let heard = core.live_words(&lumus_core::speech::with_silence(&wav, ms).unwrap()).await.unwrap();
            println!("  {ms} ms of silence: {heard:?} after {:?}", at.elapsed());
            let last = text.trim_end_matches('.').rsplit(' ').next().unwrap().to_lowercase();
            // What counts for this one is that live mode stops.
            let good = if text == "Stop." { guard::is_stop(&heard) } else { heard.to_lowercase().contains(&last) };
            if !good {
                lost.push((ms, text, heard));
            }
        }
    }
    // The window always records silence around what is said. This voice mumbles one of the
    // sentences, and what is left of it must then not count as a yes.
    lost.retain(|l| l.0 == 650);
    for (_, text, heard) in &lost {
        assert_eq!(*text, "Yes, go ahead.", "{lost:?}");
        assert!(!guard::fits(heard, long["Yes, go ahead."] + 1.3), "{heard}");
    }
    println!("engine: {:?}", engines::installed(&core.paths, Engine::Speech).map(|e| e.tag));
    assert_eq!(core.live.helpers().await, (true, true), "the slower way was used");
    core.live.stop_helpers().await;
}

/// Expects the models `qwen3-embedding`, `parakeet-v3` and any chat model in LIVE_DIR, a recording
/// in LIVE_WAV, and downloads the engines when they are missing.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn serves_other_programs_for_real() {
    let Some(dir) = std::env::var_os("LIVE_DIR") else {
        println!("skipped: LIVE_DIR is not set");
        return;
    };
    let core = Core::new(dir.into(), |_| {}).unwrap();
    let mut s = core.settings();
    s.backend = Backend::Cpu;
    s.context = 8192;
    core.set_settings(s).await.unwrap();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let app = lumus_core::ollama::router(core.clone());
    tokio::spawn(async move { axum::serve(l, app).await });
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let ask = async |path: &str, q: serde_json::Value| {
        let r = http.post(format!("{at}{path}")).json(&q).send();
        let t = r.await.unwrap().text().await.unwrap();
        println!("{path}: {}\n", t.chars().take(900).collect::<String>());
        t
    };
    use serde_json::{json, Value};
    let user = |t: &str| json!([{"role": "user", "content": t}]);
    let t = ask("/api/chat", json!({"model": "lumus-chat", "messages": user("Name the capital of France."), "stream": false, "think": false})).await;
    let v: Value = serde_json::from_str(&t).unwrap();
    assert!(v["message"]["content"].as_str().unwrap().contains("Paris"));
    assert!(v["eval_count"].as_u64().unwrap() > 0);
    let shape = json!({"type": "object", "properties": {"city": {"type": "string"}, "people": {"type": "integer"}}, "required": ["city", "people"]});
    let t = ask("/api/chat", json!({"model": "lumus-chat", "messages": user("Tell me about Rome."), "stream": false, "think": false, "format": shape})).await;
    let v: Value = serde_json::from_str(&t).unwrap();
    let o: Value = serde_json::from_str(v["message"]["content"].as_str().unwrap()).unwrap();
    assert!(o["city"].is_string() && o["people"].is_number());
    let tool = json!([{"type": "function", "function": {"name": "weather", "description": "Gets the weather", "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}}}]);
    let t = ask("/api/chat", json!({"model": "lumus-chat", "messages": user("What is the weather in Oslo? Use the tool."), "stream": false, "tools": tool})).await;
    assert!(t.contains("\"weather\"") && t.contains("Oslo"));
    let t = ask(
        "/v1/responses",
        json!({"model": "lumus-chat", "input": "Say hi.", "max_output_tokens": 60}),
    )
    .await;
    assert!(t.contains("output"));
    let t = ask(
        "/v1/completions",
        json!({"model": "lumus-chat", "prompt": "One, two, three,", "max_tokens": 5}),
    )
    .await;
    assert!(t.contains("four"));
    let t = ask(
        "/api/embed",
        json!({"input": ["a cat", "ein Kater", "the stock market"]}),
    )
    .await;
    let v: Value = serde_json::from_str(&t).unwrap();
    let e = |i: usize| -> Vec<f64> {
        let a = v["embeddings"][i].as_array().unwrap();
        a.iter().map(|x| x.as_f64().unwrap()).collect()
    };
    let near = |a: Vec<f64>, b: Vec<f64>| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    assert!(near(e(0), e(1)) > near(e(0), e(2)) + 0.1);
    let wav = std::fs::read(std::env::var_os("LIVE_WAV").expect("LIVE_WAV")).unwrap();
    println!(
        "{}",
        core.hear(&wav, &CancellationToken::new()).await.unwrap()
    );
    core.shutdown().await;
}

/// The connectors that need no account answer at their addresses.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn open_connectors_answer() {
    let t = tempfile::tempdir().unwrap();
    let core = Core::new(t.path().into(), |_| {}).unwrap();
    let mut bad = vec![];
    for id in ["exa", "deepwiki", "context7", "huggingface"] {
        let go = core.connect(id, None, |u| println!("{id} wants a sign-in at {u}"));
        match tokio::time::timeout(Duration::from_secs(40), go).await {
            Ok(Ok(())) => println!("{id} is connected"),
            Ok(Err(e)) => bad.push(format!("{id}: {e:#}")),
            Err(_) => bad.push(format!("{id}: no answer")),
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Every service still lives at its address. Without a key they say no, but not that nothing is there.
#[tokio::test]
#[ignore]
async fn services_live_at_their_addresses() {
    use lumus_core::services::{Kind, KNOWN};
    let http = lumus_core::downloads::client();
    let mut bad = vec![];
    for k in KNOWN.iter().filter(|k| !k.own_address) {
        let url = match (k.kind, k.id) {
            (Kind::Voice, "elevenlabs") => format!("{}/v1/voices", k.url),
            (Kind::Voice, _) => format!("{}/model?self=true", k.url),
            _ => format!("{}/models", k.url),
        };
        let mut r = http.get(&url).timeout(Duration::from_secs(30));
        // One that needs no key has to answer without one.
        if !k.keys.is_empty() {
            r = r.bearer_auth("not-a-key");
        }
        match r.send().await.map(|r| r.status().as_u16()) {
            Ok(s @ (401 | 403)) if k.keys.is_empty() => bad.push(format!("{}: {s} without a key", k.id)),
            Ok(s @ (200 | 400 | 401 | 403 | 429)) => println!("{}: {s}", k.id),
            Ok(s) => bad.push(format!("{}: {s} at {url}", k.id)),
            Err(e) => bad.push(format!("{}: {e}", k.id)),
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
