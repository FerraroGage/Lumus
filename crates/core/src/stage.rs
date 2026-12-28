//! Holds the text models that are loaded: one, or one on each of two graphics cards, and a
//! small one for quick work beside them.
//! Requests share a model; putting a different one in its place waits for them to
//! finish, then swaps.

use crate::cards::Only;
use crate::catalog::{FileKind, Model};
use crate::engines::Installed;
use crate::proc;
use crate::settings::Backend;
use crate::speed::Start;
use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

pub(crate) type Tail = Arc<Mutex<VecDeque<String>>>;

const ASIDE: usize = 2;

/// Where a model goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    slot: usize,
    /// It needs all of the hardware, so nothing else may be loaded beside it.
    whole: bool,
    pub only: Option<Only>,
}

impl Place {
    pub fn whole(only: Option<Only>) -> Self {
        Self {
            slot: 0,
            whole: true,
            only,
        }
    }
    /// The main card is 0, the other is 1.
    pub fn card(slot: usize, only: Option<Only>) -> Self {
        Self {
            slot,
            whole: false,
            only,
        }
    }
    /// The small model that stays loaded whatever the others do.
    pub fn aside(only: Option<Only>) -> Self {
        Self {
            slot: ASIDE,
            whole: false,
            only,
        }
    }
    pub fn is_aside(&self) -> bool {
        self.slot == ASIDE
    }
    /// Whether two models here would use the same card.
    fn meets(&self, other: &Place) -> bool {
        match (&self.only, &other.only) {
            (Some(a), Some(b)) => a.1.split(',').any(|n| b.1.split(',').any(|m| m == n)),
            _ => true,
        }
    }
}

pub struct Loaded {
    place: Place,
    pub model: String,
    pub name: String,
    pub context: u32,
    pub url: String,
    pub key: String,
    pub vision: bool,
    /// How many requests it keeps apart. One means that everything goes through the same place.
    pub lanes: u32,
    /// How it was meant to start. It may have needed the plain way in the end.
    wanted: Start,
    plain: bool,
    /// None when it runs on another computer.
    child: Option<Mutex<Child>>,
    tail: Tail,
}

impl Loaded {
    /// A model that runs somewhere else and is reached through `url`.
    pub fn elsewhere(id: &str, i: &crate::remote::Info, url: String, key: String) -> Self {
        Self {
            place: Place::whole(None),
            model: id.into(),
            name: i.model.clone(),
            context: i.context,
            url,
            key,
            vision: i.vision,
            lanes: 1,
            wanted: Start::plain(),
            plain: false,
            child: None,
            tail: Default::default(),
        }
    }
    fn alive(&self) -> bool {
        let running = |c: &Mutex<Child>| matches!(c.lock().try_wait(), Ok(None));
        self.child.as_ref().is_none_or(running)
    }
    /// The quick way did not work, so it runs the plain way.
    pub fn fell_back(&self) -> bool {
        self.plain
    }
    /// Numbers of the graphics cards it is held to, the main one first.
    pub fn cards(&self) -> Option<&str> {
        self.place.only.as_ref().map(|o| o.1.as_str())
    }
    pub fn crash_reason(&self) -> Option<String> {
        if self.alive() {
            None
        } else {
            Some(explain(&self.tail))
        }
    }
}

type Guard = OwnedRwLockWriteGuard<Option<Loaded>>;

#[derive(Clone)]
struct Current {
    id: String,
    name: String,
    place: Place,
}

struct Slot {
    model: Arc<RwLock<Option<Loaded>>>,
    last_used: Mutex<Instant>,
    /// Only changes while the model is locked for writing.
    current: Mutex<Option<Current>>,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            model: Arc::new(RwLock::new(None)),
            last_used: Mutex::new(Instant::now()),
            current: Mutex::new(None),
        }
    }
}

impl Slot {
    fn whole(&self) -> bool {
        self.current.lock().as_ref().is_some_and(|c| c.place.whole)
    }
    fn touch(&self) {
        *self.last_used.lock() = Instant::now();
    }
    fn busy(&self) -> bool {
        self.model.clone().try_write_owned().is_err()
    }
    async fn write(&self) -> Guard {
        self.model.clone().write_owned().await
    }
    async fn stop(&self, model: &mut Option<Loaded>) {
        if let Some(l) = model.take() {
            if let Some(c) = l.child {
                proc::kill_tree(&mut c.into_inner()).await;
            }
        }
        *self.current.lock() = None;
    }
}

