//! What other programs can ask for, through real connections and with a stand-in engine.

use lumus_core::catalog::Role;
use lumus_core::settings::OwnModel;
use lumus_core::{gateway, ollama, Core};
use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

struct World {
    _dir: tempfile::TempDir,
    core: Arc<Core>,
    /// Addresses of the gateway and of the Ollama port.
    main: String,
    other: String,
    http: Client,
}

fn put(core: &Core, id: &str) {
    let dir = core.settings().models_dir;
    let m = core.models().into_iter().find(|m| m.id == id).unwrap();
    for f in &m.files {
        let p = f.local(&dir);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "weights").unwrap();
    }
}

async fn listen(app: axum::Router) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    let app = app.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(l, app).await });
    format!("http://{a}")
}

/// The dictation is looked for beside the voice engine, so both are copies in one folder.
fn engines(to: &Path) {
    let name = format!("stand_in_engine{}", std::env::consts::EXE_SUFFIX);
    let exe = std::env::current_exe().unwrap();
    let from = exe
        .ancestors()
        .map(|d| d.join("examples").join(&name))
        .find(|p| p.is_file())
        .expect("the stand-in engine is built with the tests");
    for n in ["voice", "sherpa-onnx-offline"] {
        let p = to.join(format!("{n}{}", std::env::consts::EXE_SUFFIX));
        std::fs::copy(&from, &p).unwrap();
    }
    std::env::set_var("LUMUS_TEXT_ENGINE", &from);
    std::env::set_var("LUMUS_IMAGE_ENGINE", &from);
    let voice = to.join(format!("voice{}", std::env::consts::EXE_SUFFIX));
    std::env::set_var("LUMUS_SPEECH_ENGINE", voice);
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    static ENGINES: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    ENGINES.get_or_init(|| {
        let d = tempfile::tempdir().unwrap();
        engines(d.path());
        d
    });
    let core = Core::new(dir.path().join("data"), |_| {}).unwrap();
    let mut s = core.settings();
    for (n, r) in [("talker.gguf", Role::Chat), ("maker.gguf", Role::Code)] {
        let p = dir.path().join(n);
        std::fs::write(&p, "weights").unwrap();
        let id = core.add_file(p, r).unwrap();
        match r {
            Role::Chat => s.conductor = Some(id),
            _ => s.coder = Some(id),
        }
    }
    s.own_models = vec![OwnModel {
        name: " Pirate Bob!".into(),
        base: s.conductor.clone(),
        prompt: "Please repeat the request.".into(),
        temperature: Some(0.25),
        ..Default::default()
    }];
    core.set_settings(s).await.unwrap();
    World {
        main: listen(gateway::router(core.clone())).await,
        other: listen(ollama::router(core.clone())).await,
        http: Client::builder().no_proxy().build().unwrap(),
        _dir: dir,
        core,
    }
}

