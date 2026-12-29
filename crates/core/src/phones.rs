//! Lets the Lumus app on a phone use the models of this PC. The phone scans one code and is
//! connected. In the same network it talks to this PC directly, everywhere else through a
//! tunnel when the user allows it. Both ways are encrypted, and only a phone with the key from
//! the code gets an answer. Nothing but questions and answers goes through this door: no files,
//! no commands and no settings.

use crate::catalog::FileKind;
use crate::settings::new_token;
use crate::{downloads, engines, gateway, proc, Core, Event};
use anyhow::{Context, Result};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as Part, Query, Request, State};
use axum::http::{header, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

const PORT: u16 = 4519;
const MOST_JOBS: usize = 6;
/// An answer nobody asked for in this time is stopped, or thrown away once it is done.
const FORGOTTEN: Duration = Duration::from_secs(300);
const KEPT: Duration = Duration::from_secs(1800);
const NOTES: &str = "https://ntfy.sh";

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Phone {
    pub on: bool,
    /// Also from other networks, through a tunnel.
    pub away: bool,
}

/// What the Phone page shows.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneView {
    pub on: bool,
    pub away: bool,
    /// The code to scan, as a picture, and what is in it.
    pub code: Option<String>,
    pub link: Option<String>,
    /// The tunnel is open.
    pub open: bool,
    pub trouble: Option<String>,
    /// When a phone was last here, and what it calls itself.
    pub seen: Option<i64>,
    pub name: Option<String>,
}

#[derive(Default)]
pub struct Door {
    port: Mutex<Option<u16>>,
    pin: Mutex<String>,
    tunnel: Mutex<Option<String>>,
    trouble: Mutex<Option<String>>,
    seen: Mutex<Option<(i64, String)>>,
    jobs: Mutex<HashMap<String, Arc<Job>>>,
    making: Mutex<()>,
    pub(crate) moved: Notify,
}

#[derive(Serialize, Deserialize)]
struct Identity {
    key: String,
    /// The certificate and its private key.
    cert: String,
    secret: String,
}

fn identity(core: &Core) -> Result<Identity> {
    // The window asks while the door opens. Both have to get the same key.
    let _one = core.door.making.lock();
    if let Some(i) = core.vault.get("phone").and_then(|s| serde_json::from_str(&s).ok()) {
        return Ok(i);
    }
    let made = rcgen::generate_simple_self_signed(vec!["lumus.local".to_string()])?;
    let i = Identity {
        // No signs in it, so it goes into an address as it is.
        key: format!("{}{}", new_token(), new_token()).replace("pl-", ""),
        cert: made.cert.pem(),
        secret: made.signing_key.serialize_pem(),
    };
    core.vault.set("phone", Some(&serde_json::to_string(&i)?))?;
    Ok(i)
}

/// What the phone recognizes this PC by, instead of an authority that knows it.
fn pin(cert: &str) -> Result<String> {
    let body: String = cert.lines().filter(|l| !l.starts_with("-----")).collect();
    let der = base64::engine::general_purpose::STANDARD.decode(body)?;
    Ok(hex::encode(Sha256::digest(der)))
}

fn host() -> Option<String> {
    let n = sysinfo::System::host_name()?;
    let n = n.split('.').next()?.to_lowercase();
    let ok = !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    ok.then_some(n)
}

/// Ways to this PC that need no internet.
fn near(port: u16) -> Vec<String> {
    let mut out: Vec<String> = gateway::address().map(|a| format!("{a}:{port}")).into_iter().collect();
    // Windows answers to its name in the network, also after its address has changed.
    out.extend(host().map(|h| format!("{h}.local:{port}")));
    out
}

fn link(key: &str, pin: &str, near: &[String], away: Option<&str>) -> String {
    let e = downloads::encode;
    let mut s = format!("lumus://connect?v=2&key={key}&pin={pin}&lan={}", e(&near.join(",")));
    if let Some(u) = away {
        s.push_str(&format!("&url={}", e(u)));
    }
    if let Some(h) = host() {
        s.push_str(&format!("&name={}", e(&h)));
    }
    s
}

