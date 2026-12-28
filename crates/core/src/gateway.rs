//! Local HTTP server for other programs: the Claude and OpenAI message formats,
//! passed through to the engine, and an MCP endpoint that offers the local
//! models as tools. Always needs the key, and listens on this machine only unless the user lets
//! the network in.

use crate::catalog::Role;
use crate::settings::OwnModel;
use crate::Core;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Multipart, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// A web page can point its own domain at 127.0.0.1, but cannot fake this header.
pub fn is_local_host(h: &HeaderMap) -> bool {
    let Some(host) = h.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let name = host.rsplit_once(':').map(|(n, _)| n).unwrap_or(host);
    name == "127.0.0.1" || name == "localhost"
}

pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

async fn guard(State(core): State<Arc<Core>>, req: Request, next: Next) -> Response {
    let network = core.settings().network;
    if !network && !is_local_host(req.headers()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let path = req.uri().path();
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>();
    // These tools read and write files of this PC.
    if path == "/mcp" && peer.is_some_and(|p| !p.0.ip().is_loopback()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if path != "/health" {
        let h = req.headers();
        let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("");
        let key = get("authorization")
            .strip_prefix("Bearer ")
            .unwrap_or(get("x-api-key"));
        if !same(key, &core.settings().gateway_token) {
            return error(
                StatusCode::UNAUTHORIZED,
                "authentication_error",
                "Wrong key. For Claude Code, press Connect on the Connectors page in Lumus. For other programs, copy the key in Settings under Connections.",
            );
        }
    }
    next.run(req).await
}

fn error(s: StatusCode, kind: &str, msg: &str) -> Response {
    (
        s,
        Json(json!({"type":"error","error":{"type":kind,"message":msg}})),
    )
        .into_response()
}

/// What a model name in a request stands for.
pub struct Asked {
    pub id: Option<String>,
    pub role: Role,
    pub own: Option<OwnModel>,
    /// False for a name that means nothing here, which then gets the coding model.
    pub known: bool,
}

/// Finds a model by its id, by the name of an own model, or by the job it should do.
pub fn resolve(core: &Core, name: &str) -> Asked {
    let name = name.strip_suffix(":latest").unwrap_or(name);
    let text = |id: &str| {
        core.installed_model(id)
            .ok()
            .filter(|m| m.is_text() || m.has(Role::Embed))
            .map(|m| m.id)
    };
    let own = core
        .settings()
        .own_models
        .into_iter()
        .find(|m| m.id == name);
    if let Some(own) = own {
        return Asked {
            id: own.base.as_deref().and_then(text),
            role: Role::Chat,
            own: Some(own),
            known: true,
        };
    }
    let id = text(name);
    Asked {
        known: id.is_some() || matches!(name, "lumus-chat" | "lumus-code"),
        id,
        role: if name == "lumus-chat" {
            Role::Chat
        } else {
            Role::Code
        },
        own: None,
    }
}

impl Asked {
    pub fn model(&self, core: &Core) -> anyhow::Result<crate::catalog::Model> {
        match &self.id {
            Some(id) => core.installed_model(id),
            None => core.pick(self.role),
        }
    }

    pub fn only_searches(&self, core: &Core) -> bool {
        self.model(core).is_ok_and(|m| !m.is_text())
    }

    /// Puts the prompt and temperature of an own model into a request.
    pub fn dress(&self, path: &str, v: &mut Value) {
        let Some(own) = &self.own else {
            return;
        };
        if let (Some(t), true) = (own.temperature, v["temperature"].is_null()) {
            v["temperature"] = json!(t);
        }
        let rules = own.prompt.trim();
        if rules.is_empty() {
            return;
        }
        let join = |old: &str| match old {
            "" => rules.to_string(),
            o => format!("{rules}\n\n{o}"),
        };
        match path {
            "/v1/chat/completions" => {
                let Some(list) = v["messages"].as_array_mut() else {
                    return;
                };
                let first = list
                    .first_mut()
                    .filter(|m| matches!(m["role"].as_str(), Some("system" | "developer")));
                match first {
                    Some(m) if m["content"].is_string() => {
                        m["content"] = json!(join(m["content"].as_str().unwrap_or("")));
                    }
                    Some(m) => {
                        let mut all = vec![json!({"type": "text", "text": rules})];
                        all.append(&mut blocks(m["content"].take()));
                        m["content"] = json!(all);
                    }
                    None => list.insert(0, json!({"role": "system", "content": rules})),
                }
            }
            "/v1/messages" | "/v1/messages/count_tokens" => {
                let mut all = vec![json!({"type": "text", "text": rules})];
                all.append(&mut blocks(v["system"].take()));
                v["system"] = json!(all);
            }
            "/v1/responses" => {
                v["instructions"] = json!(join(v["instructions"].as_str().unwrap_or("")));
            }
            _ => {}
        }
    }
}

/// What both the gateway and the Ollama port offer.
pub(crate) fn text_routes() -> Router<Arc<Core>> {
    Router::new()
        .route("/v1/models", get(models))
        .route("/v1/messages", post(messages))
        .route("/v1/messages/count_tokens", post(count))
        .route("/v1/chat/completions", post(completions))
        .route("/v1/completions", post(plain))
        .route("/v1/responses", post(responses))
        .route("/v1/embeddings", post(embeddings))
}

pub fn router(core: Arc<Core>) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .merge(text_routes())
        .route("/v1/audio/speech", post(speech))
        .route("/v1/audio/transcriptions", post(transcribe))
        .route("/v1/images/generations", post(pictures))
        .route(
            "/mcp",
            post(mcp)
                .get(|| async { StatusCode::METHOD_NOT_ALLOWED })
                .delete(|| async { StatusCode::OK }),
        )
        .layer(axum::middleware::from_fn_with_state(core.clone(), guard))
        .layer(DefaultBodyLimit::max(64 << 20))
        .with_state(core)
}

/// The wanted port, or one of the next when another program has taken it.
async fn bind(ip: Ipv4Addr, want: u16) -> std::io::Result<tokio::net::TcpListener> {
    let mut last = None;
    for n in 0..4 {
        match tokio::net::TcpListener::bind((ip, want)).await {
            Ok(l) => return Ok(l),
            Err(e) => last = Some(e),
        }
        // Right after a restart, the old copy of the app may still be closing.
        if n < 3 {
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }
    for port in (1..=20).filter_map(|n| want.checked_add(n)) {
        if let Ok(l) = tokio::net::TcpListener::bind((ip, port)).await {
            return Ok(l);
        }
    }
    Err(last.expect("tried at least once"))
}

/// Listens until something goes wrong, which then shows in the app.
pub async fn run(core: Arc<Core>) {
    if let Err(e) = serve(core.clone()).await {
        tracing::error!("gateway: {e:#}");
        let port = core.settings().gateway_port;
        *core.gateway_error.lock() = Some(format!("Lumus could not open port {port} on this PC, so Claude Code and other programs cannot connect. Pick another port in Settings."));
        core.emit(crate::Event::Changed);
    }
}

async fn serve(core: Arc<Core>) -> anyhow::Result<()> {
    let want = core.settings().gateway_port;
    let ip = if core.settings().network {
        Ipv4Addr::UNSPECIFIED
    } else {
        Ipv4Addr::LOCALHOST
    };
    let l = bind(ip, want).await?;
    let port = l.local_addr()?.port();
    if port != want {
        tracing::warn!("port {want} is taken, using {port}");
        core.moved_to_port(port);
    }
    tracing::info!("gateway on port {port}");
    *core.gateway_error.lock() = None;
    core.emit(crate::Event::Changed);
    tokio::task::spawn_blocking(crate::claude::repair);
    let app = router(core).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(l, app).await?;
    Ok(())
}

/// The address of this PC in its network. Nothing is sent to find out.
pub fn address() -> Option<String> {
    let s = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    s.connect(("192.0.2.1", 9)).ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(a) if !a.is_loopback() && !a.is_unspecified() => Some(a.to_string()),
        _ => None,
    }
}

async fn models(State(core): State<Arc<Core>>) -> Json<Value> {
    let s = core.settings();
    let mut data = vec![
        json!({"id":"lumus-code","object":"model","type":"model","display_name":"Lumus coding model"}),
        json!({"id":"lumus-chat","object":"model","type":"model","display_name":"Lumus chat model"}),
    ];
    data.extend(
        core.models()
            .iter()
            .filter(|m| m.installed(&s.models_dir) && (m.is_text() || m.has(Role::Embed)))
            .map(|m| json!({"id": m.id, "object":"model","type":"model","display_name": m.name})),
    );
    data.extend(
        s.own_models
            .iter()
            .map(|m| json!({"id": m.id, "object":"model","type":"model","display_name": m.name})),
    );
    Json(json!({"object":"list","data": data}))
}

async fn messages(State(core): State<Arc<Core>>, body: Bytes) -> Response {
    forward(core, "/v1/messages", body).await
}
async fn count(State(core): State<Arc<Core>>, body: Bytes) -> Response {
    forward(core, "/v1/messages/count_tokens", body).await
}
async fn completions(State(core): State<Arc<Core>>, body: Bytes) -> Response {
    forward(core, "/v1/chat/completions", body).await
}
/// The same for a phone, which has its own way in.
pub(crate) async fn complete(core: Arc<Core>, body: Value) -> Response {
    forward(core, "/v1/chat/completions", Bytes::from(body.to_string())).await
}
async fn plain(State(core): State<Arc<Core>>, body: Bytes) -> Response {
    forward(core, "/v1/completions", body).await
}
async fn responses(State(core): State<Arc<Core>>, body: Bytes) -> Response {
    forward(core, "/v1/responses", body).await
}

fn failed(e: anyhow::Error) -> Response {
    let s = StatusCode::SERVICE_UNAVAILABLE;
    error(s, "api_error", &format!("{e:#}"))
}

async fn embeddings(State(core): State<Arc<Core>>, Json(q): Json<Value>) -> Response {
    match core.embed(q).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => failed(e),
    }
}

