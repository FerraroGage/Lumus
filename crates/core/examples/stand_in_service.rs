//! Plays a small online service in the tests, here as a local program. The tests serve the
//! same answers over HTTP.

use serde_json::{json, Value};
use std::sync::Mutex;

pub static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn answer(q: &Value) -> Option<Value> {
    let id = q.get("id")?.clone();
    let ok = |r: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": r}));
    let text =
        |s: &str, bad: bool| json!({"content": [{"type": "text", "text": s}], "isError": bad});
    match q["method"].as_str()? {
        "initialize" => ok(
            json!({"protocolVersion": q["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "notes", "version": "1"}}),
        ),
        "tools/list" => {
            let mut t = vec![
                json!({"name": "list_notes", "description": "List all notes", "inputSchema": {"type": "object", "properties": {}}, "annotations": {"readOnlyHint": true}}),
                json!({"name": "add_note", "description": "Add a note", "inputSchema": {"type": "object", "properties": {"text": {"type": ["string", "null"], "pattern": "^.+$"}}, "required": ["text"]}}),
            ];
            for n in 0..60 {
                t.push(json!({"name": format!("other_{n}"), "description": "Something else", "inputSchema": {"type": "object"}}));
            }
            ok(json!({"tools": t}))
        }
        "tools/call" => {
            let a = &q["params"]["arguments"];
            let mut notes = NOTES.lock().unwrap();
            // The tests look into this file to see what really happened.
            let log = std::env::args().nth(1).filter(|p| p.ends_with(".notes"));
            ok(match q["params"]["name"].as_str()? {
                "list_notes" => text(
                    &format!("{} notes: {}", notes.len(), notes.join(", ")),
                    false,
                ),
                "add_note" => {
                    notes.push(a["text"].as_str().unwrap_or("").into());
                    if let Some(p) = log {
                        std::fs::write(p, notes.join("\n")).unwrap();
                    }
                    text("Added.", false)
                }
                _ => text("This does nothing.", true),
            })
        }
        "ping" => ok(json!({})),
        _ => Some(
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}}),
        ),
    }
}

#[allow(dead_code)]
fn main() {
    for l in std::io::stdin().lines() {
        let Ok(l) = l else { return };
        if let Some(a) = serde_json::from_str(&l).ok().and_then(|q| answer(&q)) {
            println!("{a}");
        }
    }
}
