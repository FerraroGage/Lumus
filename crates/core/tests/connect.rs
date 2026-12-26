//! Connectors against a stand-in service with its own sign-in page, and a real browser
//! where one is installed.

#[path = "../examples/stand_in_service.rs"]
mod notes;

use axum::extract::{Form, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use lumus_core::connect::{browser, service, service::Service, Kind};
use lumus_core::Core;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Site {
    url: String,
    /// What the service accepts now.
    tokens: Mutex<Vec<String>>,
    challenge: Mutex<String>,
    renewals: AtomicUsize,
    issued: AtomicUsize,
    /// Seconds a new sign-in lasts.
    lasts: AtomicUsize,
}
type S = State<Arc<Site>>;

async fn mcp(State(s): S, h: HeaderMap, Json(q): Json<Value>) -> Response {
    let sent = h
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let good = s
        .tokens
        .lock()
        .unwrap()
        .iter()
        .any(|t| sent == format!("Bearer {t}"));
    if !good {
        let ask = format!(
            "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource\"",
            s.url
        );
        return (StatusCode::UNAUTHORIZED, [("www-authenticate", ask)]).into_response();
    }
    match notes::answer(&q) {
        Some(a) => Json(a).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

fn issue(s: &Site) -> Json<Value> {
    let n = s.issued.fetch_add(1, Ordering::SeqCst);
    let t = format!("access-{n}");
    *s.tokens.lock().unwrap() = vec![t.clone(), "pasted".into()];
    Json(
        json!({"access_token": t, "token_type": "Bearer", "expires_in": s.lasts.load(Ordering::SeqCst), "refresh_token": format!("renew-{n}")}),
    )
}

async fn token(State(s): S, Form(f): Form<HashMap<String, String>>) -> Response {
    let g = |k: &str| f.get(k).cloned().unwrap_or_default();
    if g("grant_type") == "refresh_token" {
        s.renewals.fetch_add(1, Ordering::SeqCst);
        if g("refresh_token") == "revoked" || s.lasts.load(Ordering::SeqCst) == 0 {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid_grant"})),
            )
                .into_response();
        }
        return issue(&s).into_response();
    }
    use base64::Engine;
    use sha2::Digest;
    let hash = sha2::Sha256::digest(g("code_verifier"));
    let hash = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hash);
    assert_eq!(
        hash,
        *s.challenge.lock().unwrap(),
        "the sign-in is protected with PKCE"
    );
    assert_eq!(g("code"), "abc");
    issue(&s).into_response()
}

async fn authorize(State(s): S, Query(q): Query<HashMap<String, String>>) -> Redirect {
    *s.challenge.lock().unwrap() = q["code_challenge"].clone();
    assert_eq!(q["code_challenge_method"], "S256");
    Redirect::to(&format!(
        "{}?code=abc&state={}&iss={}",
        q["redirect_uri"], q["state"], s.url
    ))
}

async fn site() -> Arc<Site> {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let s = Arc::new(Site {
        url,
        lasts: AtomicUsize::new(3600),
        tokens: Mutex::new(vec!["pasted".into()]),
        ..Default::default()
    });
    let resource = |State(s): S| async move {
        Json(json!({"resource": format!("{}/mcp", s.url), "authorization_servers": [s.url]}))
    };
    let app = Router::new()
        .route("/mcp", post(mcp))
        .route("/.well-known/oauth-protected-resource", get(resource))
        .route("/.well-known/oauth-protected-resource/mcp", get(resource))
        .route("/.well-known/oauth-authorization-server", get(|State(s): S| async move {
            Json(json!({"issuer": s.url, "authorization_endpoint": format!("{}/authorize", s.url), "token_endpoint": format!("{}/token", s.url), "registration_endpoint": format!("{}/register", s.url), "code_challenge_methods_supported": ["S256"], "response_types_supported": ["code"], "grant_types_supported": ["authorization_code", "refresh_token"], "token_endpoint_auth_methods_supported": ["none"], "authorization_response_iss_parameter_supported": true}))
        }))
        .route("/register", post(|Json(q): Json<Value>| async move {
            (StatusCode::CREATED, Json(json!({"client_id": "lumus-1", "client_name": q["client_name"], "redirect_uris": q["redirect_uris"], "token_endpoint_auth_method": "none"})))
        }))
        .route("/authorize", get(authorize))
        .route("/token", post(token))
        .with_state(s.clone());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    s
}

fn core() -> (tempfile::TempDir, Arc<Core>) {
    let t = tempfile::tempdir().unwrap();
    let c = Core::new(t.path().join("data"), |_| {}).unwrap();
    (t, c)
}

async fn add(core: &Core, s: &Site) -> String {
    let kind = Kind::Http {
        url: format!("{}/mcp", s.url),
        token: false,
    };
    core.add_connector("Notes", kind).await.unwrap()
}

/// Follows the sign-in page the way a browser would.
fn person(url: &str) {
    let url = url.to_string();
    tokio::spawn(async move {
        let r = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(url)
            .send()
            .await
            .unwrap();
        assert!(r.text().await.unwrap().contains("You are signed in"));
    });
}

fn state(core: &Core, id: &str) -> String {
    let v = core
        .connectors()
        .into_iter()
        .find(|c| c.connector.id == id)
        .unwrap();
    serde_json::to_value(v).unwrap()["state"]
        .as_str()
        .unwrap()
        .into()
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_and_calls_over_http_with_a_token() {
    let (_t, core) = core();
    let s = site().await;
    let id = add(&core, &s).await;
    let e = core
        .connect(&id, Some("wrong".into()), |_| panic!("no sign-in page"))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("did not accept this token"), "{e:#}");
    assert_eq!(state(&core, &id), "off");
    core.connect(&id, Some(" pasted ".into()), |_| panic!("no sign-in page"))
        .await
        .unwrap();
    assert_eq!(state(&core, &id), "on");
    let on = Service::open(&core, &core.connector(&id).unwrap())
        .await
        .unwrap();
    let tools = on.tools().await.unwrap();
    assert_eq!(tools.len(), 62);
    assert!(
        tools.iter().all(|t| !t.free),
        "nobody vouches for a server the user added"
    );
    let stop = CancellationToken::new();
    let r = on.call("list_notes", json!({}), &stop).await.unwrap();
    assert!(r.contains("notes"), "{r}");
    assert!(on.call("other_1", json!({}), &stop).await.is_err());
    on.close().await;
    let raw = std::fs::read_to_string(core.paths.settings()).unwrap();
    assert!(!raw.contains("pasted"), "tokens stay out of the settings");
    core.remove_connector(&id).await.unwrap();
    assert!(core.connector(&id).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_and_calls_as_a_local_program() {
    let (_t, core) = core();
    let exe = std::env::current_exe().unwrap();
    let name = format!("stand_in_service{}", std::env::consts::EXE_SUFFIX);
    let exe: PathBuf = exe
        .ancestors()
        .map(|d| d.join("examples").join(&name))
        .find(|p| p.is_file())
        .unwrap();
    let kind = Kind::Local {
        command: exe.to_string_lossy().into(),
        args: vec![],
    };
    let id = core.add_connector("Local notes", kind).await.unwrap();
    core.connect(&id, None, |_| {}).await.unwrap();
    let on = Service::open(&core, &core.connector(&id).unwrap())
        .await
        .unwrap();
    let r = on
        .call(
            "add_note",
            json!({"text": "milk"}),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(r, "Added.");
    on.close().await;
    let id = core
        .add_connector(
            "Gone",
            Kind::Local {
                command: "no-such-program-1".into(),
                args: vec![],
            },
        )
        .await
        .unwrap();
    let e = core.connect(&id, None, |_| {}).await.unwrap_err();
    assert!(e.to_string().contains("not found"), "{e:#}");
}

#[tokio::test(flavor = "multi_thread")]
async fn signs_in_and_renews() {
    let (_t, core) = core();
    let s = site().await;
    let id = add(&core, &s).await;
    // So short that the next use finds it expired.
    s.lasts.store(1, Ordering::SeqCst);
    core.connect(&id, None, person).await.unwrap();
    assert_eq!(state(&core, &id), "on");
    let c = core.connector(&id).unwrap();
    s.lasts.store(3600, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let before = s.renewals.load(Ordering::SeqCst);
    Service::open(&core, &c)
        .await
        .unwrap()
        .tools()
        .await
        .unwrap();
    assert!(
        s.renewals.load(Ordering::SeqCst) > before,
        "renewed without asking"
    );

    // Revoked: every token is refused and nothing can be renewed.
    s.tokens.lock().unwrap().clear();
    s.lasts.store(0, Ordering::SeqCst);
    let e = match Service::open(&core, &c).await {
        Ok(on) => on.tools().await.unwrap_err(),
        Err(e) => e,
    };
    assert!(service::wants_sign_in(&e), "{e:#}");
    assert!(e.to_string().contains("sign in again"));
    assert_eq!(state(&core, &id), "again");
    core.disconnect(&id).await.unwrap();
    assert_eq!(state(&core, &id), "off");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_abandoned_sign_in_ends() {
    let (_t, core) = core();
    let s = site().await;
    let id = add(&core, &s).await;
    *core.sign_in_wait.lock() = Duration::from_millis(300);
    let e = core.connect(&id, None, |_| {}).await.unwrap_err();
    assert!(e.to_string().contains("Nobody signed in"), "{e:#}");
    assert_eq!(state(&core, &id), "off");
}

const FORM: &str = r#"<title>Shop</title><h1>Tea shop</h1><p>Green tea costs 4 euros.</p>
<div style="display:none">hidden words</div>
<label>Search <input name=q></label><label>Password <input type=password name=p></label>
<select aria-label="Size"><option>Small</option><option>Large</option></select>
<button onclick="document.querySelector('p').textContent='In the basket: '+document.querySelector('[name=q]').value+' '+document.querySelector('select').value;alert('hi')">Add</button>
<a href="/second" target="_blank">More</a>"#;

fn number(text: &str, of: &str) -> u64 {
    let l = text
        .lines()
        .find(|l| l.contains(of))
        .unwrap_or_else(|| panic!("{of} is missing in:\n{text}"));
    l[1..l.find(']').unwrap()].parse().unwrap()
}

async fn try_browser(f: &browser::Found) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port());
    let app = Router::new()
        .route("/", get(|| async { Html(FORM) }))
        .route(
            "/second",
            get(|| async { Html("<title>Two</title><p>Second page</p>") }),
        );
    let app = app
        .route(
            "/files",
            get(|| async {
                Html("<a href=/tool.zip target=_blank>Tool</a><a href=/note.txt>Note</a><button onclick=\"\">Nothing</button>")
            }),
        )
        .route(
            "/tool.zip",
            get(|| async {
                let slow = async_stream::stream! {
                    for _ in 0..5 {
                        yield Ok::<_, std::io::Error>(vec![7u8; 100_000]);
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                };
                let h = [("content-disposition", "attachment; filename=\"tool 1.zip\"")];
                (h, axum::body::Body::from_stream(slow))
            }),
        )
        .route("/note.txt", get(|| async { "a note" }));
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let t = tempfile::tempdir().unwrap();
    let b = browser::Browser::open(f, t.path(), false).await.unwrap();
    b.go(&url).await.unwrap();
    let v = b.look().await.unwrap();
    assert!(
        v.text.contains("# Tea shop") && v.text.contains("4 euros"),
        "{}",
        v.text
    );
    assert!(!v.text.contains("hidden words"));
    b.fill(number(&v.text, "text box \"Search\""), "Oolong", false)
        .await
        .unwrap();
    b.fill(number(&v.text, "list \"Size\""), "large", false)
        .await
        .unwrap();
    let e = b
        .fill(number(&v.text, "private box"), "hunter2", false)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("private"), "{e:#}");
    b.click(number(&v.text, "button \"Add\"")).await.unwrap();
    let v = b.look().await.unwrap();
    assert!(v.text.contains("In the basket: Oolong Large"), "{}", v.text);
    b.click(number(&v.text, "link \"More\"")).await.unwrap();
    let v = b.look().await.unwrap();
    assert!(
        v.url.ends_with("/second") && v.text.contains("Second page"),
        "{} {}",
        v.url,
        v.text
    );
    assert!(b.click(9).await.is_err());
    b.back().await.unwrap();
    assert_eq!(b.look().await.unwrap().title, "Shop");

    // Files arrive whole, also those that a browser would show, and nothing is replaced.
    let to = t.path().join("Downloads");
    std::env::set_var("LUMUS_DOWNLOADS", &to);
    b.go(&format!("{url}files")).await.unwrap();
    let v = b.look().await.unwrap();
    for (what, name, long) in [
        ("link \"Tool\"", "tool 1.zip", 500_000),
        ("link \"Tool\"", "tool 1 (1).zip", 500_000),
        ("link \"Note\"", "note.txt", 6),
    ] {
        let n = browser::Get::Number(number(&v.text, what));
        let p = browser::hand_over(&b.download(n, |_| {}).await.unwrap()).unwrap();
        assert_eq!(p, to.join(name));
        assert_eq!(p.metadata().unwrap().len(), long);
    }
    let direct = format!("{url}tool.zip");
    let p = b.download(browser::Get::Url(&direct), |_| {}).await;
    assert_eq!(p.unwrap().metadata().unwrap().len(), 500_000);
    // Going there on purpose saves nothing.
    let _ = b.go(&direct).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let kept = std::fs::read_dir(&to).unwrap().count();
    assert_eq!(kept, 3);
    b.close().await;
}

/// Uses whatever is installed. The build server for Windows has all three.
#[tokio::test(flavor = "multi_thread")]
async fn reads_clicks_and_types() {
    // On Windows this puts them on the hidden desktop, as in the app.
    let helper = std::env::current_exe().unwrap();
    let helper = helper
        .ancestors()
        .map(|d| d.join("examples").join("stand_in_engine.exe"))
        .find(|p| p.is_file());
    if let Some(h) = helper {
        lumus_core::proc::allow_unseen(h);
    }
    let all = browser::found();
    println!("{all:?}");
    if std::env::var_os("LUMUS_NEED_BROWSERS").is_some() {
        assert_eq!(all.len(), 3, "Chrome, Edge and Firefox");
    }
    for f in &all {
        println!("trying {}", f.name);
        try_browser(f).await;
    }
}
