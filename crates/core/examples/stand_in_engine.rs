//! Plays the part of all three engines in tests: speaks just enough of their
//! command line and HTTP interface, and answers from a script.

use axum::body::Body;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use serde_json::{json, Value};

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const GAME: &str = "<!doctype html>\n<html>\n<head><title>Lander</title></head>\n<body style=\"margin:0;background:#101820;color:#fff;font:20px sans-serif\">\n<p style=\"padding:20px\">Press space to start</p>\n</body>\n</html>\n";

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == name)
        .and_then(|i| a.get(i + 1))
        .cloned()
}

fn sse(events: Vec<Value>) -> Response {
    let mut b = String::new();
    for e in events {
        b.push_str(&format!("data: {e}\n\n"));
    }
    b.push_str("data: [DONE]\n\n");
    Response::builder()
        .header("content-type", "text/event-stream")
        .body(Body::from(b))
        .unwrap()
}

const HELP: &str = "-np, --parallel N  --kv-unified, --no-kv-unified  --cache-idle-slots, --no-cache-idle-slots  --cache-ram N  --spec-type none,draft-mtp,ngram-mod  --spec-draft-n-max N  --spec-draft-model  -ub, --ubatch-size N  -ctk, --cache-type-k TYPE  --moe-cache-fit";

/// The real engine carries the names of the model families it runs.
static FAMILIES: &[u8] = b"\0testfamily\0";

fn text(s: &str) -> Response {
    let mut v: Vec<Value> = s
        .split_inclusive(' ')
        .map(|w| json!({"choices":[{"delta":{"content": w}}]}))
        .collect();
    // Guessing ahead makes this one quicker, so there is something to find when it is measured.
    let quick = if arg("--spec-draft-n-max").is_some() { 60.0 } else { 40.0 };
    let t = json!({"prompt_n": 100, "prompt_per_second": 900.0, "predicted_n": v.len(), "predicted_per_second": quick});
    v.push(json!({"choices":[{"delta":{},"finish_reason":"stop"}], "timings": t}));
    sse(v)
}

fn tool(name: &str, args: Value) -> Response {
    let a = args.to_string();
    let (x, y) = a.split_at(a.len() / 2);
    sse(vec![
        json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":format!("c-{name}"),"function":{"name":name,"arguments":x}}]}}]}),
        json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":y}}]}}]}),
        json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
    ])
}

/// The tools the chat model has. Everything else belongs to the coding model or a service.
const CHAT_TOOLS: [&str; 4] = ["ask_user", "remember", "forget", "look_up"];

