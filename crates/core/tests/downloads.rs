//! Downloads against a small copy of the parts of Hugging Face the app uses.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use luminaire_core::catalog::{FileKind, ModelFile};
use luminaire_core::downloads::{client, fetch, hub_files, hub_search};
use luminaire_core::CancellationToken;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn data() -> Vec<u8> {
    (0..300_000u32).flat_map(|i| i.to_le_bytes()).collect()
}

async fn file(
    State(hits): State<Arc<AtomicUsize>>,
    Path(p): Path<String>,
    h: HeaderMap,
) -> Response {
    let n = hits.fetch_add(1, Ordering::SeqCst);
    let d = data();
    if p.contains("gated") {
        return StatusCode::FORBIDDEN.into_response();
    }
    let from: usize = h
        .get("range")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes=")?.trim_end_matches('-').parse().ok())
        .unwrap_or(0);
    // The first answer is cut short, like a dropped connection.
    let to = if n == 0 { d.len() / 3 } else { d.len() };
    let code = if from > 0 {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    (code, d[from..to].to_vec()).into_response()
}

#[tokio::test(flavor = "multi_thread")]
async fn resumes_checks_and_explains() {
    let hits = Arc::new(AtomicUsize::new(0));
    let app = Router::new()
        .route("/api/models", get(|| async { Json(json!([{"id":"a/b-GGUF","downloads":5,"likes":1,"gated":false},{"id":"c/d","downloads":2,"gated":"auto"}])) }))
        .route("/api/models/{a}/{b}/tree/main", get(|| async { Json(json!([
            {"type":"file","path":"m-Q4.gguf","size":10,"lfs":{"size":9000}},
            {"type":"file","path":"mmproj-f16.gguf","size":10,"lfs":{"size":500}},
            {"type":"file","path":"big-00001-of-00003.gguf","size":10},
            {"type":"file","path":"README.md","size":10}])) }))
        .route("/api/models/{a}/{b}/paths-info/main", post(|Path((_, b)): Path<(String, String)>| async move {
            let d = data();
            let sha = if b == "damaged" { "00".repeat(32) } else { hex::encode(Sha256::digest(&d)) };
            Json(json!([{"path":"x","size":d.len(),"lfs":{"oid":sha,"size":d.len()}}]))
        }))
        .route("/{*p}", get(file))
        .with_state(hits.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::env::set_var("HF_ENDPOINT", format!("http://{}", l.local_addr().unwrap()));
    std::env::set_var("NO_PROXY", "127.0.0.1");
    tokio::spawn(async move { axum::serve(l, app).await });

    let t = tempfile::tempdir().unwrap();
    let http = client();
    let c = CancellationToken::new();
    let f = |repo: &str| ModelFile {
        repo: repo.into(),
        path: "sub/x y.gguf".into(),
        kind: FileKind::Model,
        size: 0,
    };

    let good = f("a/b");
    let p = good.local(t.path());
    let mut seen = 0;
    fetch(&http, &good, &p, "", &c, &mut |n, _| seen = n)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), data());
    assert_eq!(seen as usize, data().len());
    assert_eq!(hits.load(Ordering::SeqCst), 2, "picked up where it stopped");

    let bad = f("a/damaged");
    let e = fetch(&http, &bad, &bad.local(t.path()), "", &c, &mut |_, _| {})
        .await
        .unwrap_err();
    assert!(e.to_string().contains("damaged"), "{e}");
    assert!(!bad.local(t.path()).exists());

    let gated = f("a/gated");
    let e = fetch(
        &http,
        &gated,
        &gated.local(t.path()),
        "",
        &c,
        &mut |_, _| {},
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("terms"), "{e}");

    let r = hub_search(&http, "b", "").await.unwrap();
    assert!(!r[0].gated && r[1].gated);
    let v = hub_files(&http, "a/b", "").await.unwrap();
    assert_eq!(
        v.iter()
            .map(|f| (f.path.as_str(), f.kind))
            .collect::<Vec<_>>(),
        [
            ("mmproj-f16.gguf", FileKind::Vision),
            ("m-Q4.gguf", FileKind::Model)
        ]
    );
    assert!(hub_files(&http, "../x", "").await.is_err());
}
