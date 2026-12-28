//! Speaks the language of Ollama on its usual port, for the many programs that know nothing
//! else. Ollama has no key, so this listens on this PC only and turns web pages away.

use crate::catalog::{FileKind, Role};
use crate::gateway;
use crate::llm::{self, Delta};
use crate::Core;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

pub const PORT: u16 = 11434;
/// Programs ask for this to know which requests they can make.
const VERSION: &str = "0.12.6";

/// Pages of a website carry its address. Programs built from web technology have one of their own.
fn welcome(origin: &str) -> bool {
    let Some((kind, rest)) = origin.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', ':']).next().unwrap_or("");
    match kind {
        "http" | "https" => matches!(host, "localhost" | "127.0.0.1" | "tauri.localhost"),
        "app" | "file" | "tauri" | "vscode-webview" | "vscode-file" => true,
        _ => false,
    }
}

async fn guard(req: Request, next: Next) -> Response {
    if !gateway::is_local_host(req.headers()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let origin = req.headers().get(header::ORIGIN).cloned();
    let known = origin
        .as_ref()
        .is_none_or(|o| o.to_str().is_ok_and(welcome));
    if !known {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut r = if req.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(req).await
    };
    if let Some(o) = origin {
        let h = r.headers_mut();
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o);
        h.insert(header::VARY, HeaderValue::from_static("Origin"));
        h.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("authorization, content-type, user-agent, accept"),
        );
        h.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, HEAD, OPTIONS"),
        );
    }
    r
}

pub fn router(core: Arc<Core>) -> Router {
    Router::new()
        // Word for word: programs look for this sentence to see whether it runs.
        .route("/", get(|| async { "Ollama is running" }))
        .route(
            "/api/version",
            get(|| async { Json(json!({"version": VERSION})) }),
        )
        .route("/api/tags", get(tags))
        .route("/api/ps", get(loaded))
        .route("/api/show", post(show))
        .route("/api/chat", post(chat))
        .route("/api/generate", post(generate))
        .route("/api/embed", post(embed))
        .route("/api/embeddings", post(embeddings))
        .route("/api/{*rest}", any(elsewhere))
        .merge(gateway::text_routes())
        .layer(axum::middleware::from_fn(guard))
        .layer(DefaultBodyLimit::max(64 << 20))
        .with_state(core)
}

/// Listens while the setting is on. Ends when it is off or the port is taken.
pub async fn run(core: Arc<Core>) {
    *core.ollama_error.lock() = None;
    if !core.settings().ollama {
        return;
    }
    let r = async {
        let l = tokio::net::TcpListener::bind(("127.0.0.1", PORT)).await?;
        core.emit(crate::Event::Changed);
        axum::serve(l, router(core.clone())).await
    };
    if let Err(e) = r.await {
        tracing::warn!("ollama port: {e}");
        *core.ollama_error.lock() = Some(format!("Port {PORT} is taken, most likely by Ollama itself. Close Ollama, then switch this off and on again."));
        core.emit(crate::Event::Changed);
    }
}

fn error(s: StatusCode, msg: &str) -> Response {
    (s, Json(json!({"error": msg}))).into_response()
}

fn read(b: &Bytes) -> Result<Value, Box<Response>> {
    serde_json::from_slice(b).map_err(|e| {
        Box::new(error(
            StatusCode::BAD_REQUEST,
            &format!("not valid JSON: {e}"),
        ))
    })
}

async fn elsewhere() -> Response {
    error(
        StatusCode::NOT_IMPLEMENTED,
        "Lumus looks after its models itself. Get, delete or change them in Lumus.",
    )
}