fn picture(link: &str) -> Option<String> {
    let c = qrcode::QrCode::with_error_correction_level(link, qrcode::EcLevel::L).ok()?;
    let s = c
        .render::<qrcode::render::svg::Color>()
        .quiet_zone(true)
        .dark_color(qrcode::render::svg::Color("#000"))
        .light_color(qrcode::render::svg::Color("#fff"))
        .build();
    s.find("<svg").map(|i| s[i..].to_string())
}

impl Core {
    pub fn phone_view(&self) -> PhoneView {
        let s = self.settings().phone;
        let port = *self.door.port.lock();
        let tunnel = self.door.tunnel.lock().clone();
        let seen = self.door.seen.lock().clone();
        let mut v = PhoneView {
            on: s.on,
            away: s.away,
            open: tunnel.is_some(),
            trouble: self.door.trouble.lock().clone(),
            seen: seen.as_ref().map(|s| s.0),
            name: seen.map(|s| s.1),
            ..Default::default()
        };
        // Before the door is open there is nothing to scan.
        let i = port.filter(|_| s.on).and_then(|p| Some((p, identity(self).ok()?)));
        if let Some((port, i)) = i {
            let l = link(&i.key, &self.door.pin.lock(), &near(port), tunnel.as_deref());
            v.code = picture(&l);
            v.link = Some(l);
        }
        v
    }

    /// Every phone that was connected has to scan the new code.
    pub fn new_phone_key(&self) -> Result<()> {
        self.vault.set("phone", None)?;
        *self.door.seen.lock() = None;
        self.door.moved.notify_waiters();
        Ok(())
    }

    /// Opens and closes the door as the settings say, for as long as the app runs.
    pub(crate) async fn mind_the_door(self: Arc<Self>) {
        loop {
            let moved = self.door.moved.notified();
            tokio::pin!(moved);
            moved.as_mut().enable();
            let s = self.settings().phone;
            if !s.on {
                moved.await;
                continue;
            }
            tokio::select! {
                r = open(&self, s.away) => {
                    if let Err(e) = r {
                        tracing::warn!("the phone door closed: {e:#}");
                        *self.door.trouble.lock() = Some(format!("{e:#}"));
                        self.emit(Event::Changed);
                        tokio::time::sleep(Duration::from_secs(20)).await;
                    }
                }
                _ = &mut moved => {}
            }
            *self.door.port.lock() = None;
            *self.door.tunnel.lock() = None;
            self.door.jobs.lock().drain().for_each(|(_, j)| j.stop.cancel());
            self.emit(Event::Changed);
        }
    }
}

async fn open(core: &Arc<Core>, away: bool) -> Result<()> {
    let i = identity(core)?;
    *core.door.pin.lock() = pin(&i.cert)?;
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem(i.cert.into_bytes(), i.secret.into_bytes()).await?;
    let mut free = None;
    for p in PORT..PORT + 12 {
        if let Ok(l) = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, p)) {
            free = Some((l, p));
            break;
        }
    }
    let (l, port) = free.context("Another program uses the ports for the phone app. Restart your PC and try again.")?;
    l.set_nonblocking(true)?;
    let app = router(core.clone(), i.key.clone());
    let server = axum_server::from_tcp_rustls(l, tls)?.serve(app.into_make_service());
    *core.door.port.lock() = Some(port);
    *core.door.trouble.lock() = None;
    core.emit(Event::Changed);
    tracing::info!("phones can connect on port {port}");
    let tidy = async {
        loop {
            tokio::time::sleep(Duration::from_secs(20)).await;
            core.door.tidy();
        }
    };
    tokio::select! {
        r = server => r.map_err(Into::into),
        _ = tunnel(core, port, &i.key), if away => Ok(()),
        _ = tidy => Ok(()),
    }
}

// ---- the tunnel ----