#[derive(Default)]
pub struct Stage {
    slots: [Slot; 3],
    loading: AtomicUsize,
}

pub type Lease = OwnedRwLockReadGuard<Option<Loaded>, Loaded>;

/// Holds a graphics card, or all of them, with no text model on it.
pub struct Cleared {
    _guards: (Guard, Option<Guard>, Option<Guard>),
}

struct Loading<'a>(&'a AtomicUsize);

impl Drop for Loading<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Stage {
    /// Ids and names of the loaded models.
    pub fn current(&self) -> Vec<(String, String)> {
        self.slots
            .iter()
            .filter_map(|s| {
                s.current
                    .lock()
                    .as_ref()
                    .map(|c| (c.id.clone(), c.name.clone()))
            })
            .collect()
    }

    /// A model is being read from the disk right now.
    pub fn is_loading(&self) -> bool {
        self.loading.load(Ordering::SeqCst) > 0
    }

    /// The best of several places for a model, given in order of preference: where it already
    /// is, an empty card, the card that was idle the longest, or else the first.
    pub fn choose(&self, model: Option<&str>, places: &[Place]) -> Option<Place> {
        let slot = |p: &Place| &self.slots[p.slot];
        let holds = |p: &&Place| {
            let c = slot(p).current.lock();
            c.as_ref()
                .is_some_and(|c| Some(c.id.as_str()) == model && c.place == **p)
        };
        if let Some(p) = places.iter().find(holds) {
            return Some(p.clone());
        }
        let free: Vec<&Place> = places.iter().filter(|p| !slot(p).busy()).collect();
        free.iter()
            .find(|p| slot(p).current.lock().is_none())
            .or_else(|| free.iter().min_by_key(|p| *slot(p).last_used.lock()))
            .copied()
            .or(places.first())
            .cloned()
    }

    /// Locks a place for changing it, together with everything that is in its way. Always locks
    /// the first slot before the second, so two callers cannot wait for each other.
    async fn hold(&self, p: &Place) -> (Guard, Option<Guard>) {
        let [first, second, aside] = &self.slots;
        if p.slot == ASIDE {
            return (aside.write().await, None);
        }
        if p.whole {
            let a = first.write().await;
            return (a, Some(second.write().await));
        }
        if p.slot == 0 {
            return (first.write().await, None);
        }
        loop {
            if first.whole() {
                let mut a = first.write().await;
                if first.whole() {
                    first.stop(&mut a).await;
                }
            }
            let b = second.write().await;
            // A model that takes everything also needs the second slot, so none can come now.
            if !first.whole() {
                return (b, None);
            }
        }
    }

    pub async fn acquire(
        &self,
        m: &Model,
        engine: &Installed,
        models_dir: &Path,
        context: u32,
        place: &Place,
        start: &Start,
        on_load: impl Fn(&str),
    ) -> Result<Lease> {
        let slot = &self.slots[place.slot];
        slot.touch();
        let context = if m.max_context > 0 {
            context.min(m.max_context)
        } else {
            context
        };
        let fits = |l: &Loaded| {
            l.model == m.id
                && l.context >= context
                && l.place == *place
                // One with more room than needed was started for something longer. It stays.
                && (l.wanted == *start || l.context > context)
                && l.alive()
        };
        let r = slot.model.clone().read_owned().await;
        if r.as_ref().is_some_and(fits) {
            return Ok(OwnedRwLockReadGuard::map(r, |s| {
                s.as_ref().expect("checked above")
            }));
        }
        drop(r);
        let (mut w, mut other) = self.hold(place).await;
        // Someone else may have loaded it while this call waited for the lock.
        if !w.as_ref().is_some_and(fits) {
            on_load(&m.name);
            slot.stop(&mut w).await;
            if let Some(o) = &mut other {
                self.slots[1].stop(o).await;
            }
            self.loading.fetch_add(1, Ordering::SeqCst);
            let _loading = Loading(&self.loading);
            let l = begin(m, engine, models_dir, context, place, start).await?;
            *slot.current.lock() = Some(Current {
                id: l.model.clone(),
                name: l.name.clone(),
                place: place.clone(),
            });
            *w = Some(l);
        }
        drop(other);
        slot.touch();
        Ok(OwnedRwLockReadGuard::map(w.downgrade(), |s| {
            s.as_ref().expect("just loaded")
        }))
    }

