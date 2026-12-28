use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::stage::Loaded;

#[derive(Clone, Debug, Default)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Clone, Debug, Default)]
pub struct Reply {
    pub text: String,
    pub thinking: String,
    pub calls: Vec<ToolCall>,
    /// The model ran into the end of its context or output limit.
    pub cut_off: bool,
    /// What the engine measured, when it says so.
    pub timings: Value,
    /// Who answered, when that was only settled on the way.
    pub by: Option<String>,
    stage: Stage,
    /// The end of what came in, while it could still be part of a tag.
    held: String,
}

/// Some models write their thinking into the answer, between two tags.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Start,
    Thinking,
    Answer,
}

const OPEN: &str = "<think>";
const CLOSE: &str = "</think>";

impl Reply {
    fn add(&mut self, t: &str, last: bool, on: &mut impl FnMut(Delta)) {
        self.held.push_str(t);
        if self.stage == Stage::Start {
            let start = self.held.trim_start();
            if let Some(rest) = start.strip_prefix(OPEN) {
                self.held = rest.to_string();
                self.stage = Stage::Thinking;
            } else if last || !OPEN.starts_with(start) {
                self.stage = Stage::Answer;
            } else {
                return;
            }
        }
        if self.stage == Stage::Thinking {
            let (now, rest) = match self.held.split_once(CLOSE) {
                Some((a, b)) => {
                    self.stage = Stage::Answer;
                    (a.to_string(), b.to_string())
                }
                None => {
                    let keep = (1..CLOSE.len())
                        .rev()
                        .find(|n| !last && self.held.ends_with(&CLOSE[..*n]))
                        .unwrap_or(0);
                    let (a, b) = self.held.split_at(self.held.len() - keep);
                    (a.to_string(), b.to_string())
                }
            };
            self.held = rest;
            if !(self.thinking.is_empty() && now.trim().is_empty()) {
                self.thinking.push_str(&now);
                on(Delta::Thinking(&now));
            }
        }
        if self.stage == Stage::Answer {
            let all = std::mem::take(&mut self.held);
            let now = if self.text.is_empty() {
                all.trim_start()
            } else {
                &all
            };
            if !now.is_empty() {
                self.text.push_str(now);
                on(Delta::Text(now));
            }
        }
    }
}

/// The first complete object in an answer.
fn object(s: &str) -> Option<Value> {
    let s = s.get(s.find('{')?..)?;
    let mut all = serde_json::Deserializer::from_str(s).into_iter::<Value>();
    all.next()?.ok()
}

/// A schema the way a person would write it down. Small models only repeat a real one.
fn shape(s: &Value) -> String {
    if let Some(e) = s["enum"].as_array() {
        let all: Vec<String> = e.iter().map(Value::to_string).collect();
        return all.join(" or ");
    }
    match s["type"].as_str() {
        Some("object") => {
            let all: Vec<String> = s["properties"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| format!("\"{k}\": {}", shape(v)))
                .collect();
            format!("{{{}}}", all.join(", "))
        }
        Some("array") => format!("[{}, ...]", shape(&s["items"])),
        Some("integer") => "number".into(),
        Some("boolean") => "true or false".into(),
        _ => "\"text\"".into(),
    }
}

/// For models that cannot be held to a format: asks for it in words.
pub(crate) fn ask_in_words(body: &mut Value) -> bool {
    let Some(f) = body
        .as_object_mut()
        .and_then(|b| b.remove("response_format"))
    else {
        return false;
    };
    let rule = format!(
        "\n\nAnswer with one JSON object and no other words, in this shape: {}",
        shape(&f["json_schema"]["schema"])
    );
    match &mut body["messages"][0]["content"] {
        Value::String(s) => s.push_str(&rule),
        _ => return false,
    }
    true
}