impl World {
    async fn ask(&self, path: &str, body: Value) -> (StatusCode, String) {
        let r = self.http.post(format!("{}{path}", self.other)).json(&body);
        let r = r.send().await.unwrap();
        (r.status(), r.text().await.unwrap())
    }
    async fn json(&self, path: &str, body: Value) -> Value {
        let (s, t) = self.ask(path, body).await;
        assert!(s.is_success(), "{path}: {t}");
        serde_json::from_str(&t).unwrap()
    }
    fn key(&self) -> String {
        self.core.settings().gateway_token
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_like_ollama() {
    let w = world().await;
    let get = async |p: &str| {
        let r = w.http.get(format!("{}{p}", w.other)).send().await.unwrap();
        r.text().await.unwrap()
    };
    assert_eq!(get("/").await, "Ollama is running");
    let tags: Value = serde_json::from_str(&get("/api/tags").await).unwrap();
    let names: Vec<&str> = tags["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"lumus-chat:latest"), "{names:?}");
    assert!(names.contains(&"my-pirate-bob:latest"), "{names:?}");

    let hi = json!([{"role": "user", "content": "How do heat pumps work?"}]);
    let (s, all) = w
        .ask(
            "/api/chat",
            json!({"model": "lumus-chat:latest", "messages": hi}),
        )
        .await;
    assert!(s.is_success());
    let lines: Vec<Value> = all
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines[0]["message"]["thinking"], "They want a short answer.");
    let text: String = lines
        .iter()
        .map(|l| l["message"]["content"].as_str().unwrap())
        .collect();
    assert_eq!(text, "Here is **the answer** é to that.");
    let last = lines.last().unwrap();
    assert_eq!(last["done"], true);
    assert_eq!(last["done_reason"], "stop");
    assert_eq!(last["eval_count"], 7);
    assert_eq!(last["eval_duration"], 350_000_000);
    assert_eq!(lines.iter().filter(|l| l["done"] == true).count(), 1);

    let ps: Value = serde_json::from_str(&get("/api/ps").await).unwrap();
    assert_eq!(ps["models"].as_array().unwrap().len(), 1);

    let v = w
        .json(
            "/api/generate",
            json!({"model": "lumus-chat", "prompt": "Hi", "stream": false, "think": false}),
        )
        .await;
    assert_eq!(v["response"], "Good evening. Dinner is ready.");
    let v = w
        .json("/api/generate", json!({"model": "lumus-chat"}))
        .await;
    assert_eq!(v["done_reason"], "load");

    let tools = json!([{"type": "function", "function": {"name": "write_file", "parameters": {}}}]);
    let v = w.json("/api/chat", json!({"model": "lumus-code", "messages": [{"role": "user", "content": "make a file"}], "tools": tools, "stream": false})).await;
    let call = &v["message"]["tool_calls"][0]["function"];
    assert_eq!(call["name"], "write_file");
    assert_eq!(call["arguments"]["path"], "index.html");

    let (s, t) = w
        .ask("/api/chat", json!({"model": "llama9", "messages": hi}))
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert!(t.contains("not found"));
    let (s, _) = w.ask("/api/pull", json!({"model": "x"})).await;
    assert_eq!(s, StatusCode::NOT_IMPLEMENTED);
    let v = w
        .json("/api/show", json!({"model": "my-pirate-bob:latest"}))
        .await;
    assert_eq!(v["system"], "Please repeat the request.");
    assert!(v["capabilities"].to_string().contains("completion"));
}

#[tokio::test(flavor = "multi_thread")]
async fn own_models_bring_their_prompt_and_format_goes_along() {
    let w = world().await;
    let v = w.json("/api/chat", json!({"model": "my-pirate-bob", "stream": false, "format": {"type": "object"}, "options": {"num_predict": 5}, "messages": [{"role": "system", "content": "Be kind."}, {"role": "user", "content": "x"}]})).await;
    let q: Value = serde_json::from_str(v["message"]["content"].as_str().unwrap()).unwrap();
    assert_eq!(
        q["messages"][0]["content"],
        "Please repeat the request.\n\nBe kind."
    );
    assert_eq!(q["temperature"], 0.25);
    assert_eq!(q["max_tokens"], 5);
    assert_eq!(q["response_format"]["type"], "json_schema");
    // The caller's own temperature wins, and the other formats get the prompt too.
    let v = w.json("/api/chat", json!({"model": "my-pirate-bob", "stream": false, "options": {"temperature": 1.0}, "messages": [{"role": "user", "content": "x"}]})).await;
    let q: Value = serde_json::from_str(v["message"]["content"].as_str().unwrap()).unwrap();
    assert_eq!(q["temperature"], 1.0);
    let v = w
        .json(
            "/v1/responses",
            json!({"model": "my-pirate-bob", "input": "x", "instructions": "Short."}),
        )
        .await;
    assert_eq!(v["said"], "Please repeat the request.\n\nShort.");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_open_port_is_closed_to_websites() {
    let w = world().await;
    let send = async |m: Method, path: &str, k: &str, v: &str| {
        let r = w.http.request(m, format!("{}{path}", w.other)).header(k, v);
        r.send().await.unwrap()
    };
    let r = send(Method::GET, "/api/tags", "origin", "https://evil.test").await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = send(Method::GET, "/api/tags", "host", "evil.test:11434").await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = send(Method::OPTIONS, "/api/chat", "origin", "app://obsidian.md").await;
    assert_eq!(r.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        r.headers()["access-control-allow-origin"],
        "app://obsidian.md"
    );
    // Nothing that reaches files or the Library without a key.
    for p in ["/mcp", "/v1/images/generations", "/v1/audio/speech"] {
        assert_eq!(w.ask(p, json!({})).await.0, StatusCode::NOT_FOUND, "{p}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn embeds_listens_and_speaks() {
    let w = world().await;
    let (s, t) = w.ask("/api/embed", json!({"input": "a"})).await;
    assert_eq!(s, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(t.contains("Models page"), "{t}");
    for id in ["qwen3-embedding", "parakeet-v3", "supertonic-3"] {
        put(&w.core, id);
    }
    let v = w
        .json(
            "/api/embed",
            json!({"model": "qwen3-embedding", "input": ["a", "b"]}),
        )
        .await;
    assert_eq!(v["embeddings"], json!([[0, 0.5], [1, 0.5]]));
    assert_eq!(v["prompt_eval_count"], 3);
    let v = w.json("/api/embeddings", json!({"prompt": "a"})).await;
    assert_eq!(v["embedding"], json!([0, 0.5]));
    let v = w.json("/v1/embeddings", json!({"input": ["a"]})).await;
    assert_eq!(v["data"][0]["embedding"], json!([0, 0.5]));
    let (s, t) = w
        .ask(
            "/api/chat",
            json!({"model": "qwen3-embedding", "messages": [{"role": "user", "content": "x"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{t}");
    // It has an engine of its own and leaves the chat model where it is.
    assert!(w.core.stage.current().is_empty());

    // A minute of sound goes in two parts, which are joined again.
    let mut wav =
        b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data"
            .to_vec();
    let n = 60 * 32_000u32;
    wav.extend(n.to_le_bytes());
    wav.resize(wav.len() + n as usize, 0);
    let cancel = Default::default();
    let said = w.core.hear(&wav, &cancel).await.unwrap();
    assert_eq!(said, "35 seconds. 24 seconds.");
    assert!(w.core.hear(b"OggS", &cancel).await.is_err());

    let post = |p: &str| w.http.post(format!("{}{p}", w.main)).bearer_auth(w.key());
    let b = "x";
    let mut form = format!(
        "--{b}\r\ncontent-disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\n\r\n"
    )
    .into_bytes();
    form.extend(&wav);
    form.extend(format!("\r\n--{b}\r\ncontent-disposition: form-data; name=\"response_format\"\r\n\r\ntext\r\n--{b}--\r\n").as_bytes());
    let r = post("/v1/audio/transcriptions")
        .header("content-type", format!("multipart/form-data; boundary={b}"))
        .body(form)
        .send()
        .await
        .unwrap();
    assert_eq!(r.text().await.unwrap(), "35 seconds. 24 seconds.");
    let r = post("/v1/audio/speech")
        .json(&json!({"input": "Hello there.", "voice": "alloy"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["content-type"], "audio/wav");
    assert!(r.bytes().await.unwrap().starts_with(b"RIFF"));
}

#[tokio::test(flavor = "multi_thread")]
async fn draws_for_programs_that_know_openai() {
    let w = world().await;
    let p = w._dir.path().join("painter.safetensors");
    std::fs::write(&p, "weights").unwrap();
    w.core.add_file(p, Role::Image).unwrap();
    let r = w
        .http
        .post(format!("{}/v1/images/generations", w.main))
        .bearer_auth(w.key())
        .json(&json!({"prompt": "a cat", "size": "512x512"}));
    let v: Value = r.send().await.unwrap().json().await.unwrap();
    assert!(v["data"][0]["b64_json"]
        .as_str()
        .unwrap()
        .starts_with("iVBOR"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_network_needs_the_key_and_never_gets_the_tools() {
    let w = world().await;
    let get = async |host: &str, key: &str| {
        let r = w.http.get(format!("{}/v1/models", w.main));
        let r = r.header("host", host).bearer_auth(key).send();
        r.await.unwrap().status()
    };
    assert_eq!(get("192.168.1.5:4517", &w.key()).await, 403);
    let mut s = w.core.settings();
    s.network = true;
    w.core.set_settings(s).await.unwrap();
    assert_eq!(get("192.168.1.5:4517", &w.key()).await, 200);
    assert_eq!(get("192.168.1.5:4517", "wrong").await, 401);

    // The same requests from another address of the network.
    use tower::ServiceExt;
    let app = gateway::router(w.core.clone());
    let from = async |peer: &str| {
        let mut r = axum::http::Request::post("/mcp")
            .header("authorization", format!("Bearer {}", w.key()))
            .header("content-type", "application/json")
            .body(axum::body::Body::from(
                r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
            ))
            .unwrap();
        let peer: SocketAddr = peer.parse().unwrap();
        r.extensions_mut().insert(axum::extract::ConnectInfo(peer));
        app.clone().oneshot(r).await.unwrap().status()
    };
    assert_eq!(from("192.168.1.9:5000").await, 403);
    assert_eq!(from("127.0.0.1:5000").await, 200);
}