/// The small program from Cloudflare that opens a way in without touching the router.
async fn tunnel_program(core: &Core) -> Result<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("LUMUS_TUNNEL") {
        return Ok(p.into());
    }
    let name = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", _) => "cloudflared-windows-amd64.exe",
        ("linux", "aarch64") => "cloudflared-linux-arm64",
        ("linux", _) => "cloudflared-linux-amd64",
        _ => anyhow::bail!("There is no tunnel for this system."),
    };
    let to = core.paths.engines().join("tunnel").join(format!("cloudflared{}", std::env::consts::EXE_SUFFIX));
    if to.is_file() {
        return Ok(to);
    }
    let all = engines::releases(&core.http, "cloudflare/cloudflared", 4).await?;
    let a = all
        .iter()
        .filter(|r| !r.draft)
        .find_map(|r| r.assets.iter().find(|a| a.name == name))
        .context("The tunnel could not be downloaded. Try again later.")?;
    let sha = a.digest.as_deref().and_then(|d| d.strip_prefix("sha256:"));
    let stop = CancellationToken::new();
    downloads::fetch_url(&core.http, &a.browser_download_url, &to, a.size, sha, "", "GitHub", &stop, &mut |_, _| {}).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(to)
}

fn tunnel_address(line: &str) -> Option<String> {
    let at = line.find("https://")?;
    let u: String = line[at..].chars().take_while(|c| !c.is_whitespace() && *c != '|').collect();
    let h = u.strip_prefix("https://")?.trim_end_matches('/');
    let name = h.strip_suffix(".trycloudflare.com")?;
    let ok = name != "api" && !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    ok.then(|| format!("https://{h}"))
}

/// Keeps a tunnel open. It gets a new address each time, which the phone learns from a note.
async fn tunnel(core: &Arc<Core>, port: u16, key: &str) {
    let mut pause = 5;
    loop {
        let began = Instant::now();
        if let Err(e) = one_tunnel(core, port, key).await {
            tracing::warn!("tunnel: {e:#}");
            *core.door.trouble.lock() = Some("The way in from other networks is not open right now. Lumus keeps trying. In your own network the phone works all the same.".into());
        }
        *core.door.tunnel.lock() = None;
        core.emit(Event::Changed);
        if began.elapsed() > Duration::from_secs(300) {
            pause = 5;
        }
        tokio::time::sleep(Duration::from_secs(pause)).await;
        pause = (pause * 2).min(300);
    }
}

async fn one_tunnel(core: &Arc<Core>, port: u16, key: &str) -> Result<()> {
    let exe = tunnel_program(core).await?;
    let mut cmd = Command::new(exe);
    cmd.args(["tunnel", "--no-autoupdate", "--no-tls-verify", "--url", &format!("https://127.0.0.1:{port}")])
        // Settings of another tunnel on this PC would get in the way.
        .args(["--config", if cfg!(windows) { "NUL" } else { "/dev/null" }])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    proc::prepare(&mut cmd);
    let mut child = cmd.spawn().context("The tunnel could not be started")?;
    let mut lines = BufReader::new(child.stderr.take().context("no output")?).lines();
    let find = async {
        while let Ok(Some(l)) = lines.next_line().await {
            if let Some(u) = tunnel_address(&l) {
                return Some(u);
            }
        }
        None
    };
    let url = tokio::time::timeout(Duration::from_secs(60), find).await.ok().flatten().context("The tunnel did not open")?;
    *core.door.tunnel.lock() = Some(url.clone());
    *core.door.trouble.lock() = None;
    core.emit(Event::Changed);
    let drain = async { while let Ok(Some(_)) = lines.next_line().await {} };
    let tell = async {
        loop {
            // Notes are kept for twelve hours over there.
            let ok = leave_note(&core.http, key, port, &url).await;
            if let Err(e) = &ok {
                tracing::warn!("the phone could not be told the new address: {e:#}");
            }
            tokio::time::sleep(Duration::from_secs(if ok.is_ok() { 5 * 3600 } else { 120 })).await;
        }
    };
    tokio::select! {
        _ = child.wait() => {}
        _ = drain => {}
        _ = tell => {}
    }
    Ok(())
}