pub enum Delta<'a> {
    Text(&'a str),
    Thinking(&'a str),
    /// A tool call is being written; carries its name and size so far.
    Tool(&'a str, usize),
    /// How much of a long text the model has read so far, out of a hundred.
    Reading(u8),
}

/// Rough token count, good enough for trimming history before the engine does the real one.
pub fn estimate(v: &Value) -> usize {
    match v {
        Value::String(s) if s.starts_with("data:image") => 1200,
        Value::String(s) => s.len() / 3,
        Value::Array(a) => a.iter().map(estimate).sum(),
        Value::Object(o) => o.values().map(estimate).sum::<usize>() + 4,
        _ => 1,
    }
}

async fn request(
    http: &reqwest::Client,
    l: &Loaded,
    body: &Value,
    cancel: &CancellationToken,
) -> Result<reqwest::Response> {
    let send = http
        .post(format!("{}/v1/chat/completions", l.url))
        .bearer_auth(&l.key)
        .json(body)
        .send();
    let r = tokio::select! {
        _ = cancel.cancelled() => bail!("stopped"),
        r = send => r,
    };
    r.map_err(|e| {
        anyhow::anyhow!(
            "{}",
            l.crash_reason()
                .unwrap_or_else(|| format!("The model did not answer: {e}"))
        )
    })
}

pub async fn chat(
    http: &reqwest::Client,
    l: &Loaded,
    mut body: Value,
    cancel: &CancellationToken,
    mut on: impl FnMut(Delta),
) -> Result<Reply> {
    body["stream"] = json!(true);
    body["model"] = json!(l.model);
    if l.lanes > 1 {
        // Only the chat and the choice of a model have a place of their own.
        if body.get("id_slot").is_none() {
            body["id_slot"] = json!(crate::speed::Lane::Work as u32);
        }
        body["return_progress"] = json!(true);
    } else if let Some(b) = body.as_object_mut() {
        b.remove("id_slot");
    }
    let mut in_words = false;
    let r = loop {
        let r = request(http, l, &body, cancel).await?;
        if r.status().is_success() {
            break r;
        }
        let t = r.text().await.unwrap_or_default();
        if t.contains("samplers") && !in_words && ask_in_words(&mut body) {
            tracing::info!("this model cannot be held to a format, asking in words");
            in_words = true;
            continue;
        }
        tracing::error!("engine refused a request: {t}");
        if t.contains("exceed") && t.contains("context") {
            bail!("This chat is longer than the model can read at once. Start a new chat, or raise the context size in Settings.");
        }
        let v: Value = serde_json::from_str(&t).unwrap_or_default();
        bail!(
            "The model could not answer: {}",
            v["error"]["message"]
                .as_str()
                .unwrap_or("unknown engine error")
        );
    };
    let by = r.headers().get(crate::services::BY).and_then(|v| v.to_str().ok()).map(str::to_string);
    let mut out = Reply { by, ..Default::default() };
    let mut s = r.bytes_stream();
    let mut buf: Vec<u8> = vec![];
    'read: loop {
        let chunk = tokio::select! {
            _ = cancel.cancelled() => bail!("stopped"),
            c = s.next() => c,
        };
        let Some(chunk) = chunk else { break };
        let chunk = match chunk {
            Ok(c) => c,
            Err(_) => {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                bail!(
                    "{}",
                    l.crash_reason()
                        .unwrap_or_else(|| "The model stopped in the middle of its answer.".into())
                )
            }
        };
        buf.extend_from_slice(&chunk);
        // Split on bytes so a character cut in half by the network is never decoded early.
        while let Some(i) = buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buf.drain(..=i).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(data) = line.trim().strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                break 'read;
            }
            let v: Value =
                serde_json::from_str(data).context("unreadable answer from the engine")?;
            if let Some(m) = v["error"]["message"].as_str() {
                bail!("The model could not answer: {m}");
            }
            absorb(&mut out, &v, &mut on);
            // Nothing after the object is of use, and a slow model may go on for a while.
            if in_words && object(&out.text).is_some_and(|o| o.is_object()) {
                break 'read;
            }
        }
    }
    out.add("", true, &mut on);
    if in_words {
        if let Some(o) = object(&out.text) {
            out.text = o.to_string();
        }
    }
    Ok(out)
}