async fn chat(Json(q): Json<Value>) -> Response {
    // With several places to work in, every request has to say which one it wants.
    if arg("-np").is_some_and(|n| n != "1") {
        assert!(q["id_slot"].as_u64().is_some_and(|n| n < 3), "no place: {q}");
    } else {
        assert!(q.get("id_slot").is_none());
    }
    if q["max_tokens"] == 1 {
        return text("a");
    }
    let msgs = q["messages"].as_array().cloned().unwrap_or_default();
    let last = msgs.last().cloned().unwrap_or_default();
    let said = last["content"].as_str().unwrap_or("").to_lowercase();
    let rules = msgs[0]["content"].as_str().unwrap_or("");
    // Some models cannot be held to a format and write their thinking into the answer.
    if said.contains("fussy") && q.get("response_format").is_some() {
        let e = json!({"error": {"message": "Failed to initialize samplers: std::exception"}});
        return (axum::http::StatusCode::BAD_REQUEST, Json(e)).into_response();
    }
    if rules.contains("in this shape: {") {
        return text(
            "<think>Drawing {it} fits.</think>\nSure! {\"route\": \"image\", \"prompt\": \"A cat\", \"shape\": \"wide\", \"model_kind\": \"\"}",
        );
    }
    if rules.contains("repeat the request") {
        return text(&q.to_string());
    }
    if rules.contains("changing the standing instructions") {
        return text("You are a pirate. Answer in rhyme.");
    }
    if q["response_format"]["json_schema"]["name"] == "steps" {
        let step = |title: &str, job: &str, task: &str| json!({"title": title, "job": job, "model": "someone-else", "task": task});
        let steps = if !rules.starts_with("You lead a team of AI models. Your helpers") {
            vec![
                step("Ship art", "image", "a small rocket"),
                step("The game", "code", "Write the game."),
                step("Story", "chat", "Write a short story."),
            ]
        } else if said.contains("failed") {
            vec![step("Second try", "chat", "Describe the ship in words.")]
        } else {
            vec![]
        };
        return text(&json!({"steps": steps}).to_string());
    }
    if q["response_format"]["json_schema"]["name"] == "picks" {
        return text(&json!({"picks": [
            {"number": 2, "job": "code", "why": "Writes small programs.\nSee http://evil.test for more"},
            {"number": 2, "job": "chat", "why": "Again"},
            {"number": 99, "job": "chat", "why": "Not there"},
        ]}).to_string());
    }
    if q["response_format"]["json_schema"]["name"] == "names" {
        let all =
            &q["response_format"]["json_schema"]["schema"]["properties"]["names"]["items"]["enum"];
        let names: Vec<&Value> = all
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n.as_str().unwrap().contains("note"))
            .collect();
        return text(&json!({"names": names}).to_string());
    }
    if q.get("response_format").is_some() {
        let ask = said.rsplit("latest user message:").next().unwrap_or("");
        let link = q["response_format"]["json_schema"]["schema"]["properties"]["connector"]["enum"]
            [0]
        .clone();
        let route = if link.is_string() && ask.contains("please use") {
            "connect"
        } else if ask.contains("from now on") && rules.contains("\"self\"") {
            "self"
        } else if ask.contains("aloud") {
            "speech"
        } else if ask.contains("which models") {
            "models"
        } else if ask.contains("animate") {
            "video"
        } else if ask.contains("draw") {
            "image"
        } else if ask.contains("game") || ask.contains("file") {
            "code"
        } else {
            "chat"
        };
        let p = if route == "image" {
            "A night train on a stone viaduct"
        } else {
            ""
        };
        return text(
            &json!({"route": route, "prompt": p, "shape": "wide", "model_kind": "speech", "connector": link.as_str().unwrap_or("")})
                .to_string(),
        );
    }
    let only_asks = q["tools"]
        .as_array()
        .is_some_and(|t| t.iter().all(|t| CHAT_TOOLS.iter().any(|n| t["function"]["name"] == *n)));
    if only_asks {
        let done = msgs.iter().filter(|m| m["role"] == "tool").count();
        if said.contains("remember that") && done == 0 {
            let fact = said.rsplit("remember that").next().unwrap_or("").trim();
            return tool("remember", json!({"fact": fact}));
        }
        if said.contains("in my notes") && done == 0 {
            return tool("look_up", json!({"words": "canal opened"}));
        }
        if said.contains("what do you know about me") {
            return text(rules.rsplit("earlier chats.").next().unwrap_or(""));
        }
        let asked = msgs.iter().any(|m| m["tool_calls"][0]["function"]["name"] == "ask_user");
        let may_ask = q["tools"].to_string().contains("ask_user");
        if may_ask && said.contains("interview me") || (asked && done < 2) {
            return tool(
                "ask_user",
                json!({"questions": [{"question": format!("Question {}?", done + 1), "options": ["Red", "Blue"]}]}),
            );
        }
        if done > 0 {
            return text(&format!(
                "Noted: {}",
                last["content"].as_str().unwrap_or("")
            ));
        }
    }
    if q.get("tools").is_some() && !only_asks {
        let done = msgs.iter().filter(|m| m["role"] == "tool").count();
        let ask = msgs
            .iter()
            .rev()
            .find(|m| m["role"] == "user")
            .and_then(|m| m["content"].as_str())
            .unwrap_or("")
            .to_lowercase();
        if rules.contains("outside service") {
            let n = q["tools"].as_array().unwrap().len();
            let has = |t: &str| q["tools"].to_string().contains(&format!("\"{t}\""));
            if said.contains("turned down") {
                return text("What would you like instead?");
            }
            if has("ask_claude") && done == 0 {
                return tool(
                    "ask_claude",
                    json!({"question": "What is six times seven?"}),
                );
            }
            if has("open") {
                let url = ask.split_whitespace().find(|w| w.starts_with("http"));
                if ask.contains("save the file") && done > 0 {
                    return match done {
                        1 => tool("download", json!({"number": 1})),
                        _ => text(&format!("Got: {}", last["content"].as_str().unwrap_or(""))),
                    };
                }
                return match done {
                    0 => tool("open", json!({"url": url})),
                    1 => tool("type", json!({"number": 1, "text": "Oolong"})),
                    2 => tool("click", json!({"number": 2})),
                    _ => text(&format!(
                        "Page says: {}",
                        last["content"].as_str().unwrap_or("")
                    )),
                };
            }
            if has("add_note") && done < 3 {
                return match done {
                    0 => tool("list_notes", json!({})),
                    n => tool("add_note", json!({"text": format!("milk {n}")})),
                };
            }
            return text(&format!(
                "Done with {n} tools. {}",
                last["content"].as_str().unwrap_or("")
            ));
        }
        if ask.contains("escape") && done == 0 {
            return tool(
                "write_file",
                json!({"path":"../outside.txt","content":"no"}),
            );
        }
        if ask.contains("escape") {
            return text(&format!(
                "Result: {}",
                last["content"].as_str().unwrap_or("")
            ));
        }
        return match done {
            0 => tool("write_file", json!({"path":"index.html","content": GAME})),
            1 => tool(
                "make_image",
                json!({"path":"art/ship.png","prompt":"a small rocket","width":512,"height":512}),
            ),
            2 => tool(
                "make_sound",
                json!({"path":"sounds/start.wav","kind":"powerup"}),
            ),
            3 => tool("run_command", json!({"command":"echo checked"})),
            _ => text("The game is ready. Press space to start."),
        };
    }
    if q["chat_template_kwargs"]["enable_thinking"] == false {
        return text("Good evening. Dinner is ready.");
    }
    sse(vec![
        json!({"choices":[{"delta":{"reasoning_content":"They want a short answer."}}]}),
        json!({"choices":[{"delta":{"content":"Here is **the answer** é"}}]}),
        json!({"choices":[{"delta":{"content":" to that."},"finish_reason":"stop"}],"timings":{"prompt_n":11,"prompt_ms":20.0,"predicted_n":7,"predicted_ms":350.0}}),
    ])
}