/// Reads a text aloud. Always as WAV, whichever format was asked for.
async fn speech(State(core): State<Arc<Core>>, Json(q): Json<Value>) -> Response {
    let r = crate::speech::SpeechRequest {
        text: q["input"].as_str().unwrap_or("").into(),
        voice: q["voice"].as_str().unwrap_or("").into(),
    };
    let stop = CancellationToken::new();
    let _hang_up = stop.clone().drop_guard();
    let made = match core.speak(r, None, &stop).await {
        Ok(i) => i,
        Err(e) => return failed(e),
    };
    match tokio::fs::read(&made.path).await {
        Ok(b) => ([(header::CONTENT_TYPE, "audio/wav")], b).into_response(),
        Err(e) => failed(e.into()),
    }
}

/// Writes down what is said in a WAV recording.
async fn transcribe(State(core): State<Arc<Core>>, mut form: Multipart) -> Response {
    let (mut sound, mut plain) = (None, false);
    while let Ok(Some(f)) = form.next_field().await {
        match f.name() {
            Some("file") => sound = f.bytes().await.ok(),
            Some("response_format") => plain = f.text().await.is_ok_and(|t| t == "text"),
            _ => {}
        }
    }
    let Some(sound) = sound else {
        let s = StatusCode::BAD_REQUEST;
        return error(s, "invalid_request_error", "The file is missing.");
    };
    let stop = CancellationToken::new();
    let _hang_up = stop.clone().drop_guard();
    match core.hear(&sound, &stop).await {
        Ok(t) if plain => t.into_response(),
        Ok(t) => Json(json!({"text": t})).into_response(),
        Err(e) => failed(e),
    }
}

