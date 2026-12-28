//! Which graphics card each model ends up on, with a stand-in engine that reports two:
//! number 2 with 24 GB and number 0 with 12 GB.

use lumus_core::catalog::Role;
use lumus_core::hardware::Gpu;
use lumus_core::images::ImageRequest;
use lumus_core::settings::Cards;
use lumus_core::{CancellationToken, Core};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const GB: u64 = 1 << 30;

fn engine() -> PathBuf {
    let name = format!("stand_in_engine{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .unwrap()
        .ancestors()
        .map(|d| d.join("examples").join(&name))
        .find(|p| p.is_file())
        .expect("the stand-in engine is built with the tests")
}

async fn world(how: Cards) -> (tempfile::TempDir, Arc<Core>) {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir_all(data.join("engines")).unwrap();
    for e in ["text", "image"] {
        let i = json!({"engine": e, "tag": "test", "backend": "cuda", "exe": engine()});
        std::fs::write(data.join(format!("engines/{e}.json")), i.to_string()).unwrap();
    }
    // The sizes are only claimed; the files are tiny.
    let model = |id: &str, role: &str, gb: u64| -> Value {
        let path = dir.path().join(format!("{id}.gguf"));
        std::fs::write(&path, "weights").unwrap();
        json!({"id": id, "name": id, "maker": "", "summary": "", "roles": [role], "uncensored": false,
            "license": "", "params": "", "moe": false, "maxContext": 0, "custom": true, "externalPath": path,
            "image": (role == "image").then(|| json!({"steps": 2, "width": 512, "height": 512})),
            "files": [{"repo": "a/b", "path": "x.gguf", "kind": "model", "size": gb * GB + 7}]})
    };
    let all = json!([
        model("talker", "chat", 5),
        model("maker", "code", 5),
        model("third", "chat", 5),
        model("medium", "code", 15),
        model("huge", "chat", 28),
        model("whole-only", "chat", 28),
        model("tiny", "chat", 0),
        model("painter", "image", 5),
    ]);
    std::fs::write(data.join("library.json"), all.to_string()).unwrap();
    let mut core = Core::new(data, |_| {}).unwrap();
    let gpu = |name: &str, vram_mb| Gpu {
        id: name.into(),
        name: name.into(),
        vram_mb,
        ..Default::default()
    };
    Arc::make_mut(Arc::get_mut(&mut core).unwrap().hw.get_mut()).gpus =
        vec![gpu("Big card", 24576), gpu("Small card", 12288)];
    let mut s = core.settings();
    s.cards = how;
    s.conductor = Some("talker".into());
    s.coder = Some("maker".into());
    s.image = Some("painter".into());
    core.set_settings(s).await.unwrap();
    (dir, core)
}

async fn on(core: &Arc<Core>, role: Role, id: &str) -> String {
    let l = core.load(role, Some(id), None).await.unwrap();
    assert_eq!(l.model, id);
    l.cards().unwrap_or("any").to_string()
}

fn loaded(core: &Core) -> Vec<String> {
    core.stage.current().into_iter().map(|c| c.0).collect()
}

async fn choose_main(core: &Core, id: &str) {
    let mut s = core.settings();
    s.main_card = Some(id.into());
    core.set_settings(s).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn two_models_work_at_the_same_time() {
    let (_d, core) = world(Cards::Apart).await;
    let talker = core.load(Role::Chat, None, None).await.unwrap();
    // Would wait forever if the two had to share.
    let maker = tokio::time::timeout(Duration::from_secs(20), core.load(Role::Code, None, None))
        .await
        .expect("both fit")
        .unwrap();
    assert_eq!((talker.cards(), maker.cards()), (Some("2"), Some("0")));
    drop(maker);
    // A third takes the card that is free while the chat model is still answering.
    assert_eq!(on(&core, Role::Chat, "third").await, "0");
    drop(talker);
    assert_eq!(loaded(&core), ["talker", "third"]);
    // Asking for one that is loaded moves nothing.
    assert_eq!(on(&core, Role::Code, "talker").await, "2");
    assert_eq!(loaded(&core), ["talker", "third"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_big_model_takes_both_cards_and_makes_room_again() {
    let (_d, core) = world(Cards::Apart).await;
    on(&core, Role::Chat, "talker").await;
    on(&core, Role::Code, "maker").await;
    assert_eq!(
        on(&core, Role::Code, "medium").await,
        "2",
        "only fits the big card"
    );
    assert_eq!(loaded(&core), ["medium", "maker"]);
    assert_eq!(on(&core, Role::Chat, "huge").await, "2,0");
    assert_eq!(loaded(&core), ["huge"]);
    assert_eq!(on(&core, Role::Code, "maker").await, "0");
    assert_eq!(loaded(&core), ["maker"], "the big one had to leave both");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_leaves_the_chat_model_alone() {
    let (_d, core) = world(Cards::Apart).await;
    let talker = core.load(Role::Chat, None, None).await.unwrap();
    on(&core, Role::Code, "maker").await;
    let r = ImageRequest {
        prompt: "a fox".into(),
        ..Default::default()
    };
    let c = CancellationToken::new();
    let draw = core.clone().draw(r.clone(), None, &c);
    tokio::time::timeout(Duration::from_secs(20), draw)
        .await
        .expect("does not wait for the answer")
        .unwrap();
    assert_eq!(loaded(&core), ["talker"]);
    drop(talker);
    on(&core, Role::Chat, "huge").await;
    core.clone().draw(r, None, &c).await.unwrap();
    assert!(loaded(&core).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_picks_the_main_card() {
    let (_d, core) = world(Cards::One).await;
    assert_eq!(on(&core, Role::Chat, "talker").await, "2");
    choose_main(&core, "Small card").await;
    assert_eq!(on(&core, Role::Chat, "talker").await, "0");
    assert_eq!(core.hw().vram_mb(), 12288);
    let mut s = core.settings();
    s.cards = Cards::Share;
    core.set_settings(s).await.unwrap();
    assert_eq!(on(&core, Role::Chat, "talker").await, "0");
    assert_eq!(
        on(&core, Role::Code, "medium").await,
        "2",
        "no room on the main one"
    );
    assert_eq!(on(&core, Role::Chat, "huge").await, "0,2");
    assert_eq!(loaded(&core), ["huge"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn falls_back_to_one_card() {
    let (_d, core) = world(Cards::Share).await;
    for _ in 0..2 {
        assert_eq!(on(&core, Role::Chat, "whole-only").await, "2");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn many_at_once_never_block_each_other() {
    let (_d, core) = world(Cards::Apart).await;
    let mut jobs = tokio::task::JoinSet::new();
    for n in 0..40 {
        let core = core.clone();
        jobs.spawn(async move {
            let id = ["talker", "huge", "maker", "third", "medium"][n % 5];
            if n % 7 == 3 {
                let r = ImageRequest {
                    prompt: "a fox".into(),
                    ..Default::default()
                };
                let c = CancellationToken::new();
                core.draw(r, None, &c).await.unwrap();
            } else {
                on(&core, Role::Chat, id).await;
            }
        });
    }
    tokio::time::timeout(Duration::from_secs(50), jobs.join_all())
        .await
        .expect("nobody waits in a circle");
}

#[tokio::test(flavor = "multi_thread")]
async fn reads_ahead_what_fits_in_memory() {
    let (_d, core) = world(Cards::One).await;
    let mut s = core.settings();
    s.conductor = Some("tiny".into());
    core.set_settings(s.clone()).await.unwrap();
    core.warm_up().await;
    let ready = core.overview().ready;
    if core.pc().ram_mb >= 15_000 {
        assert!(ready.contains(&"tiny".to_string()), "{ready:?}");
    }
    s.keep_ready = false;
    core.set_settings(s).await.unwrap();
    core.warm_up().await;
    assert!(core.overview().ready.is_empty());
}
