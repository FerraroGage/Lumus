//! The search for new models, against a small copy of the parts of Hugging Face it uses.

use axum::extract::Path;
use axum::routing::get;
use axum::{Json, Router};
use lumus_core::catalog::Role;
use lumus_core::Core;
use serde_json::{json, Value};
use std::path::PathBuf;

fn engine() -> PathBuf {
    let name = format!("stand_in_engine{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .unwrap()
        .ancestors()
        .map(|d| d.join("examples").join(&name))
        .find(|p| p.is_file())
        .expect("the stand-in engine is built with the tests")
}

fn repo(id: &str, change: Value) -> Value {
    let now = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let mut m = json!({"id": id, "createdAt": now, "downloads": 9000, "gated": false, "pipeline_tag": "text-generation",
        "tags": ["gguf", format!("base_model:{id}")], "gguf": {"architecture": "testfamily", "total": 1_600_000_000}});
    for (k, v) in change.as_object().unwrap() {
        m[k] = v.clone();
    }
    m
}

#[tokio::test(flavor = "multi_thread")]
async fn finds_what_runs_here_and_lets_the_model_choose() {
    let list = json!([
        repo("new/Small-Talk-GGUF", json!({})),
        repo(
            "new/Unknown-Kind",
            json!({"gguf": {"architecture": "otherfamily"}})
        ),
        repo("new/Old", json!({"createdAt": "2024-01-01T00:00:00.000Z"})),
        repo("new/Nobody-Uses-It", json!({"downloads": 3})),
        repo("new/Locked", json!({"gated": "manual"})),
        repo("new/Pictures", json!({"pipeline_tag": "text-to-image"})),
        repo(
            "new/Small-Talk-Repacked",
            json!({"tags": ["base_model:new/Small-Talk-GGUF"]})
        ),
        repo("new/Giant", json!({})),
        repo("new/Tiny-Maker-Uncensored-GGUF", json!({})),
    ]);
    let app = Router::new()
        .route("/api/models", get(move || async move { Json(list) }))
        .route("/api/models/{a}/{b}/tree/main", get(|Path((_, b)): Path<(String, String)>| async move {
            let gb = if b == "Giant" { 900 } else { 1 } * 1_000_000_000u64;
            Json(json!([
                {"path": "m-Q2_K.gguf", "size": gb / 2}, {"path": "m-Q4_K_M.gguf", "size": gb}, {"path": "helper-Q8_0.gguf", "size": 2_000_000}, {"path": "m-BF16.gguf", "size": gb + 1},
                {"path": "mmproj.gguf", "size": 5}]))
        }))
        .route("/{a}/{b}/raw/main/README.md", get(|| async { "A small model that is good at many things." }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::env::set_var("HF_ENDPOINT", format!("http://{}", l.local_addr().unwrap()));
    std::env::set_var("NO_PROXY", "127.0.0.1");
    std::env::set_var("LUMUS_TEXT_ENGINE", engine());
    tokio::spawn(async move { axum::serve(l, app).await });

    let dir = tempfile::tempdir().unwrap();
    let core = Core::new(dir.path().join("data"), |_| {}).unwrap();

    // Without a chat model the list is there, only without its remarks.
    core.find_models().await.unwrap();
    let f = core.finds();
    let names: Vec<&str> = f.list.iter().map(|m| m.repo.as_str()).collect();
    assert_eq!(
        names,
        ["new/Small-Talk-GGUF", "new/Tiny-Maker-Uncensored-GGUF"]
    );
    assert!(f.checked > 0 && f.list[0].why.is_empty());
    assert_eq!(f.list[0].file.path, "m-Q4_K_M.gguf");
    assert_eq!(f.list[0].name, "Small Talk");
    assert!(f.list[1].uncensored && f.list[1].vision.is_some());

    let p = dir.path().join("talker.gguf");
    std::fs::write(&p, "weights").unwrap();
    let id = core.add_file(p, Role::Chat).unwrap();
    let mut s = core.settings();
    s.conductor = Some(id);
    core.set_settings(s).await.unwrap();
    core.find_models().await.unwrap();
    let f = core.finds();
    assert_eq!(f.list.len(), 1, "{:?}", f.list);
    assert_eq!(f.list[0].repo, "new/Tiny-Maker-Uncensored-GGUF");
    assert_eq!(f.list[0].role, Role::Code);
    assert_eq!(f.list[0].why, "Writes small programs. See for more");
    assert!(!core.is_finding());
    core.shutdown().await;
}