fn time_of(t: std::time::SystemTime) -> String {
    time::OffsetDateTime::from(t)
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

fn details(m: &crate::catalog::Model) -> Value {
    let file = m.files.iter().find(|f| f.kind == FileKind::Model);
    let name = file.map(|f| f.path.to_uppercase()).unwrap_or_default();
    let quant = name
        .trim_end_matches(".GGUF")
        .rsplit(['-', '.', '/'])
        .find(|p| p.starts_with(['Q', 'F', 'I']) && p.contains(|c: char| c.is_ascii_digit()))
        .unwrap_or("unknown")
        .to_string();
    let family = m.id.split(['-', '.']).next().unwrap_or("").to_string();
    json!({"parent_model": "", "format": "gguf", "family": family, "families": [family], "parameter_size": m.params, "quantization_level": quant})
}

/// Every name a program can ask for, with the model behind it.
fn names(core: &Arc<Core>) -> Vec<(String, crate::catalog::Model)> {
    let mut all: Vec<_> = core
        .ready_models()
        .into_iter()
        .filter(|m| m.is_text() || m.has(Role::Embed))
        .map(|m| (m.id.clone(), m))
        .collect();
    for (id, role) in [("lumus-chat", Role::Chat), ("lumus-code", Role::Code)] {
        if let Ok(m) = core.pick(role) {
            all.push((id.into(), m));
        }
    }
    for own in core.settings().own_models {
        if let Ok(m) = gateway::resolve(core, &own.id).model(core) {
            all.push((own.id, m));
        }
    }
    all
}

fn entry(core: &Arc<Core>, name: &str, m: &crate::catalog::Model) -> Value {
    use sha2::Digest;
    let dir = core.settings().models_dir;
    let when = m
        .path_of(FileKind::Model, &dir)
        .and_then(|p| std::fs::metadata(p).ok()?.modified().ok())
        .unwrap_or(std::time::UNIX_EPOCH);
    let digest = hex::encode(sha2::Sha256::digest(format!("{name}/{}", m.size())));
    json!({"name": format!("{name}:latest"), "model": format!("{name}:latest"), "modified_at": time_of(when), "size": m.size(), "digest": digest, "details": details(m)})
}

async fn tags(State(core): State<Arc<Core>>) -> Json<Value> {
    let all: Vec<Value> = names(&core)
        .iter()
        .map(|(n, m)| entry(&core, n, m))
        .collect();
    Json(json!({"models": all}))
}

async fn loaded(State(core): State<Arc<Core>>) -> Json<Value> {
    let later = std::time::SystemTime::now()
        + std::time::Duration::from_secs(core.settings().idle_minutes.max(1) as u64 * 60);
    let all: Vec<Value> = core
        .stage
        .current()
        .iter()
        .filter_map(|(id, _)| {
            let m = core.installed_model(id).ok()?;
            let mut e = entry(&core, id, &m);
            e["expires_at"] = json!(time_of(later));
            e["size_vram"] = json!(m.size());
            e["context_length"] = json!(core.settings().context);
            Some(e)
        })
        .collect();
    Json(json!({"models": all}))
}

fn asked(v: &Value) -> &str {
    v["model"].as_str().or(v["name"].as_str()).unwrap_or("")
}

async fn show(State(core): State<Arc<Core>>, b: Bytes) -> Response {
    let v = match read(&b) {
        Ok(v) => v,
        Err(e) => return *e,
    };
    let a = gateway::resolve(&core, asked(&v));
    if !a.known {
        return missing(asked(&v));
    }
    let Ok(m) = a.model(&core) else {
        return missing(asked(&v));
    };
    let mut can = vec![];
    if m.has(Role::Embed) {
        can.push("embedding");
    } else {
        can.extend(["completion", "tools", "thinking"]);
        if m.files.iter().any(|f| f.kind == FileKind::Vision) {
            can.push("vision");
        }
    }
    let d = details(&m);
    let family = d["family"].as_str().unwrap_or("llama").to_string();
    let context = match m.max_context {
        0 => core.settings().context,
        n => n,
    };
    let system = a.own.map(|o| o.prompt).unwrap_or_default();
    Json(json!({
        "modelfile": format!("FROM {}\n", m.id),
        "parameters": "",
        "template": "{{ .Prompt }}",
        "system": system,
        "license": m.license,
        "details": d,
        "model_info": {"general.architecture": family, format!("{family}.context_length"): context},
        "capabilities": can,
    }))
    .into_response()
}

fn missing(name: &str) -> Response {
    error(
        StatusCode::NOT_FOUND,
        &format!("model '{name}' not found. Get it on the Models page of Lumus."),
    )
}

/// Ollama sends pictures as bare base64.
fn picture(b64: &str) -> Value {
    let kind = match b64.as_bytes().first() {
        Some(b'/') => "jpeg",
        Some(b'R') => "gif",
        Some(b'U') => "webp",
        _ => "png",
    };
    let url = if b64.starts_with("data:") {
        b64.to_string()
    } else {
        format!("data:image/{kind};base64,{b64}")
    };
    json!({"type": "image_url", "image_url": {"url": url}})
}

/// Turns messages in the form of Ollama into the form of OpenAI.
fn messages(list: &[Value]) -> Vec<Value> {
    // Ollama does not number tool calls, so answers belong to the calls in their order.
    let mut n = 0;
    let mut open = std::collections::VecDeque::new();
    list.iter()
        .map(|m| {
            let text = m["content"].as_str().unwrap_or("");
            let mut o = json!({"role": m["role"], "content": text});
            if let Some(i) = m["images"].as_array().filter(|i| !i.is_empty()) {
                let mut parts = vec![json!({"type": "text", "text": text})];
                parts.extend(i.iter().filter_map(Value::as_str).map(picture));
                o["content"] = json!(parts);
            }
            if let Some(t) = m["thinking"].as_str().filter(|t| !t.is_empty()) {
                o["reasoning_content"] = json!(t);
            }
            if let Some(calls) = m["tool_calls"].as_array().filter(|c| !c.is_empty()) {
                let calls: Vec<Value> = calls
                    .iter()
                    .map(|c| {
                        let f = &c["function"];
                        let id = c["id"].as_str().map(String::from).unwrap_or_else(|| {
                            n += 1;
                            format!("call_{n}")
                        });
                        open.push_back(id.clone());
                        let args = match &f["arguments"] {
                            Value::String(s) => s.clone(),
                            Value::Null => "{}".into(),
                            a => a.to_string(),
                        };
                        json!({"id": id, "type": "function", "function": {"name": f["name"], "arguments": args}})
                    })
                    .collect();
                o["tool_calls"] = json!(calls);
            }
            if m["role"] == "tool" {
                let next = open.pop_front();
                let id = m["tool_call_id"].as_str().map(String::from).or(next);
                o["tool_call_id"] = json!(id.unwrap_or_else(|| "call_0".into()));
            }
            o
        })
        .collect()
}

/// The request to the engine that says the same as one to Ollama.
fn translate(q: &Value, list: Vec<Value>) -> Value {
    let mut b = json!({"messages": list});
    let o = &q["options"];
    for (from, to) in [
        ("temperature", "temperature"),
        ("top_p", "top_p"),
        ("top_k", "top_k"),
        ("min_p", "min_p"),
        ("seed", "seed"),
        ("stop", "stop"),
        ("repeat_penalty", "repeat_penalty"),
        ("presence_penalty", "presence_penalty"),
        ("frequency_penalty", "frequency_penalty"),
    ] {
        if !o[from].is_null() {
            b[to] = o[from].clone();
        }
    }
    // Zero and below stand for "until it is done" there.
    if let Some(n) = o["num_predict"].as_i64().filter(|n| *n > 0) {
        b["max_tokens"] = json!(n);
    }
    match &q["format"] {
        Value::String(s) if s == "json" => b["response_format"] = json!({"type": "json_object"}),
        f @ Value::Object(_) => {
            b["response_format"] =
                json!({"type": "json_schema", "json_schema": {"name": "answer", "schema": f}});
        }
        _ => {}
    }
    match &q["think"] {
        Value::Bool(t) => b["chat_template_kwargs"] = json!({"enable_thinking": t}),
        Value::String(s) => {
            b["chat_template_kwargs"] = json!({"enable_thinking": true, "reasoning_effort": s});
        }
        _ => {}
    }
    if q["tools"].as_array().is_some_and(|t| !t.is_empty()) {
        b["tools"] = q["tools"].clone();
    }
    b
}

async fn chat(State(core): State<Arc<Core>>, b: Bytes) -> Response {
    let q = match read(&b) {
        Ok(v) => v,
        Err(e) => return *e,
    };
    let list = messages(q["messages"].as_array().map_or(&[][..], |a| a));
    reply(core, q, list, true).await
}

async fn generate(State(core): State<Arc<Core>>, b: Bytes) -> Response {
    let q = match read(&b) {
        Ok(v) => v,
        Err(e) => return *e,
    };
    if q["suffix"].as_str().is_some_and(|s| !s.is_empty()) {
        return error(
            StatusCode::BAD_REQUEST,
            "Lumus cannot fill in the middle of a text yet.",
        );
    }
    let mut list = vec![];
    if let Some(s) = q["system"].as_str().filter(|s| !s.is_empty()) {
        list.push(json!({"role": "system", "content": s}));
    }
    let prompt = q["prompt"].as_str().unwrap_or("");
    let pictures = q["images"].as_array().is_some_and(|i| !i.is_empty());
    if !prompt.is_empty() || pictures {
        list.push(json!({"role": "user", "content": prompt, "images": q["images"]}));
    }
    let list = if prompt.is_empty() && !pictures {
        vec![]
    } else {
        messages(&list)
    };
    reply(core, q, list, false).await
}

/// One line of an answer.
struct Lines {
    model: String,
    chat: bool,
}

impl Lines {
    fn line(&self, text: &str, thinking: &str, calls: Option<Value>, done: bool) -> Value {
        let mut v = json!({"model": self.model, "created_at": time_of(std::time::SystemTime::now()), "done": done});
        if self.chat {
            let mut m = json!({"role": "assistant", "content": text});
            if !thinking.is_empty() {
                m["thinking"] = json!(thinking);
            }
            if let Some(c) = calls {
                m["tool_calls"] = c;
            }
            v["message"] = m;
        } else {
            v["response"] = json!(text);
            if !thinking.is_empty() {
                v["thinking"] = json!(thinking);
            }
        }
        v
    }
}

fn measured(v: &mut Value, r: &llm::Reply, began: Instant, ready: Instant) {
    let t = &r.timings;
    let ns = |k: &str| (t[k].as_f64().unwrap_or(0.0) * 1e6) as u64;
    v["done_reason"] = json!(if r.cut_off { "length" } else { "stop" });
    v["total_duration"] = json!(began.elapsed().as_nanos() as u64);
    v["load_duration"] = json!((ready - began).as_nanos() as u64);
    v["prompt_eval_count"] = json!(t["prompt_n"].as_u64().unwrap_or(0));
    v["prompt_eval_duration"] = json!(ns("prompt_ms"));
    v["eval_count"] = json!(t["predicted_n"].as_u64().unwrap_or(0));
    v["eval_duration"] = json!(ns("predicted_ms"));
}

fn calls(r: &llm::Reply) -> Option<Value> {
    let all: Vec<Value> = r
        .calls
        .iter()
        .filter(|c| !c.name.is_empty())
        .map(|c| {
            let args: Value = serde_json::from_str(&c.arguments).unwrap_or_else(|_| json!({}));
            json!({"id": c.id, "function": {"name": c.name, "arguments": args}})
        })
        .collect();
    (!all.is_empty()).then(|| json!(all))
}

async fn reply(core: Arc<Core>, q: Value, list: Vec<Value>, is_chat: bool) -> Response {
    let began = Instant::now();
    let name = asked(&q).to_string();
    let a = gateway::resolve(&core, &name);
    if !a.known {
        return missing(&name);
    }
    if a.only_searches(&core) {
        let why = format!("\"{name}\" does not support chat. It only makes embeddings.");
        return error(StatusCode::BAD_REQUEST, &why);
    }
    let lines = Lines {
        model: name.clone(),
        chat: is_chat,
    };
    let want = q["options"]["num_ctx"].as_u64().unwrap_or(0) as u32;
    let context = core.settings().context.max(want.min(262_144));
    let lease = match core.load_with(a.role, a.id.as_deref(), None, context).await {
        Ok(l) => l,
        Err(e) => return error(StatusCode::INTERNAL_SERVER_ERROR, &format!("{e:#}")),
    };
    let ready = Instant::now();
    // Asking for nothing is how programs load a model ahead of time.
    if list.is_empty() {
        let mut v = lines.line("", "", None, true);
        v["done_reason"] = json!("load");
        return Json(v).into_response();
    }
    let mut body = translate(&q, list);
    a.dress("/v1/chat/completions", &mut body);
    let cancel = CancellationToken::new();
    // Stops the model when the other program hangs up.
    let hang_up = cancel.clone().drop_guard();
    if q["stream"] == false {
        let r = llm::chat(&core.local, &lease, body, &cancel, |_| {}).await;
        drop(hang_up);
        return match r {
            Ok(r) => {
                let mut v = lines.line(&r.text, &r.thinking, calls(&r), true);
                measured(&mut v, &r, began, ready);
                Json(v).into_response()
            }
            Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &format!("{e:#}")),
        };
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        let r = llm::chat(&core.local, &lease, body, &cancel, |d| {
            let v = match d {
                Delta::Text(t) => lines.line(t, "", None, false),
                Delta::Thinking(t) => lines.line("", t, None, false),
                Delta::Tool(..) | Delta::Reading(_) => return,
            };
            let _ = tx.send(v);
        })
        .await;
        match r {
            Ok(r) => {
                if let Some(c) = calls(&r) {
                    let _ = tx.send(lines.line("", "", Some(c), false));
                }
                let mut v = lines.line("", "", None, true);
                measured(&mut v, &r, began, ready);
                let _ = tx.send(v);
            }
            Err(e) => {
                let _ = tx.send(json!({"error": format!("{e:#}")}));
            }
        }
    });
    let out = async_stream::stream! {
        let _hang_up = hang_up;
        while let Some(v) = rx.recv().await {
            yield Ok::<_, std::io::Error>(Bytes::from(format!("{v}\n")));
        }
    };
    (
        [(header::CONTENT_TYPE, "application/x-ndjson")],
        Body::from_stream(out),
    )
        .into_response()
}

