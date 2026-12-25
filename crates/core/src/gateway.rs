//! Local HTTP server for other programs: the Claude and OpenAI message formats,
//! passed through to the engine, and an MCP endpoint that offers the local
//! models as tools. Listens on this machine only and always needs the key.

use crate::catalog::Role;
use crate::conductor;
use crate::images::ImageRequest;
use crate::Core;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::future::Future;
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

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

async fn guard(State(core): State<Arc<Core>>, req: Request, next: Next) -> Response {
    if !is_local_host(req.headers()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if req.uri().path() != "/health" {
        let h = req.headers();
        let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("");
        let key = get("authorization")
            .strip_prefix("Bearer ")
            .unwrap_or(get("x-api-key"));
        if !same(key, &core.settings().gateway_token) {
            return error(
                StatusCode::UNAUTHORIZED,
                "authentication_error",
                "Wrong key. Press Connect under Claude Code on the Connectors page in Lumus.",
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

pub fn router(core: Arc<Core>) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/v1/models", get(models))
        .route("/v1/messages", post(messages))
        .route("/v1/messages/count_tokens", post(count))
        .route("/v1/chat/completions", post(completions))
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
async fn bind(want: u16) -> std::io::Result<tokio::net::TcpListener> {
    let mut last = None;
    for n in 0..4 {
        match tokio::net::TcpListener::bind(("127.0.0.1", want)).await {
            Ok(l) => return Ok(l),
            Err(e) => last = Some(e),
        }
        // Right after a restart, the old copy of the app may still be closing.
        if n < 3 {
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }
    for port in (1..=20).filter_map(|n| want.checked_add(n)) {
        if let Ok(l) = tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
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
    let l = bind(want).await?;
    let port = l.local_addr()?.port();
    if port != want {
        tracing::warn!("port {want} is taken, using {port}");
        core.moved_to_port(port);
    }
    tracing::info!("gateway on port {port}");
    *core.gateway_error.lock() = None;
    core.emit(crate::Event::Changed);
    let s = core.settings();
    tokio::task::spawn_blocking(move || crate::claude::repair(&s));
    axum::serve(l, router(core)).await?;
    Ok(())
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
            .filter(|m| m.installed(&s.models_dir) && !m.has(Role::Image))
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
    let asked = v["model"].as_str().unwrap_or("").to_string();
    let named = core
        .installed_model(&asked)
        .ok()
        .filter(|m| m.is_text())
        .map(|m| m.id);
    let role = if asked == "lumus-chat" {
        Role::Chat
    } else {
        Role::Code
    };
    let ctx = core.settings().claude_context;
    let lease = core
        .load_with(role, named.as_deref(), None, ctx)
        .await
        .map_err(|e| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "api_error",
                format!("{e:#}"),
            )
        })?;
    v["model"] = json!(lease.model);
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

fn mcp_tools() -> Value {
    json!([
        {"name":"generate_image","description":"Draw a picture with an image model running on the user's own computer. Free, private, takes from a few seconds to a few minutes. Returns the picture and the path of the saved PNG, which you can copy into a project.",
         "inputSchema":{"type":"object","properties":{"prompt":{"type":"string","description":"Detailed description of the picture"},"negative":{"type":"string","description":"What to avoid; not every model uses it"},"width":{"type":"integer"},"height":{"type":"integer"},"seed":{"type":"integer"}},"required":["prompt"]}},
        {"name":"generate_video","description":"Make a silent video of a few seconds with a video model running on the user's own computer. Takes several minutes. Returns the path of the saved WebM file.",
         "inputSchema":{"type":"object","properties":{"prompt":{"type":"string","description":"Detailed description of the scene and what moves"},"seconds":{"type":"integer","description":"1 to 5"},"start":{"type":"string","description":"Path of a picture to start from; not every model uses it"}},"required":["prompt"]}},
        {"name":"speak","description":"Turn English text into speech on the user's own computer. Quick. Returns the path of the saved WAV file.",
         "inputSchema":{"type":"object","properties":{"text":{"type":"string"},"voice":{"type":"string","enum":["female","male"]}},"required":["text"]}},
        {"name":"ask_local_model","description":"Send a self-contained prompt to a language model running on the user's own computer and get its answer. Good for bulk or private work. It cannot see this conversation or any files, so include everything it needs.",
         "inputSchema":{"type":"object","properties":{"prompt":{"type":"string"},"specialist":{"type":"string","enum":["chat","code"]}},"required":["prompt"]}},
        {"name":"list_local_models","description":"List the AI models installed on the user's computer and which one does which job.","inputSchema":{"type":"object","properties":{}}}
    ])
}

async fn mcp(State(core): State<Arc<Core>>, Json(q): Json<Value>) -> Response {
    let Some(id) = q.get("id").filter(|v| !v.is_null()).cloned() else {
        return StatusCode::ACCEPTED.into_response();
    };
    let ok = |r: Value| Json(json!({"jsonrpc":"2.0","id":id,"result":r})).into_response();
    match q["method"].as_str().unwrap_or("") {
        "initialize" => ok(json!({
            "protocolVersion": q["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "lumus", "title": "Lumus", "version": env!("CARGO_PKG_VERSION")}
        })),
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({"tools": mcp_tools()})),
        "tools/call" => {
            let p = &q["params"];
            match call(&core, p["name"].as_str().unwrap_or(""), &p["arguments"]).await {
                Ok(c) => ok(json!({"content": c})),
                Err(e) => ok(json!({"content":[{"type":"text","text": format!("{e:#}")}], "isError": true})),
            }
        }
        m => Json(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":format!("unknown method {m}")}})).into_response(),
    }
}

async fn call(core: &Arc<Core>, name: &str, a: &Value) -> anyhow::Result<Value> {
    // Dropped, and so cancelled, when the caller hangs up.
    let cancel = CancellationToken::new();
    let _stop = cancel.clone().drop_guard();
    match name {
        "generate_image" => {
            let r: ImageRequest = serde_json::from_value(a.clone())?;
            let i = core
                .clone()
                .draw(ImageRequest { model: None, ..r }, None, &cancel)
                .await?;
            let b = tokio::fs::read(&i.path).await?;
            Ok(json!([
                {"type":"image","mimeType":"image/png","data": base64::engine::general_purpose::STANDARD.encode(b)},
                {"type":"text","text": format!("Saved to {} ({}x{}, seed {}, {})", i.path.display(), i.width, i.height, i.seed, i.model)}
            ]))
        }
        "generate_video" => {
            let r: ImageRequest = serde_json::from_value(a.clone())?;
            let i = core
                .clone()
                .draw(
                    ImageRequest {
                        model: None,
                        video: true,
                        ..r
                    },
                    None,
                    &cancel,
                )
                .await?;
            Ok(
                json!([{"type":"text","text": format!("Saved to {} ({}x{}, {:.1} seconds, {})", i.path.display(), i.width, i.height, i.seconds, i.model)}]),
            )
        }
        "speak" => {
            let i = core
                .speak(serde_json::from_value(a.clone())?, None, &cancel)
                .await?;
            Ok(
                json!([{"type":"text","text": format!("Saved to {} ({:.1} seconds)", i.path.display(), i.seconds)}]),
            )
        }
        "ask_local_model" => {
            let role = if a["specialist"] == "code" {
                Role::Code
            } else {
                Role::Chat
            };
            let p = a["prompt"]
                .as_str()
                .filter(|p| !p.trim().is_empty())
                .ok_or_else(|| anyhow::anyhow!("prompt is missing"))?;
            let (t, _) = conductor::ask(core, role, p, &cancel).await?;
            Ok(json!([{"type":"text","text": t}]))
        }
        "list_local_models" => {
            let s = core.settings();
            let job = |r: Role| {
                core.pick(r)
                    .map(|m| m.name)
                    .unwrap_or_else(|_| "none installed".into())
            };
            let jobs: Vec<String> = Role::ALL
                .iter()
                .map(|r| format!("{} = {}", r.word(), job(*r)))
                .collect();
            let mut t = format!("In use: {}\nInstalled:\n", jobs.join(", "));
            for m in core.models().iter().filter(|m| m.installed(&s.models_dir)) {
                t.push_str(&format!("- {} ({:.1} GB)\n", m.name, m.size() as f64 / 1e9));
            }
            Ok(json!([{"type":"text","text": t}]))
        }
        _ => anyhow::bail!("There is no tool called {name}"),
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