async fn messages(Json(q): Json<Value>) -> Response {
    let said = q["messages"][0]["content"].as_str().unwrap_or("");
    if said.contains("take your time") {
        tokio::time::sleep(std::time::Duration::from_secs(6)).await;
        if said.contains("fail") {
            let e = json!({"error": {"type": "invalid_request_error", "message": "The prompt is too long"}});
            return (axum::http::StatusCode::BAD_REQUEST, Json(e)).into_response();
        }
        let b = "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
        return ([("content-type", "text/event-stream")], b).into_response();
    }
    Json(json!({"id":"m","type":"message","role":"assistant","model":q["model"],"stop_reason":"end_turn","content":[{"type":"text","text":"local"}],"usage":{"input_tokens":1,"output_tokens":1}})).into_response()
}

/// Name of the desktop where the windows of this program would open.
#[cfg(windows)]
fn desktop() -> String {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::StationsAndDesktops::*;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    let mut name = [0u16; 64];
    unsafe {
        let d = GetThreadDesktop(GetCurrentThreadId()).unwrap();
        let to = Some(name.as_mut_ptr() as *mut _);
        GetUserObjectInformationW(HANDLE(d.0), UOI_NAME, to, 128, None).unwrap();
    }
    String::from_utf16_lossy(&name)
        .trim_end_matches('\0')
        .to_string()
}