fn absorb(out: &mut Reply, v: &Value, on: &mut impl FnMut(Delta)) {
    if v["timings"].is_object() {
        out.timings = v["timings"].clone();
    }
    let p = &v["prompt_progress"];
    if let (Some(all), Some(done)) = (p["total"].as_u64(), p["processed"].as_u64()) {
        let known = p["cache"].as_u64().unwrap_or(0);
        // A short text is read before anybody could look at a number.
        if all.saturating_sub(known) > 1500 {
            on(Delta::Reading((done * 100 / all.max(1)).min(100) as u8));
        }
    }
    let c = &v["choices"][0];
    let d = &c["delta"];
    // The engine here says reasoning_content, several services say reasoning.
    let thought = d["reasoning_content"].as_str().or(d["reasoning"].as_str());
    if let Some(t) = thought.filter(|t| !t.is_empty()) {
        out.thinking.push_str(t);
        on(Delta::Thinking(t));
    }
    if let Some(t) = d["content"].as_str().filter(|t| !t.is_empty()) {
        out.add(t, false, on);
    }
    for tc in d["tool_calls"].as_array().into_iter().flatten() {
        let i = tc["index"].as_u64().unwrap_or(0) as usize;
        if i > 63 {
            continue;
        }
        while out.calls.len() <= i {
            out.calls.push(ToolCall::default());
        }
        let e = &mut out.calls[i];
        if let Some(id) = tc["id"].as_str() {
            e.id = id.into();
        }
        if let Some(n) = tc["function"]["name"].as_str() {
            e.name.push_str(n);
        }
        if let Some(a) = tc["function"]["arguments"].as_str() {
            e.arguments.push_str(a);
        }
        on(Delta::Tool(&e.name, e.arguments.len()));
    }
    if c["finish_reason"].as_str() == Some("length") {
        out.cut_off = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_schema_in_words() {
        let s = json!({"type": "object", "properties": {"picks": {"type": "array", "items": {"type": "object", "properties": {
            "job": {"type": "string", "enum": ["chat", "code"]}, "n": {"type": "integer"}, "why": {"type": "string"}}}}}});
        assert_eq!(
            shape(&s),
            r#"{"picks": [{"job": "chat" or "code", "n": number, "why": "text"}, ...]}"#
        );
    }

    #[test]
    fn takes_thinking_out_of_the_answer() {
        let run = |parts: &[&str]| {
            let mut r = Reply::default();
            for p in parts {
                r.add(p, false, &mut |_| {});
            }
            r.add("", true, &mut |_| {});
            (r.thinking, r.text)
        };
        let t = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            run(&["<th", "ink>\nhm", "m</thi", "nk>\n", "\nHi", " you"]),
            t("\nhmm", "Hi you")
        );
        assert_eq!(run(&["<think>\n\n</think>\n\nHi"]), t("", "Hi"));
        assert_eq!(run(&["Use <think> here"]), t("", "Use <think> here"));
        assert_eq!(run(&["<"]), t("", "<"));
        assert_eq!(run(&["<think>never é ends</"]), t("never é ends</", ""));
    }

    #[test]
    fn joins_streamed_tool_calls() {
        let mut r = Reply::default();
        for v in [
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"write_file","arguments":"{\"pa"}}]}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"th\":1}"}}]}}]}),
            json!({"choices":[{"delta":{"tool_calls":[{"index":1,"id":"b","function":{"name":"list_files","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}),
        ] {
            absorb(&mut r, &v, &mut |_| {});
        }
        assert_eq!(r.calls.len(), 2);
        assert_eq!(r.calls[0].arguments, "{\"path\":1}");
        assert_eq!(r.calls[1].name, "list_files");
    }
}