    /// Waits for running requests, then frees the place until the guard is dropped.
    pub async fn clear(&self, p: &Place) -> Cleared {
        let (mut a, mut b) = self.hold(p).await;
        self.slots[p.slot].stop(&mut a).await;
        if let Some(b) = &mut b {
            self.slots[1].stop(b).await;
        }
        let small = &self.slots[ASIDE];
        let meets = |c: &Current| p.slot != ASIDE && c.place.meets(p);
        let mut c = None;
        if small.current.lock().as_ref().is_some_and(meets) {
            let mut g = small.write().await;
            small.stop(&mut g).await;
            c = Some(g);
        }
        Cleared { _guards: (a, b, c) }
    }

    /// Whether this model is loaded, wherever that is.
    pub fn has(&self, id: &str) -> bool {
        self.slots
            .iter()
            .any(|s| s.current.lock().as_ref().is_some_and(|c| c.id == id))
    }

    /// Whether anything was used a short while ago or is at work right now.
    pub fn recent(&self, within: Duration) -> bool {
        self.slots.iter().any(|s| {
            s.current.lock().is_some() && (s.last_used.lock().elapsed() < within || s.busy())
        })
    }

    /// The same for everything except this model.
    pub fn others_recent(&self, id: &str) -> bool {
        self.slots.iter().any(|s| {
            let other = s.current.lock().as_ref().is_some_and(|c| c.id != id);
            other && (s.last_used.lock().elapsed() < Duration::from_secs(180) || s.busy())
        })
    }

    /// Takes the small model away, for a big one that needs all of the room.
    pub async fn drop_aside(&self) {
        let s = &self.slots[ASIDE];
        if s.current.lock().is_some() {
            let mut g = s.write().await;
            s.stop(&mut g).await;
        }
    }

    pub async fn unload(&self) {
        drop(self.clear(&Place::whole(None)).await);
    }

    /// Frees the memory after a while without use. Never interrupts a request.
    pub async fn unload_if_idle(&self, after: Duration) -> bool {
        let mut any = false;
        for s in &self.slots {
            if s.last_used.lock().elapsed() < after || s.current.lock().is_none() {
                continue;
            }
            let Ok(mut g) = s.model.clone().try_write_owned() else {
                s.touch();
                continue;
            };
            s.stop(&mut g).await;
            any = true;
        }
        any
    }
}

pub(crate) fn free_port() -> Result<u16> {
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

/// Starts a model the quick way. One that does not run like that still runs the plain way.
async fn begin(
    m: &Model,
    engine: &Installed,
    models_dir: &Path,
    context: u32,
    place: &Place,
    how: &Start,
) -> Result<Loaded> {
    let plain = Start::plain();
    match run(m, engine, models_dir, context, place, how).await {
        Ok(l) => Ok(l),
        Err(e) if *how == plain => Err(e),
        Err(e) => {
            tracing::warn!("{} did not start with {:?}: {e:#}", m.id, how.args);
            let mut l = run(m, engine, models_dir, context, place, &plain).await?;
            // Or the next message would try all of it again.
            l.wanted = how.clone();
            l.plain = true;
            Ok(l)
        }
    }
}

async fn run(
    m: &Model,
    engine: &Installed,
    models_dir: &Path,
    context: u32,
    place: &Place,
    how: &Start,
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
        "--jinja",
        "--no-webui",
        "--alias",
        &m.id,
    ]);
    cmd.args(&how.args);
    // The key goes through the environment so it does not show in the process list.
    cmd.env("LLAMA_API_KEY", &key);
    if let Some((var, cards)) = &place.only {
        cmd.env(var, cards);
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
    tracing::info!(
        "loading {} with {context} tokens of context on {:?}: {}",
        m.id,
        place.only,
        how.args.join(" ")
    );
    let (child, tail, url) = boot(cmd, m, port).await?;
    Ok(Loaded {
        place: place.clone(),
        model: m.id.clone(),
        name: m.name.clone(),
        context,
        url,
        key,
        vision: vision.is_some(),
        lanes: how.lanes,
        wanted: how.clone(),
        plain: false,
        child: Some(Mutex::new(child)),
        tail,
    })
}

/// Starts the engine and waits until it has read the model.
pub(crate) async fn boot(mut cmd: Command, m: &Model, port: u16) -> Result<(Child, Tail, String)> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    proc::prepare(&mut cmd);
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
    Ok((child, tail, url))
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
