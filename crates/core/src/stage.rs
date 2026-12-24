//! Holds the one text model that is loaded. Requests share it; asking for a
//! different model waits for them to finish, then swaps.

use crate::cards::Only;
use crate::catalog::{FileKind, Model};
use crate::engines::Installed;
use crate::proc;
use crate::settings::Backend;
use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

type Tail = Arc<Mutex<VecDeque<String>>>;

pub struct Loaded {
    only: Option<Only>,
    pub model: String,
    pub name: String,
    pub context: u32,
    pub url: String,
    pub key: String,
    pub vision: bool,
    child: Mutex<Child>,
    tail: Tail,
}

impl Loaded {
    fn alive(&self) -> bool {
        matches!(self.child.lock().try_wait(), Ok(None))
    }
    pub fn crash_reason(&self) -> Option<String> {
        if self.alive() {
            None
        } else {
            Some(explain(&self.tail))
        }
    }
}

pub struct Stage {
    slot: Arc<RwLock<Option<Loaded>>>,
    last_used: Mutex<Instant>,
    current: Mutex<Option<(String, String)>>,
}

pub type Lease = OwnedRwLockReadGuard<Option<Loaded>, Loaded>;

/// Holds the graphics card with no text model on it.
pub struct Cleared {
    _guard: OwnedRwLockWriteGuard<Option<Loaded>>,
}

impl Default for Stage {
    fn default() -> Self {
        Self {
            slot: Arc::new(RwLock::new(None)),
            last_used: Mutex::new(Instant::now()),
            current: Mutex::new(None),
        }
    }
}

impl Stage {
    /// Id and name of the loaded model.
    pub fn current(&self) -> Option<(String, String)> {
        self.current.lock().clone()
    }

    pub async fn acquire(
        &self,
        m: &Model,
        engine: &Installed,
        models_dir: &Path,
        context: u32,
        only: Option<&Only>,
        on_load: impl Fn(&str),
    ) -> Result<Lease> {
        *self.last_used.lock() = Instant::now();
        let context = if m.max_context > 0 {
            context.min(m.max_context)
        } else {
            context
        };
        let fits = |l: &Loaded| {
            l.model == m.id && l.context >= context && l.only.as_ref() == only && l.alive()
        };
        let r = self.slot.clone().read_owned().await;
        if r.as_ref().is_some_and(fits) {
            return Ok(OwnedRwLockReadGuard::map(r, |s| {
                s.as_ref().expect("checked above")
            }));
        }
        drop(r);
        let mut w = self.slot.clone().write_owned().await;
        // Someone else may have loaded it while this call waited for the lock.
        if !w.as_ref().is_some_and(fits) {
            on_load(&m.name);
            self.stop(&mut w).await;
            let l = start(m, engine, models_dir, context, only).await?;
            *self.current.lock() = Some((l.model.clone(), l.name.clone()));
            *w = Some(l);
        }
        *self.last_used.lock() = Instant::now();
        Ok(OwnedRwLockReadGuard::map(w.downgrade(), |s| {
            s.as_ref().expect("just loaded")
        }))
    }

    async fn stop(&self, slot: &mut Option<Loaded>) {
        if let Some(l) = slot.take() {
            let mut c = l.child.into_inner();
            proc::kill_tree(&mut c).await;
        }
        *self.current.lock() = None;
    }

    /// Waits for running requests, then frees the card until the guard is dropped.
    pub async fn clear(&self) -> Cleared {
        let mut g = self.slot.clone().write_owned().await;
        self.stop(&mut g).await;
        Cleared { _guard: g }
    }

    pub async fn unload(&self) {
        drop(self.clear().await);
    }

    /// Frees the memory after a while without use. Never interrupts a request.
    pub async fn unload_if_idle(&self, after: Duration) -> bool {
        if self.last_used.lock().elapsed() < after || self.current().is_none() {
            return false;
        }
        let Ok(mut g) = self.slot.clone().try_write_owned() else {
            *self.last_used.lock() = Instant::now();
            return false;
        };
        self.stop(&mut g).await;
        true
    }

    pub fn touch(&self) {
        *self.last_used.lock() = Instant::now();
    }
}

fn free_port() -> Result<u16> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port())
}

