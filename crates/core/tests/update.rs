//! Finding, checking and keeping a new version, with a stand-in for GitHub.

use axum::{routing::get, Json, Router};
use lumus_core::{paths::Paths, update};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

#[tokio::test]
async fn downloads_once_and_refuses_a_damaged_installer() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let body = vec![7u8; 300_000];
    let sha = hex::encode(Sha256::digest(&body));
    let hits = Arc::new(AtomicUsize::new(0));
    let wrong = Arc::new(AtomicBool::new(false));

    let (u, w, size) = (at.clone(), wrong.clone(), body.len());
    let release = move || {
        let digest = if w.load(Ordering::SeqCst) {
            "0".repeat(64)
        } else {
            sha.clone()
        };
        let r = |tag: &str, pre: bool| {
            json!({"tag_name": tag, "draft": false, "prerelease": pre, "body": "Fixes", "html_url": u, "assets": [
                {"name": update::SETUP, "size": size, "digest": format!("sha256:{digest}"), "browser_download_url": format!("{u}/setup")}]})
        };
        let all = json!([r("v99.0.0", true), r("v9.9.9", false), r("v0.0.1", false)]);
        async move { Json(all) }
    };
    let h = hits.clone();
    let setup = move || {
        h.fetch_add(1, Ordering::SeqCst);
        async move { body }
    };
    let app = Router::new()
        .route(&format!("/repos/{}/releases", update::REPO), get(release))
        .route("/setup", get(setup));
    tokio::spawn(async move { axum::serve(l, app).await });
    std::env::set_var("LUMUS_GITHUB_API", &at);
    std::env::set_var("NO_PROXY", "127.0.0.1");

    let t = tempfile::tempdir().unwrap();
    let paths = Paths {
        root: t.path().into(),
    };
    let http = reqwest::Client::new();

    let u = update::check(&http).await.unwrap().unwrap();
    assert_eq!(u.version, "9.9.9", "skips the pre-release");

    let p = update::download(&http, &paths, &mut |_, _| {})
        .await
        .unwrap();
    assert_eq!(std::fs::metadata(&p).unwrap().len(), 300_000);
    let again = update::download(&http, &paths, &mut |_, _| {})
        .await
        .unwrap();
    assert_eq!(
        (again, hits.load(Ordering::SeqCst)),
        (p.clone(), 1),
        "kept from before"
    );

    // A file that was changed on disk is fetched again, not trusted.
    std::fs::write(&p, b"something else").unwrap();
    update::download(&http, &paths, &mut |_, _| {})
        .await
        .unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    wrong.store(true, Ordering::SeqCst);
    assert!(update::download(&http, &paths, &mut |_, _| {})
        .await
        .is_err());
    assert!(!p.exists(), "a damaged installer is never left to run");
}
