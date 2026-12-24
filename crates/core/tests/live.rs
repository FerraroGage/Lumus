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
