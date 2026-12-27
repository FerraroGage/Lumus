//! Keeps the model that turns text into numbers in an engine of its own. It is small and runs on
//! the processor, so it never pushes a chat model off the graphics card.

use crate::catalog::{FileKind, Model};
use crate::engines::Installed;
use crate::{proc, stage};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

const IDLE: Duration = Duration::from_secs(300);
/// The longest text it reads in one go.
const CONTEXT: u32 = 8192;

struct Running {
    model: String,
    child: Child,
    url: String,
    key: String,
    used: Instant,
}

#[derive(Default)]
pub struct Embedder(Mutex<Option<Running>>);

impl Embedder {
    pub async fn ask(
        &self,
        http: &reqwest::Client,
        engine: &Installed,
        m: &Model,
        models_dir: &Path,
        mut body: Value,
    ) -> Result<Value> {
        // One at a time: the engine would only queue them itself.
        let mut now = self.0.lock().await;
        let fits = now
            .as_mut()
            .is_some_and(|r| r.model == m.id && matches!(r.child.try_wait(), Ok(None)));
        if !fits {
            stop(&mut now).await;
            *now = Some(start(engine, m, models_dir).await?);
        }
        let r = now.as_mut().expect("just started");
        body["model"] = json!(m.id);
        let a = http
            .post(format!("{}/v1/embeddings", r.url))
            .bearer_auth(&r.key)
            .json(&body)
            .send()
            .await
            .context("The search model did not answer")?;
        r.used = Instant::now();
        let good = a.status().is_success();
        let v: Value = a.json().await.context("The search model did not answer")?;
        if !good {
            let why = v["error"]["message"].as_str().unwrap_or("unknown reason");
            bail!("The search model could not read this: {why}");
        }
        Ok(v)
    }

    pub async fn stop_if_idle(&self) {
        if let Ok(mut now) = self.0.try_lock() {
            if now.as_ref().is_some_and(|r| r.used.elapsed() > IDLE) {
                stop(&mut now).await;
            }
        }
    }

    pub async fn stop(&self) {
        stop(&mut *self.0.lock().await).await;
    }
}

async fn stop(now: &mut Option<Running>) {
    if let Some(mut r) = now.take() {
        proc::kill_tree(&mut r.child).await;
    }
}

async fn start(engine: &Installed, m: &Model, models_dir: &Path) -> Result<Running> {
    let weights = m
        .path_of(FileKind::Model, models_dir)
        .context("This model has no weights file")?;
    let port = stage::free_port()?;
    let key = crate::settings::new_token();
    let size = CONTEXT.to_string();
    let mut cmd = Command::new(&engine.exe);
    cmd.arg("-m").arg(&weights);
    cmd.args(["--host", "127.0.0.1", "--port", &port.to_string()]);
    cmd.args(["--embedding", "-ngl", "0", "-np", "1", "--no-webui"]);
    // A text has to fit into one batch as a whole.
    cmd.args(["-c", &size, "-b", &size, "-ub", &size, "--alias", &m.id]);
    cmd.env("LLAMA_API_KEY", &key);
    if let Some(d) = engine.exe.parent() {
        cmd.current_dir(d);
    }
    let (child, _tail, url) = stage::boot(cmd, m, port).await?;
    Ok(Running {
        model: m.id.clone(),
        child,
        url,
        key,
        used: Instant::now(),
    })
}