async fn numbers(core: &Arc<Core>, q: &Value, input: &Value) -> anyhow::Result<(Vec<Value>, u64)> {
    let mut body = json!({"input": input});
    if !q["dimensions"].is_null() {
        body["dimensions"] = q["dimensions"].clone();
    }
    let v = core.embed(body).await?;
    let all = v["data"].as_array().cloned().unwrap_or_default();
    let used = v["usage"]["prompt_tokens"].as_u64().unwrap_or(0);
    let all = all.into_iter().map(|mut d| d["embedding"].take()).collect();
    Ok((all, used))
}

async fn embed(State(core): State<Arc<Core>>, b: Bytes) -> Response {
    let q = match read(&b) {
        Ok(v) => v,
        Err(e) => return *e,
    };
    let began = Instant::now();
    match numbers(&core, &q, &q["input"]).await {
        Ok((all, used)) => Json(json!({"model": asked(&q), "embeddings": all, "total_duration": began.elapsed().as_nanos() as u64, "load_duration": 0, "prompt_eval_count": used})).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &format!("{e:#}")),
    }
}

/// The older form, for one text at a time.
async fn embeddings(State(core): State<Arc<Core>>, b: Bytes) -> Response {
    let q = match read(&b) {
        Ok(v) => v,
        Err(e) => return *e,
    };
    match numbers(&core, &q, &q["prompt"]).await {
        Ok((mut all, _)) if !all.is_empty() => {
            Json(json!({"embedding": all.remove(0)})).into_response()
        }
        Ok(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "no answer"),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &format!("{e:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_pages_stay_out() {
        for good in [
            "http://localhost:3000",
            "http://127.0.0.1",
            "app://obsidian.md",
            "vscode-webview://abc",
        ] {
            assert!(welcome(good), "{good}");
        }
        for bad in [
            "https://evil.test",
            "http://localhost.evil.test",
            "null",
            "",
            "chrome-extension://x",
        ] {
            assert!(!welcome(bad), "{bad}");
        }
    }

    #[test]
    fn tool_answers_find_their_calls() {
        let m = messages(&[
            json!({"role": "user", "content": "x", "images": ["/9j/4A"]}),
            json!({"role": "assistant", "content": "", "tool_calls": [{"function": {"name": "a", "arguments": {"n": 1}}}, {"function": {"name": "b"}}]}),
            json!({"role": "tool", "tool_name": "a", "content": "1"}),
            json!({"role": "tool", "tool_name": "b", "content": "2"}),
        ]);
        assert_eq!(
            m[0]["content"][1]["image_url"]["url"],
            "data:image/jpeg;base64,/9j/4A"
        );
        let c = &m[1]["tool_calls"];
        assert_eq!(c[0]["function"]["arguments"], "{\"n\":1}");
        assert_eq!(c[0]["id"], m[2]["tool_call_id"]);
        assert_eq!(c[1]["id"], m[3]["tool_call_id"]);
        assert_ne!(c[0]["id"], c[1]["id"]);
    }

    #[test]
    fn options_and_formats_are_translated() {
        let b = translate(
            &json!({"options": {"temperature": 0.0, "num_predict": 9, "num_gpu": 1}, "format": {"type": "object"}, "think": false}),
            vec![],
        );
        assert_eq!(b["temperature"], 0.0);
        assert_eq!(b["max_tokens"], 9);
        assert_eq!(
            b["response_format"]["json_schema"]["schema"]["type"],
            "object"
        );
        assert_eq!(b["chat_template_kwargs"]["enable_thinking"], false);
        assert!(b["num_gpu"].is_null());
        assert!(
            translate(&json!({"options": {"num_predict": -1}}), vec![])["max_tokens"].is_null()
        );
    }
}