/// Draws pictures. They also show up in the Library.
async fn pictures(State(core): State<Arc<Core>>, Json(q): Json<Value>) -> Response {
    use base64::Engine as _;
    let (width, height) = q["size"]
        .as_str()
        .and_then(|s| s.split_once('x'))
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .unwrap_or((0, 0));
    let stop = CancellationToken::new();
    let _hang_up = stop.clone().drop_guard();
    let mut data = vec![];
    for _ in 0..q["n"].as_u64().unwrap_or(1).clamp(1, 4) {
        let r = crate::images::ImageRequest {
            prompt: q["prompt"].as_str().unwrap_or("").into(),
            width,
            height,
            ..Default::default()
        };
        let made = match core.clone().draw(r, None, &stop).await {
            Ok(i) => i,
            Err(e) => return failed(e),
        };
        match tokio::fs::read(&made.path).await {
            Ok(b) => {
                data.push(json!({"b64_json": base64::engine::general_purpose::STANDARD.encode(b)}))
            }
            Err(e) => return failed(e.into()),
        }
    }
    Json(json!({"created": crate::store::now() / 1000, "data": data})).into_response()
}

/// Claude Code adds system notes in the middle of a conversation. The chat templates of most local
/// models only accept one at the very start, so later ones become part of the user's turn.
fn settle_system(v: &mut Value) {
    let own = !v["system"].is_null();
    let Some(list) = v["messages"].as_array_mut() else {
        return;
    };
    let mut out: Vec<Value> = Vec::with_capacity(list.len());
    for mut m in std::mem::take(list) {
        let system = matches!(m["role"].as_str(), Some("system" | "developer"));
        if !system || (out.is_empty() && !own) {
            out.push(m);
            continue;
        }
        let mut note = blocks(m["content"].take());
        for b in &mut note {
            if let Some(t) = b["text"].as_str() {
                b["text"] = json!(format!("<system-reminder>\n{t}\n</system-reminder>"));
            }
        }
        match out.last_mut() {
            Some(last) if last["role"] == "user" => {
                let mut c = blocks(last["content"].take());
                c.append(&mut note);
                last["content"] = json!(c);
            }
            _ => out.push(json!({"role": "user", "content": note})),
        }
    }
    *list = out;
}

