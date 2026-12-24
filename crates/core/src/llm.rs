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
}

pub enum Delta<'a> {
    Text(&'a str),
    Thinking(&'a str),
    /// A tool call is being written; carries its name and size so far.
    Tool(&'a str, usize),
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

pub async fn chat(
    http: &reqwest::Client,
    l: &Loaded,
    mut body: Value,
    cancel: &CancellationToken,
    mut on: impl FnMut(Delta),
) -> Result<Reply> {
    body["stream"] = json!(true);
    body["model"] = json!(l.model);
    let send = http
        .post(format!("{}/v1/chat/completions", l.url))
        .bearer_auth(&l.key)
        .json(&body)
        .send();
    let r = tokio::select! {
        _ = cancel.cancelled() => bail!("stopped"),
        r = send => r,
    };
    let r = match r {
        Ok(r) => r,
        Err(e) => bail!(
            "{}",
            l.crash_reason()
                .unwrap_or_else(|| format!("The model did not answer: {e}"))
        ),
    };
    if !r.status().is_success() {
        let t = r.text().await.unwrap_or_default();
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
    }
    let mut out = Reply::default();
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
        }
    }
    Ok(out)
}

fn absorb(out: &mut Reply, v: &Value, on: &mut impl FnMut(Delta)) {
    let c = &v["choices"][0];
    let d = &c["delta"];
    if let Some(t) = d["reasoning_content"].as_str().filter(|t| !t.is_empty()) {
        out.thinking.push_str(t);
        on(Delta::Thinking(t));
    }
    if let Some(t) = d["content"].as_str().filter(|t| !t.is_empty()) {
        out.text.push_str(t);
        on(Delta::Text(t));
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