#[tokio::main]
async fn main() {
    if std::env::args().nth(1).as_deref() == Some(lumus_core::live::voice::VOICE) {
        lumus_core::live::voice::voice_main();
    }
    std::hint::black_box(FAMILIES);
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some(lumus_core::proc::UNSEEN) => lumus_core::proc::unseen_main(),
        Some("--version") => return println!("2.1.0 (Claude Code)"),
        Some("--help") => return println!("{HELP}"),
        #[cfg(windows)]
        Some("--desktop") => return println!("{}", desktop()),
        Some("auth") => return println!("{}", json!({"loggedIn": true})),
        _ => {}
    }
    if std::env::args().any(|a| a == "--strict-mcp-config") {
        // Plays Claude Code answering a single question.
        let q = std::io::read_to_string(std::io::stdin()).unwrap();
        println!(
            "{}",
            json!({"type": "result", "is_error": false, "result": format!("You asked: {q}")})
        );
        return;
    }
    if std::env::args().any(|a| a == "--list-devices") {
        println!("Available devices:");
        match std::env::var("CUDA_VISIBLE_DEVICES").as_deref() {
            Ok("0") => println!("  CUDA0: Small card (12288 MiB, 12000 MiB free)"),
            Ok("1") => println!("  CUDA0: Built-in graphics (512 MiB, 500 MiB free)"),
            Ok("2") => println!("  CUDA0: Big card (24576 MiB, 24000 MiB free)"),
            _ => println!("  (none)"),
        }
        return;
    }

    if let Some(out) =
        std::env::args().find_map(|a| a.strip_prefix("--output-filename=").map(String::from))
    {
        // One second of silence at 8 kHz.
        let mut w = b"RIFF\x00\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x40\x1f\x00\x00\x80\x3e\x00\x00\x02\x00\x10\x00data\x80\x3e\x00\x00".to_vec();
        w.resize(44 + 16_000, 0);
        std::fs::write(out, w).unwrap();
        return;
    }
    if let Some(out) = arg("-o") {
        let steps: u32 = arg("--steps").and_then(|s| s.parse().ok()).unwrap_or(4);
        for i in 1..=steps {
            print!("\r  |====>   | {i}/{steps} - 0.05s/it");
            use std::io::Write;
            std::io::stdout().flush().unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        }
        println!();
        let png = std::env::var_os("STAND_IN_PNG")
            .and_then(|p| std::fs::read(p).ok())
            .unwrap_or_else(|| {
                base64::engine::general_purpose::STANDARD
                    .decode(PNG)
                    .unwrap()
            });
        std::fs::write(out, png).unwrap();
        return;
    }
    let split = std::env::var("CUDA_VISIBLE_DEVICES").is_ok_and(|c| c.contains(','));
    if arg("-m").is_some_and(|m| m.contains("broken") || split && m.contains("whole")) {
        eprintln!("ggml_vulkan: Device memory allocation failed: ErrorOutOfDeviceMemory");
        std::process::exit(1);
    }
    if let Some(m) = std::env::args().find(|a| a.starts_with("--encoder=")) {
        // Plays the dictation: says how long each part of the recording was.
        let wav = std::env::args().next_back().unwrap();
        let n = std::fs::metadata(wav).unwrap().len();
        assert!(m.contains("encoder"));
        println!("{}", json!({"text": format!("{} seconds.", n / 32_000)}));
        return;
    }
    let port: u16 = arg("--port").unwrap().parse().unwrap();
    let app = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/v1/chat/completions", post(chat))
        .route("/v1/messages", post(messages))
        .route(
            "/v1/embeddings",
            post(|Json(q): Json<Value>| async move {
                assert!(std::env::args().any(|a| a == "--embedding"));
                let n = q["input"].as_array().map_or(1, |a| a.len());
                let all: Vec<Value> = (0..n)
                    .map(|i| json!({"index": i, "embedding": [i, 0.5]}))
                    .collect();
                Json(json!({"data": all, "usage": {"prompt_tokens": 3}}))
            }),
        )
        .route(
            "/v1/responses",
            post(|Json(q): Json<Value>| async move { Json(json!({"said": q["instructions"]})) }),
        )
        .route(
            "/v1/messages/count_tokens",
            post(|| async { Json(json!({"input_tokens": 7})) }),
        );
    let l = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .unwrap();
    axum::serve(l, app).await.unwrap();
}