fn blocks(content: Value) -> Vec<Value> {
    match content {
        Value::Array(a) => a,
        Value::String(s) => vec![json!({"type": "text", "text": s})],
        _ => vec![],
    }
}

type Trouble = (StatusCode, &'static str, String);

struct Answer {
    status: StatusCode,
    kind: String,
    from: reqwest::Response,
    /// Held until the whole answer is passed on, so the model cannot be swapped out before.
    lease: crate::stage::Lease,
}

/// Longest silence before a waiting program is told that the answer is still coming.
const QUIET: Duration = Duration::from_secs(5);

async fn forward(core: Arc<Core>, path: &'static str, body: Bytes) -> Response {
    let Ok(v) = serde_json::from_slice::<Value>(&body) else {
        return error(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "The request is not valid JSON.",
        );
    };
    let patient = path == "/v1/messages" && v["stream"] == true;
    let mut work = Box::pin(ask(core, path, v));
    let r = if patient {
        match tokio::time::timeout(QUIET, &mut work).await {
            Ok(r) => r,
            Err(_) => return with_pings(work),
        }
    } else {
        work.await
    };
    let a = match r {
        Ok(a) => a,
        Err((status, kind, msg)) => return error(status, kind, &msg),
    };
    let (status, kind) = (a.status, a.kind.clone());
    let out = async_stream::stream! {
        let Answer { from, lease, .. } = a;
        let mut s = from.bytes_stream();
        while let Some(c) = s.next().await {
            yield c.map_err(std::io::Error::other);
        }
        drop(lease);
    };
    respond(status, &kind, Body::from_stream(out))
}

fn respond(status: StatusCode, kind: &str, body: Body) -> Response {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, kind)
        .header(header::CACHE_CONTROL, "no-cache")
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Loading a model and reading a long prompt can take minutes. Claude Code gives up on a
/// connection that stays silent, so it gets the pings its own service would send.
fn with_pings(
    mut work: std::pin::Pin<Box<impl Future<Output = Result<Answer, Trouble>> + Send + 'static>>,
) -> Response {
    let event = |name: &str, v: Value| Bytes::from(format!("event: {name}\ndata: {v}\n\n"));
    let failed = move |kind: &str, msg: &str| {
        let e = json!({"type": "error", "error": {"type": kind, "message": msg}});
        event("error", e)
    };
    let out = async_stream::stream! {
        let r = loop {
            yield Ok(event("ping", json!({"type": "ping"})));
            if let Ok(r) = tokio::time::timeout(QUIET, &mut work).await {
                break r;
            }
        };
        match r {
            Ok(Answer { status, from, lease, .. }) if status.is_success() => {
                let mut s = from.bytes_stream();
                while let Some(c) = s.next().await {
                    yield c.map_err(std::io::Error::other);
                }
                drop(lease);
            }
            Ok(a) => {
                let t = a.from.text().await.unwrap_or_default();
                let v: Value = serde_json::from_str(&t).unwrap_or_default();
                let msg = v["error"]["message"].as_str().unwrap_or(&t);
                let kind = v["error"]["type"].as_str().unwrap_or("api_error");
                yield Ok(failed(kind, msg));
            }
            Err((_, kind, msg)) => yield Ok(failed(kind, &msg)),
        }
    };
    respond(StatusCode::OK, "text/event-stream", Body::from_stream(out))
}

/// Loads the model that was asked for and passes the request on to it.
async fn ask(core: Arc<Core>, path: &'static str, mut v: Value) -> Result<Answer, Trouble> {
    let asked = resolve(&core, v["model"].as_str().unwrap_or(""));
    if asked.only_searches(&core) {
        let why = "This model only makes embeddings. Pick a chat or coding model.";
        return Err((StatusCode::BAD_REQUEST, "invalid_request_error", why.into()));
    }
    let ctx = core.settings().claude_context;
    let lease = core
        .load_with(asked.role, asked.id.as_deref(), None, ctx)
        .await
        .map_err(|e| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "api_error",
                format!("{e:#}"),
            )
        })?;
    v["model"] = json!(lease.model);
    if lease.lanes > 1 && v.get("id_slot").is_none() {
        // Not in the place of the chat, which would have to be read again.
        v["id_slot"] = json!(crate::speed::Lane::Work as u32);
    }
    asked.dress(path, &mut v);
    settle_system(&mut v);
    let from = core
        .local
        .post(format!("{}{path}", lease.url))
        .bearer_auth(&lease.key)
        .json(&v)
        .send()
        .await
        .map_err(|e| {
            let why = lease.crash_reason().unwrap_or_else(|| e.to_string());
            (StatusCode::BAD_GATEWAY, "api_error", why)
        })?;
    let kind = from
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_string();
    Ok(Answer {
        status: StatusCode::from_u16(from.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
        kind,
        from,
        lease,
    })
}