fn watch(r: impl tokio::io::AsyncRead + Unpin + Send + 'static, tail: Tail) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(r).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            tracing::debug!(target: "engine", "{l}");
            let mut t = tail.lock();
            if t.len() >= 60 {
                t.pop_front();
            }
            t.push_back(l);
        }
    });
}

async fn start(
    m: &Model,
    engine: &Installed,
    models_dir: &Path,
    context: u32,
    only: Option<&Only>,
) -> Result<Loaded> {
    let weights = m
        .path_of(FileKind::Model, models_dir)
        .context("This model has no weights file")?;
    if !weights.is_file() {
        bail!("{} is not downloaded. Get it on the Models page.", m.name);
    }
    let port = free_port()?;
    let key = crate::settings::new_token();
    let mut cmd = Command::new(&engine.exe);
    cmd.arg("-m").arg(&weights);
    cmd.args([
        "--host",
        "127.0.0.1",
        "--port",
        &port.to_string(),
        "-c",
        &context.to_string(),
        "-np",
        "1",
        "--jinja",
        "--no-webui",
        "--alias",
        &m.id,
    ]);
    // The key goes through the environment so it does not show in the process list.
    cmd.env("LLAMA_API_KEY", &key);
    if let Some((var, card)) = only {
        cmd.env(var, card);
    }
    if engine.backend == Backend::Cpu {
        cmd.args(["-ngl", "0"]);
    }
    let vision = m
        .path_of(FileKind::Vision, models_dir)
        .filter(|p| p.is_file());
    if let Some(v) = &vision {
        cmd.arg("--mmproj").arg(v);
    }
    if let Some(d) = engine.exe.parent() {
        cmd.current_dir(d);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    proc::prepare(&mut cmd);
    tracing::info!("loading {} with {context} tokens of context", m.id);
    let mut child = cmd
        .spawn()
        .context("The text engine could not be started. Reinstall it in Settings.")?;
    let tail: Tail = Default::default();
    watch(child.stdout.take().expect("piped"), tail.clone());
    watch(child.stderr.take().expect("piped"), tail.clone());

    let url = format!("http://127.0.0.1:{port}");
    let http = local_client();
    let began = Instant::now();
    loop {
        if let Some(st) = child.try_wait()? {
            tokio::time::sleep(Duration::from_millis(200)).await;
            tracing::error!(
                "engine stopped with {st} while loading {}: {}",
                m.id,
                tail.lock().iter().cloned().collect::<Vec<_>>().join("\n")
            );
            bail!("{} could not be loaded. {}", m.name, explain(&tail));
        }
        if let Ok(r) = http
            .get(format!("{url}/health"))
            .timeout(Duration::from_secs(3))
            .send()
            .await
        {
            if r.status().is_success() {
                break;
            }
        }
        if began.elapsed() > Duration::from_secs(600) {
            proc::kill_tree(&mut child).await;
            bail!(
                "{} took longer than ten minutes to load, so it was stopped.",
                m.name
            );
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    tracing::info!("loaded {} in {:.1}s", m.id, began.elapsed().as_secs_f32());
    Ok(Loaded {
        only: only.cloned(),
        model: m.id.clone(),
        name: m.name.clone(),
        context,
        url,
        key,
        vision: vision.is_some(),
        child: Mutex::new(child),
        tail,
    })
}

/// For the engines on this machine. Must not go through a system proxy.
pub fn local_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .build()
        .expect("http client")
}

fn explain(tail: &Tail) -> String {
    let text = tail
        .lock()
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| text.contains(w));
    if has(&[
        "out of memory",
        "outofdevicememory",
        "failed to allocate",
        "unable to allocate",
        "bad_alloc",
        "alloc_buffer",
    ]) {
        "It ran out of memory. Close other programs, lower the context size in Settings, or pick a smaller model.".into()
    } else if has(&[
        "unknown model architecture",
        "unsupported model architecture",
    ]) {
        "This engine version does not know this kind of model yet. Update the text engine in Settings.".into()
    } else if has(&[
        "invalid magic",
        "failed to read",
        "tensor data is not within",
        "corrupted",
    ]) {
        "The model file looks damaged. Delete it and download it again.".into()
    } else if has(&["vulkan", "vk::"]) && has(&["error", "exception"]) {
        "The graphics driver reported a problem. Update your graphics driver, or switch the engine type to CPU in Settings.".into()
    } else {
        "The engine stopped unexpectedly. The log in Settings has the details.".into()
    }
}