/// Where the note lies and what locks it. Both come from the key, so only the phone knows them.
fn note_secrets(key: &str) -> (String, [u8; 32]) {
    let h = |what: &str| Sha256::digest(format!("{key} {what}").as_bytes());
    (format!("lumus{}", &hex::encode(h("place"))[..40]), h("lock").into())
}

fn lock(key: &str, text: &str) -> Result<String> {
    use ring::aead;
    let bad = |_| anyhow::anyhow!("encryption failed");
    let k = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM, &note_secrets(key).1).map_err(bad)?);
    let nonce: [u8; 12] = rand::random();
    let mut b = text.as_bytes().to_vec();
    k.seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::empty(), &mut b).map_err(bad)?;
    Ok(base64::engine::general_purpose::STANDARD.encode([nonce.to_vec(), b].concat()))
}

/// Puts the new address where the phone looks for it when it cannot find this PC any more.
async fn leave_note(http: &reqwest::Client, key: &str, port: u16, url: &str) -> Result<()> {
    let text = json!({"url": url, "lan": near(port)}).to_string();
    let base = std::env::var("LUMUS_NOTES").unwrap_or_else(|_| NOTES.into());
    http.post(format!("{base}/{}", note_secrets(key).0))
        .body(lock(key, &text)?)
        .timeout(Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

// ---- what a phone may ask ----

struct Job {
    text: Mutex<Written>,
    news: Notify,
    stop: CancellationToken,
}

struct Written {
    status: Option<u16>,
    kind: Option<String>,
    text: String,
    done: bool,
    asked: Instant,
}

impl Door {
    fn tidy(&self) {
        self.jobs.lock().retain(|_, j| {
            let w = j.text.lock();
            let idle = w.asked.elapsed();
            if !w.done && idle > FORGOTTEN {
                j.stop.cancel();
            }
            idle < KEPT
        });
    }
}

type Shared = (Arc<Core>, String);

fn router(core: Arc<Core>, key: String) -> Router {
    let s: Shared = (core, key);
    Router::new()
        .route("/lumus/info", get(info))
        .route("/lumus/jobs/{id}", post(start).get(collect).delete(drop_job))
        .layer(axum::middleware::from_fn_with_state(s.clone(), guard))
        .layer(DefaultBodyLimit::max(48 << 20))
        .with_state(s)
}

fn no(s: StatusCode, msg: &str) -> Response {
    (s, Json(json!({"error": {"message": msg}}))).into_response()
}

async fn guard(State((core, key)): State<Shared>, req: Request, next: Next) -> Response {
    let (auth, name) = {
        let h = |k: &str| req.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        (h("authorization"), h("x-lumus-phone"))
    };
    let ask_first = req.method() == Method::OPTIONS;
    let mut r = if ask_first {
        StatusCode::NO_CONTENT.into_response()
    } else {
        if gateway::same(&auth, &format!("Bearer {key}")) {
            let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
            let first = {
                let mut seen = core.door.seen.lock();
                let first = seen.as_ref().is_none_or(|s| s.1 != name);
                *seen = Some((crate::store::now(), name));
                first
            };
            if first {
                core.emit(Event::Changed);
            }
            next.run(req).await
        } else {
            // Guessing a key of this length is hopeless. This keeps the trying cheap as well.
            tokio::time::sleep(Duration::from_millis(400)).await;
            no(StatusCode::UNAUTHORIZED, "This PC does not know the phone any more. Scan the code in Lumus on the PC again.")
        }
    };
    // The phone app is a page of its own. The key, not the address of the page, decides.
    let h = r.headers_mut();
    for (k, v) in [
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        (header::ACCESS_CONTROL_ALLOW_HEADERS, "authorization, content-type, x-lumus-phone"),
        (header::ACCESS_CONTROL_ALLOW_METHODS, "GET, POST, DELETE"),
        (header::ACCESS_CONTROL_MAX_AGE, "7200"),
        (header::CACHE_CONTROL, "no-store"),
    ] {
        h.insert(k, header::HeaderValue::from_static(v));
    }
    r
}

async fn info(State((core, _)): State<Shared>) -> Response {
    let m = match core.pick(crate::catalog::Role::Chat) {
        Ok(m) => m,
        Err(e) => return no(StatusCode::CONFLICT, &format!("{e:#}")),
    };
    let port = core.door.port.lock().unwrap_or(PORT);
    let models: Vec<Value> = core
        .ready_models()
        .iter()
        .filter(|m| m.is_text())
        .map(|m| json!({"id": m.id, "name": m.name, "vision": m.files.iter().any(|f| f.kind == FileKind::Vision)}))
        .collect();
    let c = core.clone();
    // The phone just opened the app, so the first question will come soon.
    tokio::spawn(async move { c.get_ready(None).await });
    Json(json!({
        "app": "lumus-remote", "version": 1, "pc": true,
        "name": host(), "model": m.name, "context": core.settings().context,
        "vision": m.files.iter().any(|f| f.kind == FileKind::Vision),
        "gpu": core.pc().cards().next().map(|g| g.name.clone()), "idle": 0,
        "models": models, "lan": near(port), "url": core.door.tunnel.lock().clone(),
    }))
    .into_response()
}

fn good_id(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

#[derive(Deserialize)]
struct Order {
    path: String,
    body: Value,
}

async fn start(State((core, _)): State<Shared>, Part(id): Part<String>, body: Bytes) -> Response {
    let Ok(o) = serde_json::from_slice::<Order>(&body) else {
        return no(StatusCode::BAD_REQUEST, "The request is not valid.");
    };
    if !good_id(&id) || o.path != "/v1/chat/completions" || !o.body.is_object() {
        return no(StatusCode::BAD_REQUEST, "The phone app and Lumus on the PC do not fit together. Update both.");
    }
    core.door.tidy();
    let job = {
        let mut all = core.door.jobs.lock();
        // Starting the same one twice is one job, so an app can safely try again.
        if all.contains_key(&id) {
            return Json(json!({})).into_response();
        }
        if all.values().filter(|j| !j.text.lock().done).count() >= MOST_JOBS {
            return no(StatusCode::TOO_MANY_REQUESTS, "The PC is still busy with other answers.");
        }
        let w = Written { status: None, kind: None, text: String::new(), done: false, asked: Instant::now() };
        let j = Arc::new(Job { text: Mutex::new(w), news: Notify::new(), stop: CancellationToken::new() });
        all.insert(id, j.clone());
        j
    };
    tokio::spawn(async move {
        tokio::select! {
            _ = job.stop.cancelled() => {}
            _ = run(&core, &job, o.body) => {}
        }
        job.text.lock().done = true;
        job.news.notify_waiters();
    });
    Json(json!({})).into_response()
}

async fn run(core: &Arc<Core>, job: &Job, mut body: Value) {
    let wanted = body["model"].as_str().unwrap_or("").to_string();
    if core.installed_model(&wanted).is_err() {
        let think = body["chat_template_kwargs"]["enable_thinking"] == true;
        let hard = think || body["messages"].as_array().and_then(|m| m.last()).is_some_and(|m| crate::llm::estimate(m) > 1600);
        body["model"] = json!(core.model_for(hard).await.unwrap_or("lumus-chat".into()));
    }
    let r = gateway::complete(core.clone(), body).await;
    let status = r.status().as_u16();
    let kind = r.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(str::to_string);
    {
        let mut w = job.text.lock();
        (w.status, w.kind) = (Some(status), kind);
    }
    job.news.notify_waiters();
    let mut s = r.into_body().into_data_stream();
    let mut raw: Vec<u8> = vec![];
    while let Some(Ok(b)) = futures_util::StreamExt::next(&mut s).await {
        raw.extend_from_slice(&b);
        // A letter can be cut in half between two pieces.
        let good = match std::str::from_utf8(&raw) {
            Ok(_) => raw.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => raw.len(),
        };
        let rest = raw.split_off(good);
        job.text.lock().text.push_str(&String::from_utf8_lossy(&raw));
        raw = rest;
        job.news.notify_waiters();
    }
}

#[derive(Deserialize)]
struct From {
    #[serde(default)]
    at: usize,
    #[serde(default)]
    wait: u64,
}

async fn collect(State((core, _)): State<Shared>, Part(id): Part<String>, Query(q): Query<From>) -> Response {
    let Some(j) = core.door.jobs.lock().get(&id).cloned() else {
        return no(StatusCode::NOT_FOUND, "This answer is no longer here.");
    };
    let end = tokio::time::Instant::now() + Duration::from_secs(q.wait.min(25));
    loop {
        let news = j.news.notified();
        tokio::pin!(news);
        news.as_mut().enable();
        {
            let mut w = j.text.lock();
            w.asked = Instant::now();
            let from = if w.text.is_char_boundary(q.at) { q.at.min(w.text.len()) } else { 0 };
            if w.text.len() > from || w.done || tokio::time::Instant::now() >= end {
                let v = json!({"status": w.status, "type": w.kind, "text": w.text[from..], "at": w.text.len(), "done": w.done});
                return Json(v).into_response();
            }
        }
        let _ = tokio::time::timeout_at(end, news).await;
    }
}

async fn drop_job(State((core, _)): State<Shared>, Part(id): Part<String>) -> Response {
    if let Some(j) = core.door.jobs.lock().remove(&id) {
        j.stop.cancel();
    }
    Json(json!({})).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_address_of_the_tunnel() {
        assert_eq!(
            tunnel_address("2026-12-28 INF |  https://nice-cat-9.trycloudflare.com   |").as_deref(),
            Some("https://nice-cat-9.trycloudflare.com")
        );
        for no in ["https://api.trycloudflare.com", "see https://developers.cloudflare.com/x", "https://a.b.trycloudflare.com", "nothing"] {
            assert!(tunnel_address(no).is_none(), "{no}");
        }
    }

    #[test]
    fn notes_can_only_be_read_with_the_key() {
        use ring::aead;
        if std::env::var_os("SHOW").is_some() {
            // One for the test of the phone app, ui/tests/phone.test.ts.
            println!("{}", lock("sample", r#"{"url":"https://nice-cat-9.trycloudflare.com","lan":["192.168.1.20:4519","evil.com:80"]}"#).unwrap());
        }
        let n = lock("secret", "hello").unwrap();
        let open = |key: &str| {
            let b = base64::engine::general_purpose::STANDARD.decode(&n).unwrap();
            let k = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM, &note_secrets(key).1).unwrap());
            let nonce = aead::Nonce::try_assume_unique_for_key(&b[..12]).unwrap();
            let mut m = b[12..].to_vec();
            k.open_in_place(nonce, aead::Aad::empty(), &mut m).ok().map(|m| m.to_vec())
        };
        assert_eq!(open("secret").as_deref(), Some(&b"hello"[..]));
        assert!(open("other").is_none());
        assert_ne!(note_secrets("secret").0, note_secrets("other").0);
    }

    #[test]
    fn two_who_ask_at_once_get_the_same_key() {
        for _ in 0..20 {
            let t = tempfile::tempdir().unwrap();
            let core = Core::new(t.path().into(), |_| {}).unwrap();
            let start = std::sync::Barrier::new(4);
            let keys: Vec<String> = std::thread::scope(|s| {
                let all: Vec<_> = (0..4).map(|_| s.spawn(|| { start.wait(); identity(&core).unwrap().key })).collect();
                all.into_iter().map(|h| h.join().unwrap()).collect()
            });
            assert!(keys.iter().all(|k| *k == keys[0]), "{keys:?}");
        }
    }

    #[test]
    fn makes_a_link_and_a_code() {
        let l = link(&"a".repeat(64), &"b".repeat(64), &["192.168.1.5:4519".into()], Some("https://x.trycloudflare.com"));
        assert!(l.starts_with("lumus://connect?v=2&key=aaa") && l.contains("&lan=192.168.1.5%3A4519&url=https%3A%2F%2Fx."), "{l}");
        assert!(picture(&l).unwrap().starts_with("<svg"));
    }
}