async fn mcp(State(core): State<Arc<Core>>, Json(q): Json<Value>) -> Response {
    match crate::mcp::handle(&core, &q).await {
        Some(r) => Json(r).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// Shows the open project in the preview pane. Separate port, no key and no access
/// to anything but that folder, because it runs code a model wrote.
pub struct Preview {
    pub port: u16,
    root: Arc<parking_lot::Mutex<Option<PathBuf>>>,
}

const CATCH: &str = "<script>(function(){function s(m){parent.postMessage({lumus:'error',text:String(m).slice(0,600)},'*')}addEventListener('error',function(e){s(e.message?e.message+(e.filename?' ('+e.filename.split('/').pop()+':'+e.lineno+')':''):'Could not load '+(e.target&&(e.target.src||e.target.href)||'a file'))},true);addEventListener('unhandledrejection',function(e){s(e.reason&&e.reason.message||e.reason)})})()</script>";

impl Preview {
    pub async fn start() -> anyhow::Result<Self> {
        let l = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = l.local_addr()?.port();
        let root: Arc<parking_lot::Mutex<Option<PathBuf>>> = Default::default();
        let app = Router::new().fallback(file).with_state(root.clone());
        tokio::spawn(async move {
            let _ = axum::serve(l, app).await;
        });
        Ok(Self { port, root })
    }

    pub fn show(&self, p: PathBuf) {
        *self.root.lock() = Some(p);
    }
}

async fn file(
    State(root): State<Arc<parking_lot::Mutex<Option<PathBuf>>>>,
    req: Request,
) -> Response {
    if !is_local_host(req.headers()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(root) = root.lock().clone() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut p = decode(req.uri().path().trim_start_matches('/'));
    if p.is_empty() || p.ends_with('/') {
        p.push_str("index.html");
    }
    if p.split('/').any(|s| s.starts_with('.')) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(root) = crate::tools::root(&root) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(f) = crate::tools::resolve(&root, &p) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(mut b) = tokio::fs::read(&f).await else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    let ext = f
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if ext == "html" || ext == "htm" {
        let t = String::from_utf8_lossy(&b).into_owned();
        let at = t
            .to_lowercase()
            .find("<head>")
            .map(|i| i + 6)
            .filter(|i| t.is_char_boundary(*i));
        b = match at {
            Some(i) => format!("{}{CATCH}{}", &t[..i], &t[i..]).into_bytes(),
            // Goes after a doctype, or the page would switch to old layout rules.
            None => match t
                .trim_start()
                .to_lowercase()
                .starts_with("<!doctype")
                .then(|| t.find('>'))
                .flatten()
            {
                Some(i) => format!("{}{CATCH}{}", &t[..=i], &t[i + 1..]).into_bytes(),
                None => format!("{CATCH}{t}").into_bytes(),
            },
        };
    }
    (
        [
            (header::CONTENT_TYPE, mime(&ext)),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        b,
    )
        .into_response()
}

fn mime(ext: &str) -> &'static str {
    match ext {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "mp4" => "video/mp4",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "txt" | "md" | "csv" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_system_notes_join_the_user_turn() {
        let mut v = json!({"system": "Be brief.", "messages": [
            {"role": "user", "content": "hi"},
            {"role": "system", "content": "note one"},
            {"role": "assistant", "content": "hello"},
            {"role": "system", "content": [{"type": "text", "text": "note two"}]},
        ]});
        settle_system(&mut v);
        let m = v["messages"].as_array().unwrap();
        let roles: Vec<_> = m.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["user", "assistant", "user"]);
        assert_eq!(m[0]["content"][0]["text"], "hi");
        assert!(m[0]["content"][1]["text"]
            .as_str()
            .unwrap()
            .contains("note one"));
        assert!(m[2]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("note two"));

        // OpenAI style: the first message is the system prompt and stays as it is.
        let first = json!({"messages": [{"role": "system", "content": "x"}, {"role": "user", "content": "y"}]});
        let mut v = first.clone();
        settle_system(&mut v);
        assert_eq!(v, first);
    }
}
