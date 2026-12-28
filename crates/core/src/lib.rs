pub mod cards;
pub mod catalog;
pub mod claude;
pub mod compare;
pub mod conductor;
pub mod connect;
pub mod downloads;
mod embed;
pub mod documents;
pub mod engines;
pub mod finds;
pub mod gateway;
pub mod gguf;
pub mod hardware;
pub mod images;
pub mod live;
pub mod llm;
pub mod mcp;
pub mod memory;
pub mod ollama;
pub mod pair;
pub mod paths;
pub mod phones;
pub mod proc;
pub mod remote;
pub mod secrets;
pub mod services;
pub mod shelf;
pub mod settings;
pub mod sounds;
pub mod speech;
pub mod speed;
pub mod stage;
pub mod store;
pub mod team;
pub mod tools;
pub mod tune;
pub mod update;
pub mod warm;

use anyhow::{bail, Context, Result};
use catalog::{Catalog, FileKind, Fit, ImageDefaults, Model, ModelFile, Role};
use downloads::{Meter, Progress, Status};
use engines::{Engine, Installed};
use hardware::Hardware;
use images::ImageRequest;
use parking_lot::{Mutex, RwLock};
use paths::Paths;
use serde::{Deserialize, Serialize};
use settings::{new_id, Cards, Settings};
use speech::SpeechRequest;
use stage::{Lease, Place, Stage};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use store::{now, Chat, ImageInfo, Message, Part, Plan};
use tokio::sync::{oneshot, Notify, OnceCell};
pub use tokio_util::sync::CancellationToken;

/// What a chat is busy with, for the picture beside the words.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Doing {
    Load,
    Read,
    Think,
    Write,
    Plan,
    Draw,
    Film,
    Speak,
    Browse,
    Connect,
    Run,
    Download,
    Wait,
}

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    Message {
        chat: String,
        message: Message,
    },
    Part {
        chat: String,
        message: String,
        index: usize,
        part: Part,
    },
    Delta {
        chat: String,
        message: String,
        index: usize,
        text: String,
    },
    TurnDone {
        chat: String,
        message: Message,
        project: Option<PathBuf>,
    },
    Status {
        chat: String,
        doing: Doing,
        text: String,
    },
    Project {
        chat: String,
        path: PathBuf,
    },
    Files {
        chat: String,
    },
    Drawing {
        chat: Option<String>,
        step: u32,
        steps: u32,
    },
    Drawn {
        image: ImageInfo,
    },
    Downloads {
        items: Vec<Progress>,
    },
    /// Something about models, engines or settings changed; the UI reloads its overview.
    Changed,
    /// The app carried on with a chat by itself, after a download.
    Resumed {
        chat: Chat,
    },
    Updating {
        done: u64,
        total: u64,
    },
    Tuning {
        now: Tuning,
    },
    /// A new version is downloaded and will be installed when the app closes.
    UpdateReady {
        update: update::Update,
    },
    /// For the window of live mode.
    Live {
        what: live::Now,
    },
}

/// How far the search for the quickest way to run a model has come.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tuning {
    pub model: String,
    /// Tries that are finished, and about how many there will be.
    pub done: usize,
    pub of: usize,
    pub text: String,
    pub first: Option<speed::Pace>,
    pub best: Option<speed::Pace>,
    #[serde(skip)]
    pub cancel: CancellationToken,
}

/// Who should answer, when the user picked instead of leaving it to the chat model.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Route {
    Team,
    Connect,
    /// Several models answer the same question.
    Compare,
    #[serde(untagged)]
    One(Role),
}

impl From<Role> for Route {
    fn from(r: Role) -> Self {
        Route::One(r)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Allow,
    Always,
    Deny,
}

struct Job {
    p: Progress,
    cancel: CancellationToken,
}

type Sink = Box<dyn Fn(Event) + Send + Sync>;

pub struct Core {
    pub paths: Paths,
    pub hw: RwLock<Arc<Hardware>>,
    /// The line above is from last time and still has to be checked.
    hw_old: AtomicBool,
    /// For the internet.
    pub http: reqwest::Client,
    /// For the engines on this machine.
    pub local: reqwest::Client,
    pub stage: Stage,
    /// Cards as the engine counts them, asked once for each kind of engine.
    cards: tokio::sync::Mutex<Option<(settings::Backend, Vec<cards::Card>)>>,
    /// Models that would not load on several cards but do on one.
    no_split: Mutex<HashSet<String>>,
    warm: warm::Warm,
    warm_wake: Notify,
    gateway_moved: Notify,
    ollama_moved: Notify,
    embedder: embed::Embedder,
    painting: tokio::sync::Mutex<()>,
    /// Held while a model is loaded ahead of a message.
    readying: tokio::sync::Mutex<()>,
    /// Ends the reading ahead as soon as a real message comes.
    ready_stop: Mutex<CancellationToken>,
    /// What was measured for each model.
    tunes: RwLock<speed::Tunes>,
    /// Set while a model is being measured.
    tuning: Mutex<Option<Tuning>>,
    /// Held while the list of remembered facts changes.
    remembering: Mutex<()>,
    shelf_seen: Mutex<shelf::Seen>,
    /// True once the cards were timed since the app started.
    timing: tokio::sync::Mutex<bool>,
    settings: RwLock<Settings>,
    catalog: RwLock<Catalog>,
    sink: Sink,
    jobs: Mutex<Vec<Job>>,
    wake: Notify,
    waiting: Mutex<HashMap<String, oneshot::Sender<Decision>>>,
    asking: Mutex<HashMap<String, oneshot::Sender<Vec<String>>>>,
    /// "Always" answers. They last until the app closes, per chat.
    grants: Mutex<HashSet<(String, String)>>,
    turns: Mutex<HashMap<String, CancellationToken>>,
    preview: OnceCell<gateway::Preview>,
    /// Pictures, videos and recordings other programs asked for.
    pub desk: mcp::Desk,
    installing: tokio::sync::Mutex<()>,
    vault: Arc<secrets::Vault>,
    remote: RwLock<Option<remote::Remote>>,
    relay: OnceCell<remote::Relay>,
    cloud_relay: OnceCell<remote::Relay>,
    rest: services::Rest,
    /// How long to keep trying when a remote GPU stops answering. Tunnels drop out for a moment.
    pub remote_patience: Mutex<Duration>,
    /// Connectors whose sign-in no longer works.
    stale: Mutex<HashSet<String>>,
    renewing: Arc<tokio::sync::Mutex<()>>,
    browser: tokio::sync::Mutex<Option<connect::browser::Browser>>,
    /// How long a sign-in page may stay open.
    pub sign_in_wait: Mutex<Duration>,
    /// Set while the search for new models runs.
    finding: Mutex<Option<CancellationToken>>,
    pub staged_update: Mutex<Option<std::path::PathBuf>>,
    pub gateway_error: Mutex<Option<String>>,
    pub ollama_error: Mutex<Option<String>>,
    pub live: live::Live,
    door: phones::Door,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelView {
    #[serde(flatten)]
    pub model: Model,
    pub size: u64,
    pub need_mb: u64,
    pub fit: Fit,
    pub installed: bool,
    /// The engine cannot run this kind of model yet.
    pub waits: bool,
    /// It can guess several words ahead.
    pub ahead: bool,
    /// What was measured on this PC.
    pub tuned: Option<speed::Tuned>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub version: String,
    pub hardware: Hardware,
    pub settings: Settings,
    pub models: Vec<ModelView>,
    pub engines: Vec<Installed>,
    pub downloads: Vec<Progress>,
    pub loaded: Option<String>,
    /// Models that were read into memory ahead of time.
    pub ready: Vec<String>,
    /// The graphics card of another computer, when one is connected.
    pub remote: Option<remote::RemoteView>,
    pub in_use: catalog::Starter,
    pub starter: catalog::Starter,
    pub starter_uncensored: catalog::Starter,
    pub free_space: Option<u64>,
    pub can_see: bool,
    pub finds: finds::Finds,
    pub finding: bool,
    pub tuning: Option<Tuning>,
    /// The small and the big model that share the work now.
    pub pair: Option<pair::PairView>,
    pub memories: Vec<memory::Fact>,
    /// AI services on the internet, joined or not.
    pub services: Vec<services::ServiceView>,
    pub connectors: Vec<connect::ConnectorView>,
    pub browsers: Vec<connect::browser::Found>,
    /// The built-in system prompts, to show and to go back to.
    pub chat_prompt: &'static str,
    pub code_prompt: &'static str,
    pub data_dir: PathBuf,
    pub gateway_error: Option<String>,
    pub ollama_error: Option<String>,
    /// Where other devices reach this PC, when they may.
    pub network_address: Option<String>,
    pub phone: phones::PhoneView,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubPick {
    pub repo: String,
    pub path: String,
    pub size: u64,
    #[serde(default)]
    pub more: Vec<downloads::HubPart>,
    pub vision: Option<downloads::HubPart>,
    pub role: Role,
}

/// Gives each own model a name other programs can use, and keeps those they already know.
fn name_own(all: &mut [settings::OwnModel]) {
    for i in 0..all.len() {
        let name = all[i].name.trim().to_string();
        all[i].name = if name.is_empty() {
            "My model".into()
        } else {
            name
        };
        if !all[i].id.is_empty() {
            continue;
        }
        let mut id = String::new();
        for c in all[i].name.to_lowercase().chars() {
            if c.is_ascii_alphanumeric() {
                id.push(c);
            } else if !id.is_empty() && !id.ends_with('-') {
                id.push('-');
            }
        }
        let id = format!("my-{}", id.trim_end_matches('-'));
        let id = id.trim_end_matches('-').to_string();
        let free = |x: &str| !all.iter().any(|m| m.id == x);
        let new = std::iter::once(id.clone())
            .chain((2..).map(|n| format!("{id}-{n}")))
            .find(|x| free(x))
            .expect("numbers do not run out");
        all[i].id = new;
    }
}

impl Core {
    pub fn new(root: PathBuf, sink: impl Fn(Event) + Send + Sync + 'static) -> Result<Arc<Self>> {
        let paths = Paths::new(root.clone())
            .with_context(|| format!("Could not create the data folder {}", root.display()))?;
        let settings = Settings::load(&paths);
        settings.save(&paths)?;
        // Two libraries bring their own encryption unless one is chosen here.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let vault = secrets::Vault::open(paths.secrets());
        std::fs::create_dir_all(&settings.models_dir).ok();
        gguf::keep_in(paths.root.join("models-seen.json"));
        // Asking the graphics driver can take seconds, so the window opens with what was
        // found last time. `start` looks again.
        let (hw, known) = match Hardware::remembered(&paths) {
            Some(h) => (h, true),
            None => {
                let h = Hardware::detect();
                h.remember(&paths);
                (h, false)
            }
        };
        Ok(Arc::new(Self {
            hw: RwLock::new(Arc::new(hw)),
            hw_old: AtomicBool::new(known),
            http: downloads::client(),
            local: stage::local_client(),
            stage: Stage::default(),
            cards: Default::default(),
            no_split: Default::default(),
            warm: Default::default(),
            warm_wake: Notify::new(),
            gateway_moved: Notify::new(),
            ollama_moved: Notify::new(),
            embedder: Default::default(),
            painting: Default::default(),
            readying: Default::default(),
            ready_stop: Default::default(),
            tunes: RwLock::new(tune::load(&paths)),
            tuning: Default::default(),
            remembering: Default::default(),
            shelf_seen: Default::default(),
            timing: Default::default(),
            catalog: RwLock::new(Catalog::load(&paths)),
            settings: RwLock::new(settings),
            sink: Box::new(sink),
            jobs: Default::default(),
            wake: Notify::new(),
            waiting: Default::default(),
            asking: Default::default(),
            grants: Default::default(),
            turns: Default::default(),
            preview: OnceCell::new(),
            desk: Default::default(),
            installing: Default::default(),
            vault: Arc::new(vault),
            remote: Default::default(),
            relay: OnceCell::new(),
            cloud_relay: OnceCell::new(),
            rest: Default::default(),
            remote_patience: Mutex::new(Duration::from_secs(45)),
            stale: Default::default(),
            renewing: Default::default(),
            browser: Default::default(),
            sign_in_wait: Mutex::new(Duration::from_secs(300)),
            finding: Default::default(),
            staged_update: Default::default(),
            gateway_error: Default::default(),
            ollama_error: Default::default(),
            live: Default::default(),
            door: Default::default(),
            paths,
        }))
    }

    /// Background work: the download queue, the gateway and freeing idle memory.
    pub fn start(self: &Arc<Self>) {
        if self.hw_old.swap(false, Ordering::Relaxed) {
            let c = self.clone();
            tokio::task::spawn_blocking(move || c.look_at_the_pc());
        }
        self.find_unfinished();
        let c = self.clone();
        tokio::spawn(async move { c.work_downloads().await });
        let c = self.clone();
        tokio::spawn(async move {
            loop {
                // Moves to a new port as soon as it is changed in Settings.
                tokio::select! {
                    _ = gateway::run(c.clone()) => c.gateway_moved.notified().await,
                    _ = c.gateway_moved.notified() => {}
                }
            }
        });
        let c = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = ollama::run(c.clone()) => c.ollama_moved.notified().await,
                    _ = c.ollama_moved.notified() => {}
                }
            }
        });
        tokio::spawn(self.clone().mind_the_door());
        tokio::spawn(self.clone().keep_warm());
        tokio::spawn(self.clone().watch_remote());
        let c = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                c.embedder.stop_if_idle().await;
                let m = c.settings().idle_minutes;
                if m > 0
                    && c.stage
                        .unload_if_idle(Duration::from_secs(m as u64 * 60))
                        .await
                {
                    c.emit(Event::Changed);
                }
            }
        });
    }

    pub fn emit(&self, e: Event) {
        (self.sink)(e)
    }

    pub fn status(&self, chat: &str, doing: Doing, text: &str) {
        self.emit(Event::Status {
            chat: chat.into(),
            doing,
            text: text.into(),
        });
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().clone()
    }

    pub async fn set_settings(&self, mut s: Settings) -> Result<()> {
        let old = self.settings();
        anyhow::ensure!(s.gateway_port >= 1024, "The port must be 1024 or higher");
        s.context = s.context.clamp(4096, 262_144);
        s.claude_context = s.claude_context.clamp(16_384, 262_144);
        s.gateway_token = old.gateway_token.clone();
        s.remote_url = old.remote_url.clone();
        // A box left with the built-in text keeps following it when an update improves it.
        for (own, built_in) in [
            (&mut s.chat_prompt, conductor::CHAT_PROMPT),
            (&mut s.code_prompt, conductor::CODE_PROMPT),
        ] {
            if own.trim() == built_in.trim() {
                own.clear();
            }
        }
        s.hf_token = s.hf_token.trim().to_string();
        s.look.size = s.look.size.clamp(80, 150);
        s.ready_gb = s.ready_gb.min(256);
        s.shortcuts.retain(|c| !c.name.trim().is_empty() && !c.text.trim().is_empty());
        name_own(&mut s.own_models);
        if !s.own_models.iter().any(|m| Some(&m.id) == s.own.as_ref()) {
            s.own = None;
        }
        std::fs::create_dir_all(&s.models_dir)
            .with_context(|| format!("Could not use the folder {}", s.models_dir.display()))?;
        s.save(&self.paths)?;
        let backend_changed = old.backend != s.backend;
        let cards_changed = old.cards != s.cards || old.main_card != s.main_card;
        let port_changed = old.gateway_port != s.gateway_port || old.network != s.network;
        let ollama_changed = old.ollama != s.ollama;
        let door_changed = old.phone != s.phone;
        let live_ended = old.live.on && !s.live.on;
        *self.settings.write() = s;
        if live_ended {
            self.live_close();
            self.live.stop_helpers().await;
        }
        self.warm_wake.notify_one();
        if port_changed {
            self.gateway_moved.notify_one();
        }
        if door_changed {
            self.door.moved.notify_waiters();
        }
        if ollama_changed {
            self.ollama_moved.notify_one();
        }
        if cards_changed || backend_changed {
            self.no_split.lock().clear();
        }
        if cards_changed {
            // A model that is answering finishes first and moves with the next message.
            self.stage.unload_if_idle(Duration::ZERO).await;
        }
        if backend_changed {
            for e in Engine::ALL {
                if engines::installed(&self.paths, e).is_some() {
                    self.enqueue_engine(e);
                }
            }
        }
        self.emit(Event::Changed);
        Ok(())
    }

    pub fn new_key(&self) -> Result<()> {
        let mut s = self.settings.write();
        s.gateway_token = settings::new_token();
        s.save(&self.paths)?;
        drop(s);
        self.emit(Event::Changed);
        Ok(())
    }

    /// The gateway had to take another port than the one that was set.
    fn moved_to_port(&self, port: u16) {
        let mut s = self.settings.write();
        s.gateway_port = port;
        if let Err(e) = s.save(&self.paths) {
            tracing::warn!("could not save the new port: {e:#}");
        }
    }

    // ---- models ----

    pub fn models(&self) -> Vec<Model> {
        self.catalog.read().models.clone()
    }

    pub fn ready_models(&self) -> Vec<Model> {
        let dir = self.settings().models_dir;
        let c = self.catalog.read();
        c.models
            .iter()
            .filter(|m| m.installed(&dir))
            .cloned()
            .chain(self.remote_model())
            .chain(self.cloud_models())
            .chain(self.cloud_voices())
            .collect()
    }

    pub fn installed_model(&self, id: &str) -> Result<Model> {
        if id == remote::ID {
            return self
                .remote_model()
                .context("The remote GPU is not connected");
        }
        if services::is_cloud(id) {
            return self
                .cloud_model(id)
                .or_else(|| self.cloud_voices().into_iter().find(|m| m.id == id))
                .context("This service is not connected any more. Add it on the Connectors page.");
        }
        let dir = self.settings().models_dir;
        self.catalog
            .read()
            .get(id)
            .filter(|m| m.installed(&dir))
            .cloned()
            .context("This model is not installed")
    }

    /// The user's choice for a job if it is installed, otherwise the best installed stand-in.
    pub fn pick(&self, role: Role) -> Result<Model> {
        if let Some(m) = self.remote_model().filter(|_| role.is_text()) {
            return Ok(m);
        }
        let s = self.settings();
        let picked = match role {
            Role::Chat => &s.conductor,
            Role::Code => &s.coder,
            Role::Speech => &s.speech,
            _ => &None,
        };
        // A service, when that is what the user picked.
        let service = match picked.as_deref().filter(|id| services::is_cloud(id)) {
            Some(id) => self.installed_model(id).ok(),
            None if role.is_text() => self.cloud_for(services::Use::All),
            None => None,
        };
        if let Some(m) = service.filter(|_| role != Role::Chat || s.own.is_none() || self.own().is_none_or(|m| m.base.is_none())) {
            return Ok(m);
        }
        self.pick_here(role)
    }

    /// The same without anything that is on the internet.
    pub(crate) fn pick_here(&self, role: Role) -> Result<Model> {
        let s = self.settings();
        let hw = self.hw();
        let c = self.catalog.read();
        let ready: Vec<&Model> = c
            .models
            .iter()
            .filter(|m| m.installed(&s.models_dir))
            .collect();
        let own = s
            .own_models
            .iter()
            .find(|m| Some(&m.id) == s.own.as_ref())
            .and_then(|m| m.base.clone())
            .filter(|b| ready.iter().any(|m| m.id == *b));
        let want = match role {
            Role::Chat if own.is_some() => &own,
            Role::Chat => &s.conductor,
            Role::Code => &s.coder,
            Role::Image => &s.image,
            Role::Video => &s.video,
            Role::Speech => &s.speech,
            Role::Listen | Role::Embed => &None,
        };
        // Any text model can chat and code; the others do one job each.
        let suits = |m: &Model| m.has(role) || (role.is_text() && m.is_text());
        let hit = want
            .as_ref()
            .and_then(|id| ready.iter().find(|m| &m.id == id && suits(m)))
            .or_else(|| {
                ready
                    .iter()
                    .find(|m| m.has(role) && m.fit(&hw) == Fit::Great)
            })
            .or_else(|| ready.iter().find(|m| m.has(role)))
            .or_else(|| ready.iter().find(|m| suits(m)));
        hit.map(|m| (*m).clone()).with_context(|| {
            let what = role.word();
            let jobs = self.jobs.lock();
            let coming = jobs.iter().find(|j| {
                j.p.status != Status::Done && c.get(&j.p.id).is_some_and(|m| m.has(role))
            });
            match coming {
                Some(j) if matches!(j.p.status, Status::Paused | Status::Failed) => format!(
                    "The download of {} has not finished. Resume it on the Models page.",
                    j.p.name
                ),
                Some(j) => format!(
                    "{} is still downloading. Try again when it is done.",
                    j.p.name
                ),
                None => format!("No {what} model is installed yet. Get one on the Models page."),
            }
        })
    }

    pub async fn load(
        self: &Arc<Self>,
        role: Role,
        id: Option<&str>,
        chat: Option<&str>,
    ) -> Result<Lease> {
        let ctx = self.settings().context;
        self.load_with(role, id, chat, ctx).await
    }

    pub async fn load_with(
        self: &Arc<Self>,
        role: Role,
        id: Option<&str>,
        chat: Option<&str>,
        ctx: u32,
    ) -> Result<Lease> {
        let m = match id {
            Some(id) => self.installed_model(id)?,
            None => self.pick(role)?,
        };
        if m.id == remote::ID {
            return self.lease_remote().await;
        }
        if services::is_cloud(&m.id) {
            return self.lease_cloud(&m).await;
        }
        let e = self.need_engine(Engine::Text, chat).await?;
        let s = self.settings();
        let second = role == Role::Code;
        let (mut place, room) = self.seat_for(&e, &m, second, ctx, chat).await;
        let start = self.start_for(&e, &m, &place, room.clone()).await;
        if !place.is_aside() && room.card_mb.is_some() && room.spare() < 0 && !self.stage.has(&m.id) {
            // Too big for what is left. Without the small one more of it runs on the card.
            self.stage.drop_aside().await;
        }
        let new = AtomicBool::new(false);
        let load = async |place: &Place| {
            self.stage
                .acquire(&m, &e, &s.models_dir, ctx, place, &start, |name| {
                    new.store(true, Ordering::Relaxed);
                    if let Some(c) = chat {
                        self.status(c, Doing::Load, &format!("Loading {name}"));
                    }
                })
                .await
        };
        let mut r = load(&place).await;
        if let (Err(first), Some(main)) = (&r, Self::main_alone(&place)) {
            tracing::warn!("{} did not load on several cards: {first:#}", m.id);
            place = main;
            let again = load(&place).await;
            // Only blame the second card when the model does run without it.
            if again.is_ok() {
                self.no_split.lock().insert(m.id.clone());
                r = again;
            }
        }
        let l = r?;
        if new.into_inner() {
            self.warm.mark(&m.id);
            self.warm_wake.notify_one();
        }
        self.emit(Event::Changed);
        Ok(l)
    }

    /// The place for a text model and how much room it has there.
    async fn seat_for(
        &self,
        e: &Installed,
        m: &Model,
        second: bool,
        ctx: u32,
        chat: Option<&str>,
    ) -> (Place, speed::Room) {
        let need_mb = self.need_mb(m, ctx);
        let room = |card_mb| speed::Room {
            card_mb,
            need_mb,
            ram_mb: self.pc().ram_mb,
            moe: m.moe,
        };
        let aside = self.aside(e).await;
        if let Some(a) = aside.as_ref().filter(|a| a.model == m.id && ctx <= self.settings().context) {
            // Room for guessing ahead, but not for more than that.
            return (a.place.clone(), room(Some(need_mb + 1200)));
        }
        let (place, mb) = self.place_for(e, m, second, ctx, chat).await;
        if e.backend == settings::Backend::Cpu {
            return (place, room(None));
        }
        let mb = match mb {
            Some(mb) => mb,
            None => {
                let list = self.cards_of(e).await;
                let all = if list.is_empty() {
                    self.pc().vram_mb()
                } else {
                    list.iter().map(|c| c.mb).sum()
                };
                all.saturating_sub(aside.map_or(0, |a| a.mb))
            }
        };
        (place, room((mb > 0).then_some(mb)))
    }

    /// What is inside this PC, whatever the settings say about using it.
    pub fn pc(&self) -> Arc<Hardware> {
        self.hw.read().clone()
    }

    fn look_at_the_pc(&self) {
        let now = Hardware::detect();
        if *self.pc() == now {
            return;
        }
        tracing::info!("this PC changed since last time: {now:?}");
        now.remember(&self.paths);
        *self.hw.write() = Arc::new(now);
        self.emit(Event::Changed);
    }

    /// The PC as models see it with the current settings.
    pub fn hw(&self) -> hardware::Hardware {
        let s = self.settings();
        let hw = (*self.pc()).clone().with_main(s.main_card.as_deref());
        match s.cards {
            Cards::Share => hw.shared(),
            Cards::Apart => hw.apart(),
            Cards::One => hw,
        }
    }

    /// The graphics cards as this engine counts them, the main one first. Empty when there is
    /// nothing to choose.
    async fn cards_of(&self, e: &Installed) -> Vec<cards::Card> {
        if self.pc().cards().count() < 2 {
            return vec![];
        }
        // Only the text engine can list the cards; both count them the same way.
        let Some(text) = engines::installed(&self.paths, Engine::Text) else {
            return vec![];
        };
        if text.backend != e.backend {
            return vec![];
        }
        let mut known = self.cards.lock().await;
        if known.as_ref().is_none_or(|k| k.0 != text.backend) {
            let found = cards::find(&text, self.pc().gpus.len() + 2).await;
            if found.is_empty() {
                return found;
            }
            *known = Some((text.backend, found));
        }
        let mut list = known.as_ref().map(|k| k.1.clone()).unwrap_or_default();
        drop(known);
        let main = self.settings().main_card;
        cards::main_first(&mut list, &self.pc().gpus, main.as_deref());
        list
    }

    /// Where a model should run, and the memory of the card if it is held to one. `second` asks
    /// for the second card when both are free.
    async fn place_for(
        &self,
        e: &Installed,
        m: &Model,
        second: bool,
        ctx: u32,
        chat: Option<&str>,
    ) -> (Place, Option<u64>) {
        let full = self.cards_of(e).await;
        let how = self.settings().cards;
        if full.is_empty() {
            return (Place::whole(None), None);
        }
        // The small model keeps its room on one of the cards. Pictures send it away.
        let taken = match m.is_text() {
            true => self.aside(e).await.filter(|a| a.model != m.id),
            false => None,
        };
        let less = |mut l: Vec<cards::Card>| {
            for c in &mut l {
                if let Some(a) = taken.as_ref().filter(|a| a.card == Some(c.number)) {
                    c.mb = c.mb.saturating_sub(a.mb);
                }
            }
            l
        };
        let list = less(full.clone());
        let main = (Place::whole(cards::only(&list[..1])), Some(list[0].mb));
        if list.len() < 2 || how == Cards::One {
            return main;
        }
        if how == Cards::Apart {
            let card = |n: usize| Place::card(n, cards::only(&list[n..=n]));
            let mut order = [0, 1];
            if second {
                order.reverse();
            }
            let mut fit: Vec<usize> = order
                .into_iter()
                .filter(|n| m.need_mb() <= list[*n].mb)
                .collect();
            if fit.is_empty() && !m.is_text() {
                // Pictures cannot be spread. The rest waits in system memory on the bigger card.
                fit.extend(order.into_iter().max_by_key(|n| list[*n].mb));
            }
            let places: Vec<Place> = fit.iter().map(|n| card(*n)).collect();
            if let Some(p) = self.stage.choose(Some(&m.id), &places) {
                let mb = fit.iter().find(|n| card(**n) == p).map(|n| list[*n].mb);
                return (p, mb);
            }
        }
        if !m.is_text() || self.no_split.lock().contains(&m.id) {
            return main;
        }
        // Splitting a model over cards costs more than half the speed, so one that has room on a
        // single card stays there. The usual allowance covers about 32,000 tokens.
        let need = self.need_mb(m, ctx);
        if how == Cards::Share {
            if self.settings().main_card.is_some() && cards::roomy(&list[..1], &[], need).is_some()
            {
                return main;
            }
            // In a fixed order, because the speeds are remembered with it.
            let mut fixed = full.clone();
            fixed.sort_by_key(|c| (std::cmp::Reverse(c.mb), c.number));
            let left = less(fixed.clone());
            if cards::roomy(&left, &[], need).is_some() {
                let speeds = self.card_speeds(e, &fixed, m, chat).await;
                if let Some(c) = cards::roomy(&left, &speeds, need) {
                    return (
                        Place::whole(cards::only(std::slice::from_ref(c))),
                        Some(c.mb),
                    );
                }
            }
        }
        (Place::whole(cards::only(&list)), None)
    }

    /// The main card on its own, for when a model did not load on several.
    fn main_alone(tried: &Place) -> Option<Place> {
        let (var, cards) = tried.only.as_ref()?;
        let (main, _) = cards.split_once(',')?;
        Some(Place::whole(Some((var, main.to_string()))))
    }

    // ---- a graphics card somewhere else ----

    pub(crate) fn remote_state(&self) -> Option<remote::Remote> {
        self.remote.read().clone()
    }

    pub(crate) fn remote_up(&self) -> bool {
        self.remote.read().as_ref().is_some_and(|r| r.up)
    }

    /// A picture or video is being made.
    pub(crate) fn drawing(&self) -> bool {
        self.painting.try_lock().is_err()
    }

    fn remote_model(&self) -> Option<Model> {
        let r = self.remote.read();
        r.as_ref().filter(|r| r.up).map(|r| remote::model(&r.info))
    }

    /// Checks the link before it is kept.
    pub async fn connect_remote(&self, link: &str) -> Result<remote::Info> {
        let (url, key) = remote::parse(link)?;
        let info = remote::ask_info(self, &url, &key).await?;
        self.vault.set(remote::SECRET, Some(&key))?;
        self.keep_remote_url(Some(url.clone()))?;
        *self.remote.write() = Some(remote::Remote {
            url,
            key,
            info: info.clone(),
            up: true,
        });
        // The card in this PC is not needed for text now.
        self.stage.unload_if_idle(Duration::ZERO).await;
        self.emit(Event::Changed);
        Ok(info)
    }

    /// Turns the borrowed card off and forgets it.
    pub async fn stop_remote(&self) -> Result<()> {
        if let Some(r) = self.remote_state() {
            remote::stop(self, &r).await?;
        }
        self.disconnect_remote()
    }

    pub fn disconnect_remote(&self) -> Result<()> {
        *self.remote.write() = None;
        self.vault.set(remote::SECRET, None)?;
        self.keep_remote_url(None)?;
        self.emit(Event::Changed);
        Ok(())
    }

    fn keep_remote_url(&self, url: Option<String>) -> Result<()> {
        let mut s = self.settings.write();
        s.remote_url = url;
        s.save(&self.paths)
    }

    pub(crate) fn remote_lost(&self, url: &str) {
        let mut r = self.remote.write();
        let Some(r) = r.as_mut().filter(|r| r.url == url && r.up) else {
            return;
        };
        r.up = false;
        tracing::warn!("the remote GPU does not answer");
        self.emit(Event::Changed);
    }

    async fn lease_remote(self: &Arc<Self>) -> Result<Lease> {
        let r = self
            .remote_state()
            .context("The remote GPU was disconnected")?;
        let relay = self.relay.get_or_try_init(|| remote::relay(self)).await?;
        let l = stage::Loaded::elsewhere(remote::ID, &r.info, relay.url.clone(), relay.key.clone());
        let slot = Arc::new(tokio::sync::RwLock::new(Some(l)));
        Ok(tokio::sync::OwnedRwLockReadGuard::map(
            slot.read_owned().await,
            |s| s.as_ref().expect("just made"),
        ))
    }

    /// Comes back to a computer from last time, and notices when it leaves or returns.
    async fn watch_remote(self: Arc<Self>) {
        let mut missed = 0;
        loop {
            let known = self.remote_state().or_else(|| {
                let url = self.settings().remote_url?;
                let key = self.vault.get(remote::SECRET)?;
                Some(remote::Remote {
                    url,
                    key,
                    info: remote::Info {
                        model: "Remote GPU".into(),
                        context: 0,
                        vision: false,
                        gpu: None,
                        idle: 0.0,
                    },
                    up: false,
                })
            });
            if let Some(mut now) = known {
                match remote::ask_info(&self, &now.url, &now.key).await {
                    Ok(i) => {
                        missed = 0;
                        (now.info, now.up) = (i, true);
                    }
                    Err(_) => {
                        missed += 1;
                        now.up &= missed < 2;
                    }
                }
                let mut r = self.remote.write();
                let same = r.as_ref().is_none_or(|r| r.url == now.url);
                let news = r
                    .as_ref()
                    .is_none_or(|r| r.up != now.up || r.info != now.info);
                // It may have been disconnected or replaced in the meantime.
                if same && news && self.settings.read().remote_url.as_ref() == Some(&now.url) {
                    *r = Some(now);
                    drop(r);
                    self.emit(Event::Changed);
                }
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    }

    /// Settings for Claude Code, which must not send more than the model can read.
    pub fn claude_settings(&self) -> Settings {
        let mut s = self.settings();
        if let Some(m) = self.remote_model() {
            s.claude_context = s.claude_context.min(m.max_context);
        }
        s
    }

    // ---- models kept in memory ----

    /// Reads the models in use into spare memory, again after anything about them changes.
    async fn keep_warm(self: Arc<Self>) {
        loop {
            self.warm_up().await;
            self.warm_wake.notified().await;
            // Several changes often come at once.
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    /// One round of reading ahead.
    pub async fn warm_up(self: &Arc<Self>) {
        let s = self.settings();
        let mut models: Vec<Model> = vec![];
        if s.keep_ready {
            if let Some((quick, strong)) = self.pair() {
                models.extend([quick, strong]);
            }
            models.extend(
                [Role::Chat, Role::Code]
                    .iter()
                    .filter_map(|r| self.pick(*r).ok()),
            );
            if s.team {
                let ids = s.team_lead.iter().chain(&s.team_helpers);
                models.extend(ids.filter_map(|id| self.installed_model(id).ok()));
            }
            let rest = [Role::Image, Role::Speech, Role::Video];
            models.extend(rest.iter().filter_map(|r| self.pick(*r).ok()));
            let mut small: Vec<Model> = self.ready_models();
            small.retain(|m| m.id != remote::ID && m.size() > 0 && m.size() <= u64::from(s.ready_gb) * 1_000_000_000);
            small.sort_by_key(|m| m.size());
            models.extend(small);
        }
        let wanted = models
            .iter()
            .map(|m| warm::Wanted {
                id: m.id.clone(),
                files: match &m.external_path {
                    Some(p) => vec![(p.clone(), m.size())],
                    None => m
                        .files
                        .iter()
                        .map(|f| (f.local(&s.models_dir), f.size))
                        .collect(),
                },
            })
            .collect();
        let mut sys = sysinfo::System::new();
        sys.refresh_memory();
        let room = warm::budget(sys.total_memory(), sys.available_memory());
        let plan = warm::plan(wanted, room);
        self.warm.retain(&plan);
        let mut any = false;
        for w in plan {
            if self.warm.is_fresh(&w.id) {
                continue;
            }
            let (core, dir, id) = (self.clone(), s.models_dir.clone(), w.id.clone());
            let r = tokio::task::spawn_blocking(move || {
                let stop = || {
                    let now = core.settings.read();
                    !now.keep_ready || now.models_dir != dir
                };
                for (p, _) in &w.files {
                    if !warm::read(p, || core.stage.is_loading(), stop)? {
                        return Ok(false);
                    }
                }
                std::io::Result::Ok(true)
            })
            .await;
            match r {
                Ok(Ok(true)) => {
                    tracing::info!("read {id} into memory ahead of time");
                    self.warm.mark(&id);
                    any = true;
                }
                Ok(Ok(false)) => break,
                Ok(Err(e)) => tracing::warn!("could not read {id} ahead of time: {e}"),
                Err(e) => tracing::error!("reading ahead crashed: {e}"),
            }
        }
        if any {
            self.emit(Event::Changed);
        }
    }

    /// Measured on the first few starts and remembered until the cards change. A game or another
    /// program can only make a card look slower, so the best result of each counts.
    async fn card_speeds(
        &self,
        e: &Installed,
        list: &[cards::Card],
        m: &Model,
        chat: Option<&str>,
    ) -> Vec<f32> {
        let mut timed = self.timing.lock().await;
        let file = self.paths.root.join("cards.json");
        let key = serde_json::json!([
            e.backend,
            list.iter()
                .map(|c| (c.number.to_string(), c.mb))
                .collect::<Vec<_>>(),
            self.pc().gpus.iter().map(|g| &g.name).collect::<Vec<_>>()
        ]);
        let saved = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
        let saved = saved.filter(|v| v["cards"] == key).unwrap_or_default();
        let mut best: Vec<f32> =
            serde_json::from_value(saved["speeds"].clone()).unwrap_or_default();
        let times = saved["times"].as_u64().unwrap_or(0);
        if times >= 3 || *timed || !self.stage.current().is_empty() {
            return best;
        }
        let Ok(_free) = self.painting.try_lock() else {
            return best;
        };
        let Some(model) = m.path_of(FileKind::Model, &self.settings().models_dir) else {
            return best;
        };
        if let Some(c) = chat {
            self.status(c, Doing::Load, "Timing your graphics cards");
        }
        *timed = true;
        let Some(s) = cards::speeds(e, list, &model).await else {
            return best;
        };
        best = cards::better(&best, &s);
        let v = serde_json::json!({"cards": key, "speeds": best, "times": times + 1});
        let _ = paths::write_atomic(&file, v.to_string().as_bytes());
        best
    }

    /// Engines are fetched the first time they are needed.
    async fn need_engine(&self, e: Engine, chat: Option<&str>) -> Result<Installed> {
        if let Some(i) = engines::installed(&self.paths, e) {
            return Ok(i);
        }
        let _one = self.installing.lock().await;
        if let Some(i) = engines::installed(&self.paths, e) {
            return Ok(i);
        }
        let b = engines::resolve_backend(self.settings().backend, &self.pc());
        let mut meter = Meter::new(0);
        engines::install(
            &self.http,
            &self.paths,
            e,
            b,
            &CancellationToken::new(),
            &mut |n, t| {
                if let (true, Some(c)) = (meter.tick(n), chat) {
                    self.status(
                        c,
                        Doing::Download,
                        &format!(
                            "Downloading the {} ({}%)",
                            e.label().to_lowercase(),
                            n * 100 / t.max(1)
                        ),
                    );
                }
            },
        )
        .await
    }

    pub async fn draw(
        self: Arc<Self>,
        r: ImageRequest,
        chat: Option<String>,
        cancel: &CancellationToken,
    ) -> Result<ImageInfo> {
        let (m, r) = conductor::check_request(&r, &self)?;
        let e = self.need_engine(Engine::Image, chat.as_deref()).await?;
        if let Some(c) = &chat {
            self.status(c, Doing::Wait, "Waiting for the graphics card");
        }
        let _one = tokio::select! {
            _ = cancel.cancelled() => bail!("stopped"),
            g = self.painting.lock() => g,
        };
        // With a card to itself the picture leaves the model on the other one alone.
        let (place, mb) = self.place_for(&e, &m, true, 0, None).await;
        let guard = tokio::select! {
            _ = cancel.cancelled() => bail!("stopped"),
            g = self.stage.clear(&place) => g,
        };
        self.emit(Event::Changed);
        if let Some(c) = &chat {
            self.status(c, Doing::Load, &format!("Loading {}", m.name));
        }
        let s = self.settings();
        let vram = if e.backend == settings::Backend::Cpu {
            0
        } else {
            mb.or_else(|| self.pc().cards().map(|g| g.vram_mb).min())
                .unwrap_or_else(|| self.pc().vram_mb())
                .max(1)
        };
        let i = images::draw(
            &self.paths,
            &e,
            &m,
            &r,
            &s.models_dir,
            vram,
            place.only.as_ref(),
            cancel,
            |step, steps| {
                if let (Some(c), true) = (&chat, step > 0) {
                    let (doing, what) = if r.video {
                        (Doing::Film, "Filming")
                    } else {
                        (Doing::Draw, "Drawing")
                    };
                    self.status(
                        c,
                        doing,
                        &if step == steps {
                            "Finishing touches".to_string()
                        } else {
                            format!("{what}, step {step} of {steps}")
                        },
                    );
                }
                self.desk.step(step, steps);
                self.emit(Event::Drawing {
                    chat: chat.clone(),
                    step,
                    steps,
                });
            },
        )
        .await?;
        drop(guard);
        self.warm.mark(&m.id);
        self.emit(Event::Drawn { image: i.clone() });
        Ok(i)
    }

    pub async fn speak(
        &self,
        r: SpeechRequest,
        chat: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<ImageInfo> {
        let m = self.pick(Role::Speech)?;
        if services::is_cloud(&m.id) {
            if let Some(c) = chat {
                self.status(c, Doing::Speak, &format!("{} is recording", m.name));
            }
            let i = tokio::select! {
                _ = cancel.cancelled() => bail!("stopped"),
                i = self.speak_far(&m, &r.text) => i?,
            };
            self.emit(Event::Drawn { image: i.clone() });
            return Ok(i);
        }
        let e = self.need_engine(Engine::Speech, chat).await?;
        let s = self.settings();
        let i = speech::speak(
            &self.paths,
            &e,
            &m,
            &r.text,
            speech::voice_number(&r.voice, s.voice),
            &s.models_dir,
            cancel,
            |n, of| {
                if let Some(c) = chat {
                    self.status(
                        c,
                        Doing::Speak,
                        &if of > 1 {
                            format!("Recording, part {n} of {of}")
                        } else {
                            "Recording".into()
                        },
                    );
                }
            },
        )
        .await?;
        self.emit(Event::Drawn { image: i.clone() });
        Ok(i)
    }

    async fn speak_far(&self, m: &Model, text: &str) -> Result<ImageInfo> {
        let text = speech::readable(text);
        anyhow::ensure!(text.chars().any(char::is_alphanumeric), "There are no words to read out.");
        anyhow::ensure!(text.len() <= 5000, "That is too long for one recording there. Send up to about 800 words at a time, or pick the voice on this PC.");
        let (sound, by) = self.cloud_speech(&m.id, &text).await?;
        speech::keep(&self.paths, &sound, &text, &by)
    }

    /// Writes down what is said in a WAV recording.
    pub async fn hear(&self, wav: &[u8], cancel: &CancellationToken) -> Result<String> {
        let m = self.pick(Role::Listen)?;
        let e = self.need_engine(Engine::Speech, None).await?;
        let dir = self.settings().models_dir;
        speech::hear(&self.paths, &e, &m, wav, &dir, cancel).await
    }

    /// Passes a request on to the model that turns text into numbers.
    pub async fn embed(&self, body: serde_json::Value) -> Result<serde_json::Value> {
        let m = self.pick(Role::Embed)?;
        let e = self.need_engine(Engine::Text, None).await?;
        let dir = self.settings().models_dir;
        self.embedder.ask(&self.local, &e, &m, &dir, body).await
    }

    /// The character that answers in the chat, if one was picked.
    pub fn own(&self) -> Option<settings::OwnModel> {
        let s = self.settings();
        s.own_models
            .into_iter()
            .find(|m| Some(&m.id) == s.own.as_ref())
    }

    pub fn make_sound(&self, kind: &str, seed: Option<i64>) -> Result<ImageInfo> {
        let i = sounds::make(&self.paths, kind, seed)?;
        self.emit(Event::Drawn { image: i.clone() });
        Ok(i)
    }

    /// The user's answer to "shall I download this?". No model means no.
    pub fn answer_offer(
        self: &Arc<Self>,
        chat: &str,
        message: &str,
        model: Option<String>,
    ) -> Result<()> {
        anyhow::ensure!(
            !self.turns.lock().contains_key(chat),
            "Wait for the answer to finish first"
        );
        let mut c = store::load_chat(&self.paths, chat)?;
        let m = c
            .messages
            .iter_mut()
            .find(|m| m.id == message)
            .context("This message no longer exists")?;
        let (index, part) = m
            .parts
            .iter_mut()
            .enumerate()
            .find(|(_, p)| matches!(p, Part::Offer { .. }))
            .context("There is nothing to download here")?;
        let Part::Offer {
            status,
            options,
            chosen,
            ..
        } = part
        else {
            unreachable!()
        };
        if let Some(id) = &model {
            anyhow::ensure!(
                options.iter().any(|o| &o.id == id),
                "This model is not one of the choices"
            );
            self.enqueue_model(id)?;
        }
        *status = if model.is_some() {
            "downloading"
        } else {
            "declined"
        }
        .into();
        *chosen = model.clone();
        let part = part.clone();
        store::save_chat(&self.paths, &c)?;
        self.emit(Event::Part {
            chat: chat.into(),
            message: message.into(),
            index,
            part,
        });
        if let Some(id) = model.filter(|id| self.installed_model(id).is_ok()) {
            let c = self.clone();
            tokio::spawn(async move { c.carry_on(&id).await });
        }
        Ok(())
    }

    /// A model arrived. Requests that were waiting for it start by themselves.
    async fn carry_on(self: &Arc<Self>, model: &str) {
        let waits = |p: &Part| matches!(p, Part::Offer { status, chosen, .. } if status == "downloading" && chosen.as_deref() == Some(model));
        for info in store::list_chats(&self.paths) {
            loop {
                let Ok(mut c) = store::load_chat(&self.paths, &info.id) else {
                    break;
                };
                if !c.messages.iter().any(|m| m.parts.iter().any(waits)) {
                    break;
                }
                // The chat file belongs to the running answer until that is done.
                if self.turns.lock().contains_key(&c.id) {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
                let last = c.messages.len() - 1;
                let mut next = None;
                for (n, m) in c.messages.iter_mut().enumerate() {
                    for (index, p) in m.parts.iter_mut().enumerate() {
                        if !waits(p) {
                            continue;
                        }
                        let Part::Offer { status, plan, .. } = p else {
                            continue;
                        };
                        *status = "done".into();
                        if n == last {
                            next = plan.clone();
                        }
                        self.emit(Event::Part {
                            chat: info.id.clone(),
                            message: m.id.clone(),
                            index,
                            part: p.clone(),
                        });
                    }
                }
                let r = match next {
                    // The question is answered now, so the real answer takes its place.
                    Some(plan) => {
                        c.messages.pop();
                        self.begin(c, Some(plan))
                            .map(|chat| self.emit(Event::Resumed { chat }))
                    }
                    None => store::save_chat(&self.paths, &c),
                };
                if let Err(e) = r {
                    tracing::error!("could not carry on after a download: {e:#}");
                }
                break;
            }
        }
    }

    pub fn overview(&self) -> Overview {
        let s = self.settings();
        let hw = self.hw();
        let finds = self.finds();
        // Everything that looks into the catalog itself comes before it is held here.
        let id = |r: Role| self.pick(r).ok().map(|m| m.id);
        let in_use = catalog::Starter {
            conductor: id(Role::Chat),
            coder: id(Role::Code),
            image: id(Role::Image),
            video: id(Role::Video),
            speech: id(Role::Speech),
            listen: id(Role::Listen),
            embed: id(Role::Embed),
        };
        let (pair, can_see, connectors) = (self.pair_view(), conductor::can_see(self), self.connectors());
        let cloud: Vec<Model> = self.cloud_models().into_iter().chain(self.cloud_voices()).collect();
        let services = self.services();
        let c = self.catalog.read();
        Overview {
            version: env!("CARGO_PKG_VERSION").into(),
            hardware: hw.clone(),
            models: c
                .models
                .iter()
                .map(|m| ModelView {
                    size: m.size(),
                    need_mb: m.need_mb(),
                    fit: m.fit(&hw),
                    installed: m.installed(&s.models_dir),
                    ahead: m.is_text()
                        && m.installed(&s.models_dir)
                        && (speed::draft(m, &s.models_dir).is_some()
                            || m.path_of(FileKind::Model, &s.models_dir)
                                .is_some_and(|p| gguf::facts(&p).ahead)),
                    tuned: self.tunes.read().get(&m.id).cloned(),
                    waits: m.needs.as_deref().is_some_and(|k| {
                        !engines::installed(&self.paths, Engine::Text)
                            .is_some_and(|e| engines::knows(&e, k))
                    }),
                    model: m.clone(),
                })
                .chain(self.remote_model().into_iter().chain(cloud).map(|model| ModelView {
                    size: 0,
                    need_mb: 0,
                    fit: Fit::Great,
                    installed: true,
                    waits: false,
                    ahead: false,
                    tuned: None,
                    model,
                }))
                .collect(),
            engines: Engine::ALL
                .into_iter()
                .filter_map(|e| engines::installed(&self.paths, e))
                .collect(),
            downloads: self.progress(),
            loaded: Some(self.stage.current())
                .filter(|l| !l.is_empty())
                .map(|l| l.into_iter().map(|c| c.1).collect::<Vec<_>>().join(", ")),
            remote: self.remote_state().map(|r| remote::RemoteView {
                info: r.info,
                up: r.up,
            }),
            ready: self
                .warm
                .ids()
                .iter()
                .filter_map(|id| Some(c.get(id)?.name.clone()))
                .collect(),
            in_use,
            starter: catalog::recommend(&c.models, &hw, false),
            starter_uncensored: catalog::recommend(&c.models, &hw, true),
            free_space: hardware::free_space(&s.models_dir),
            can_see,
            finds,
            finding: self.is_finding(),
            tuning: self.tuning(),
            pair,
            memories: self.memories(),
            services,
            connectors,
            browsers: connect::browser::found(),
            chat_prompt: conductor::CHAT_PROMPT,
            code_prompt: conductor::CODE_PROMPT,
            data_dir: self.paths.root.clone(),
            gateway_error: self.gateway_error.lock().clone(),
            ollama_error: self.ollama_error.lock().clone(),
            phone: self.phone_view(),
            network_address: s.network.then(gateway::address).flatten(),
            settings: s,
        }
    }

    pub async fn delete_model(&self, id: &str) -> Result<()> {
        self.cancel_download(id);
        let s = self.settings();
        let m = self
            .catalog
            .read()
            .get(id)
            .cloned()
            .context("This model is not in the list")?;
        if self.stage.current().iter().any(|c| c.0 == id) {
            self.stage.unload().await;
        }
        if m.external_path.is_none() {
            let shared: HashSet<PathBuf> = self
                .models()
                .iter()
                .filter(|o| o.id != id && o.installed(&s.models_dir))
                .flat_map(|o| {
                    o.files
                        .iter()
                        .map(|f| f.local(&s.models_dir))
                        .collect::<Vec<_>>()
                })
                .collect();
            for f in &m.files {
                let p = f.local(&s.models_dir);
                if shared.contains(&p) {
                    continue;
                }
                if p.is_file() {
                    std::fs::remove_file(&p)
                        .with_context(|| format!("Could not delete {}", p.display()))?;
                }
                remove_part(&p);
                if let (FileKind::Model, false) = (f.kind, shared.iter().any(|s| s.starts_with(p.parent().unwrap_or(&p)))) {
                    while let Some(d) = speed::draft(&m, &s.models_dir) {
                        if std::fs::remove_file(&d).is_err() {
                            break;
                        }
                        let _ = d.parent().map(std::fs::remove_dir);
                    }
                }
                // Only succeeds once the folder is empty.
                let _ = p.parent().map(std::fs::remove_dir);
            }
        }
        if m.custom {
            let mut c = self.catalog.write();
            c.models.retain(|x| x.id != id);
            c.save_custom(&self.paths)?;
        }
        self.emit(Event::Changed);
        Ok(())
    }

    fn add_custom(&self, m: Model) -> Result<String> {
        let mut c = self.catalog.write();
        let id = m.id.clone();
        if let Some(old) = c.models.iter_mut().find(|x| x.id == id) {
            if old.custom {
                *old = m;
            }
        } else {
            c.models.push(m);
        }
        c.save_custom(&self.paths)?;
        Ok(id)
    }

    pub fn add_from_hub(&self, p: HubPick) -> Result<String> {
        anyhow::ensure!(
            !(p.role == Role::Video || p.role.is_small()),
            "Only chat, coding and picture models can only come from the list for now."
        );
        let (maker, name) = p.repo.split_once('/').context("not a model name")?;
        let file = p.path.rsplit('/').next().unwrap_or(&p.path);
        let stem = file.trim_end_matches(".gguf").trim_end_matches(".GGUF");
        let stem = stem.split("-00001-of-").next().unwrap_or(stem);
        let mut files = vec![ModelFile {
            repo: p.repo.clone(),
            path: p.path.clone(),
            kind: FileKind::Model,
            size: p.size,
        }];
        files.extend(p.more.into_iter().map(|m| ModelFile {
            repo: p.repo.clone(),
            path: m.path,
            kind: FileKind::Model,
            size: m.size,
        }));
        if let Some(v) = p.vision {
            files.push(ModelFile {
                repo: p.repo.clone(),
                path: v.path,
                kind: FileKind::Vision,
                size: v.size,
            });
        }
        let id = self.add_custom(Model {
            id: custom_id(&format!("{name}-{stem}")),
            name: stem.replace(['_', '-'], " "),
            maker: maker.into(),
            summary: format!("Added from huggingface.co/{}", p.repo),
            roles: vec![p.role],
            uncensored: finds::uncensored(&p.repo),
            license: "See the model page".into(),
            params: String::new(),
            moe: finds::moe(&p.repo),
            looped: false,
            needs: None,
            max_context: 0,
            files,
            image: (p.role == Role::Image).then(checkpoint_defaults),
            custom: true,
            external_path: None,
        })?;
        self.enqueue_model(&id)?;
        Ok(id)
    }

    pub fn add_file(&self, path: PathBuf, role: Role) -> Result<String> {
        let size = std::fs::metadata(&path)
            .context("That file cannot be read")?
            .len();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        match (role, ext.as_str()) {
            (Role::Image, "safetensors" | "gguf" | "ckpt") | (Role::Chat | Role::Code, "gguf") => {}
            (Role::Video | Role::Speech | Role::Listen | Role::Embed, _) => {
                bail!("Only chat, coding and picture models can be added this way for now.")
            }
            (Role::Image, _) => bail!("Picture models are .safetensors, .ckpt or .gguf files."),
            _ => bail!("Chat and coding models are .gguf files."),
        }
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let id = self.add_custom(Model {
            id: custom_id(&format!("file-{stem}")),
            name: stem.replace(['_', '-'], " "),
            maker: "Your file".into(),
            summary: path.display().to_string(),
            roles: vec![role],
            uncensored: false,
            license: "See where you got it".into(),
            params: String::new(),
            moe: false,
            looped: false,
            needs: None,
            max_context: 0,
            files: vec![ModelFile {
                repo: "local/file".into(),
                path: format!("{stem}.{ext}"),
                kind: FileKind::Model,
                size,
            }],
            image: (role == Role::Image).then(checkpoint_defaults),
            custom: true,
            external_path: Some(path),
        })?;
        self.emit(Event::Changed);
        Ok(id)
    }

    // ---- downloads ----

    pub fn progress(&self) -> Vec<Progress> {
        self.jobs.lock().iter().map(|j| j.p.clone()).collect()
    }

    /// Downloads cut short by closing the app come back as paused.
    fn find_unfinished(&self) {
        let dir = self.settings().models_dir;
        let models = self.models();
        let mut jobs = self.jobs.lock();
        for m in models
            .iter()
            .filter(|m| m.external_path.is_none() && !m.installed(&dir))
        {
            let on_disk = |f: &ModelFile| {
                let p = f.local(&dir);
                std::fs::metadata(&p)
                    .or_else(|_| std::fs::metadata(part_of(&p)))
                    .map(|m| m.len())
                    .unwrap_or(0)
            };
            if m.files.iter().any(|f| part_of(&f.local(&dir)).is_file()) {
                let done = m.files.iter().map(on_disk).sum();
                jobs.push(Job {
                    p: Progress {
                        id: m.id.clone(),
                        name: m.name.clone(),
                        status: Status::Paused,
                        done,
                        total: m.size(),
                        speed: 0,
                        error: None,
                    },
                    cancel: CancellationToken::new(),
                });
            }
        }
    }

    fn enqueue(&self, id: &str, name: &str, total: u64) {
        let mut j = self.jobs.lock();
        if j.iter().any(|j| {
            j.p.id == id
                && matches!(
                    j.p.status,
                    Status::Queued | Status::Downloading | Status::Checking
                )
        }) {
            return;
        }
        let done = j
            .iter()
            .find(|j| j.p.id == id)
            .map(|j| j.p.done)
            .unwrap_or(0);
        j.retain(|j| j.p.id != id);
        j.push(Job {
            p: Progress {
                id: id.into(),
                name: name.into(),
                status: Status::Queued,
                done,
                total,
                speed: 0,
                error: None,
            },
            cancel: CancellationToken::new(),
        });
        drop(j);
        self.wake.notify_one();
        self.emit(Event::Downloads {
            items: self.progress(),
        });
    }

    pub fn enqueue_engine(&self, e: Engine) {
        self.enqueue(&e.job(), e.label(), 0);
    }

    /// The small file that lets a model guess ahead. Quietly does nothing where there is none.
    fn enqueue_ahead(&self, model: &str) {
        let Some(m) = self.catalog.read().get(model).cloned() else {
            return;
        };
        let name = format!("Speed-up for {}", m.name);
        self.enqueue(&Self::ahead_job(model), &name, 0);
    }

    pub fn enqueue_model(&self, id: &str) -> Result<()> {
        let m = self
            .catalog
            .read()
            .get(id)
            .cloned()
            .context("This model is not in the list")?;
        let dir = self.settings().models_dir;
        if m.installed(&dir) {
            return Ok(());
        }
        let need: u64 = m
            .files
            .iter()
            .filter(|f| !f.local(&dir).is_file())
            .map(|f| f.size)
            .sum();
        if let Some(free) = hardware::free_space(&dir) {
            if free < need / 100 {
                bail!(
                    "The disk is full. {} needs {:.1} GB.",
                    m.name,
                    need as f64 / 1e9
                );
            }
        }
        let engine = Engine::for_role(m.roles[0]);
        // An engine from before the largest video model came out cannot run it, so that one
        // brings the newest along. Resuming its download does not.
        let newest = m.image.as_ref().is_some_and(|d| d.self_fit)
            && !self.jobs.lock().iter().any(|j| j.p.id == id);
        if newest || engines::installed(&self.paths, engine).is_none() {
            self.enqueue_engine(engine);
        }
        self.enqueue(id, &m.name, m.size());
        Ok(())
    }

    pub fn pause_download(&self, id: &str) {
        let mut l = self.jobs.lock();
        if let Some(j) = l.iter_mut().find(|j| j.p.id == id) {
            j.cancel.cancel();
            j.p.status = Status::Paused;
            j.p.speed = 0;
        }
        drop(l);
        self.emit(Event::Downloads {
            items: self.progress(),
        });
    }

    pub fn resume_download(&self, id: &str) -> Result<()> {
        if let Some(e) = Engine::from_job(id) {
            self.enqueue_engine(e);
        } else if let Some(m) = Self::from_ahead_job(id) {
            self.enqueue_ahead(m);
        } else {
            return self.enqueue_model(id);
        }
        Ok(())
    }

    /// Stops a download and removes what it had so far.
    pub fn cancel_download(&self, id: &str) {
        let mut l = self.jobs.lock();
        let had = l.iter().any(|j| j.p.id == id);
        l.iter()
            .filter(|j| j.p.id == id)
            .for_each(|j| j.cancel.cancel());
        l.retain(|j| j.p.id != id);
        drop(l);
        if !had {
            return;
        }
        let dir = self.settings().models_dir;
        if let Some(m) = self.catalog.read().get(id).cloned() {
            // On Windows the file stays locked until the download task notices the stop.
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(500));
                m.files.iter().for_each(|f| remove_part(&f.local(&dir)));
            });
        }
        self.emit(Event::Downloads {
            items: self.progress(),
        });
    }

    pub fn clear_finished(&self) {
        self.jobs.lock().retain(|j| j.p.status != Status::Done);
        self.emit(Event::Downloads {
            items: self.progress(),
        });
    }

    fn patch(&self, id: &str, cancel: &CancellationToken, f: impl FnOnce(&mut Progress)) {
        // A paused job may already have been queued again under the same id.
        if cancel.is_cancelled() {
            return;
        }
        if let Some(j) = self.jobs.lock().iter_mut().find(|j| j.p.id == id) {
            f(&mut j.p);
        }
        self.emit(Event::Downloads {
            items: self.progress(),
        });
    }

    async fn work_downloads(self: Arc<Self>) {
        loop {
            let next = self
                .jobs
                .lock()
                .iter()
                .find(|j| j.p.status == Status::Queued)
                .map(|j| (j.p.id.clone(), j.cancel.clone()));
            let Some((id, cancel)) = next else {
                self.wake.notified().await;
                continue;
            };
            self.patch(&id, &cancel, |p| p.status = Status::Downloading);
            if let Some(m) = Self::from_ahead_job(&id) {
                self.work_ahead(m, &id, &cancel).await;
                continue;
            }
            let r = match Engine::from_job(&id) {
                Some(e) => self.fetch_engine(e, &id, &cancel).await,
                None => self.fetch_model(&id, &cancel).await,
            };
            let ready = r.is_ok() && Engine::from_job(&id).is_none();
            if let Err(e) = &r {
                if !cancel.is_cancelled() {
                    tracing::error!("download of {id} failed: {e:#}");
                }
            }
            self.patch(&id, &cancel, |p| {
                p.speed = 0;
                match r {
                    Ok(()) => {
                        p.status = Status::Done;
                        p.done = p.total;
                    }
                    Err(e) => {
                        p.status = Status::Failed;
                        p.error = Some(e.to_string());
                    }
                }
            });
            self.emit(Event::Changed);
            if ready {
                self.warm_wake.notify_one();
                self.offer_ahead(&id);
                let c = self.clone();
                tokio::spawn(async move { c.carry_on(&id).await });
            }
        }
    }

    /// A model just arrived. Some makers have a small file beside it that makes it faster.
    fn offer_ahead(&self, id: &str) {
        let s = self.settings();
        let m = self.catalog.read().get(id).cloned();
        let Some(m) = m.filter(|m| m.is_text() && s.write_ahead && self.pc().vram_mb() > 0) else {
            return;
        };
        let known = m
            .path_of(FileKind::Model, &s.models_dir)
            .is_some_and(|p| gguf::facts(&p).ahead);
        if !known && speed::draft(&m, &s.models_dir).is_none() {
            self.enqueue_ahead(id);
        }
    }

    async fn work_ahead(&self, model: &str, id: &str, cancel: &CancellationToken) {
        let m = self.catalog.read().get(model).cloned();
        let r = match m {
            Some(m) => {
                self.fetch_ahead(&m, cancel, &mut |n, of, v| {
                    self.patch(id, cancel, |p| (p.done, p.total, p.speed) = (n, of, v))
                })
                .await
            }
            None => Ok(false),
        };
        if cancel.is_cancelled() {
            return;
        }
        if let Err(e) = &r {
            tracing::warn!("no speed-up for {model}: {e:#}");
        }
        // It is an extra. Without it the model works all the same, so there is nothing to report.
        self.jobs.lock().retain(|j| j.p.id != id);
        self.emit(Event::Downloads {
            items: self.progress(),
        });
        self.emit(Event::Changed);
    }

    async fn fetch_engine(&self, e: Engine, id: &str, cancel: &CancellationToken) -> Result<()> {
        let _one = self.installing.lock().await;
        // Windows cannot replace the files of a running program.
        if e == Engine::Text {
            self.stage.unload().await;
        }
        let b = engines::resolve_backend(self.settings().backend, &self.pc());
        let mut m = Meter::new(0);
        engines::install(&self.http, &self.paths, e, b, cancel, &mut |n, t| {
            if m.tick(n) {
                let v = m.speed as u64;
                self.patch(id, cancel, |p| (p.done, p.total, p.speed) = (n, t, v));
            }
        })
        .await?;
        Ok(())
    }

    async fn fetch_model(&self, id: &str, cancel: &CancellationToken) -> Result<()> {
        let s = self.settings();
        let m = self
            .catalog
            .read()
            .get(id)
            .cloned()
            .context("This model is no longer in the list")?;
        let mut base = 0;
        let mut meter: Option<Meter> = None;
        for f in &m.files {
            let mut was_checking = false;
            downloads::fetch(
                &self.http,
                f,
                &f.local(&s.models_dir),
                &s.hf_token,
                cancel,
                &mut |n, checking| {
                    let at = base + n;
                    let mt = meter.get_or_insert_with(|| Meter::new(at));
                    if mt.tick(at) || checking != was_checking {
                        was_checking = checking;
                        let v = if checking { 0 } else { mt.speed as u64 };
                        self.patch(id, cancel, |p| {
                            p.status = if checking {
                                Status::Checking
                            } else {
                                Status::Downloading
                            };
                            (p.done, p.speed) = (at.min(p.total), v);
                        });
                    }
                },
            )
            .await?;
            base += f.size;
            meter = None;
        }
        Ok(())
    }

    // ---- chats ----

    pub fn wait_for(&self, id: &str) -> oneshot::Receiver<Decision> {
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().insert(id.into(), tx);
        rx
    }

    pub(crate) fn wait_for_reply(&self, id: &str) -> oneshot::Receiver<Vec<String>> {
        let (tx, rx) = oneshot::channel();
        self.asking.lock().insert(id.into(), tx);
        rx
    }

    /// What the user answered to the questions of a model, in their order. Empty skips them.
    pub fn reply(&self, id: &str, answers: Vec<String>) {
        if let Some(tx) = self.asking.lock().remove(id) {
            let _ = tx.send(answers);
        }
    }

    pub fn answer(&self, id: &str, d: Decision) {
        if let Some(tx) = self.waiting.lock().remove(id) {
            let _ = tx.send(d);
        }
    }

    pub fn allowed(&self, chat: &str, what: &str) -> bool {
        self.grants
            .lock()
            .contains(&(chat.to_string(), what.to_string()))
    }

    pub fn allow(&self, chat: &str, what: &str) {
        self.grants
            .lock()
            .insert((chat.to_string(), what.to_string()));
    }

    pub fn busy(&self) -> Vec<String> {
        self.turns.lock().keys().cloned().collect()
    }

    pub fn stop(&self, chat: &str) {
        if let Some(c) = self.turns.lock().get(chat) {
            c.cancel();
        }
    }

    /// Adds the user's message and starts the answer. Returns the chat right away.
    pub fn send(
        self: &Arc<Self>,
        chat: Option<String>,
        text: String,
        files: Vec<PathBuf>,
        project: Option<PathBuf>,
        route: Option<Route>,
    ) -> Result<Chat> {
        let plan = route.map(|r| conductor::plan_for(r, &text));
        let text = text.trim().to_string();
        anyhow::ensure!(
            !text.is_empty() || !files.is_empty(),
            "Write a message first"
        );
        let mut c = match chat {
            Some(id) => store::load_chat(&self.paths, &id)?,
            None => Chat {
                id: new_id(),
                title: conductor::title_from(&text),
                project,
                created: now(),
                updated: now(),
                pinned: false,
                messages: vec![],
            },
        };
        let mut parts = vec![];
        for f in files {
            parts.push(self.attach(&f)?);
        }
        parts.push(Part::Text { text });
        c.messages.push(Message::new("user", parts));
        self.begin(c, plan)
    }

    /// Drops the last answer and asks again.
    pub fn retry(
        self: &Arc<Self>,
        chat: &str,
        route: Option<Route>,
        model: Option<String>,
    ) -> Result<Chat> {
        let mut c = store::load_chat(&self.paths, chat)?;
        while c.messages.last().is_some_and(|m| m.role != "user") {
            c.messages.pop();
        }
        anyhow::ensure!(!c.messages.is_empty(), "There is nothing to try again");
        let ask = c.messages.last().map(|m| m.text()).unwrap_or_default();
        let mut plan = route.map(|r| conductor::plan_for(r, &ask));
        if let Some(id) = model {
            self.installed_model(&id)?;
            let mut p = plan.unwrap_or_else(|| conductor::plan_for(Role::Chat, &ask));
            p.model = Some(id);
            plan = Some(p);
        }
        self.begin(c, plan)
    }

    /// Changes one of the user's messages and asks again from there.
    pub fn edit(self: &Arc<Self>, chat: &str, message: &str, text: &str) -> Result<Chat> {
        let mut c = store::load_chat(&self.paths, chat)?;
        let at = c
            .messages
            .iter()
            .position(|m| m.id == message && m.role == "user")
            .context("This message no longer exists")?;
        let text = text.trim();
        let mut parts: Vec<Part> = c.messages[at].parts.clone();
        parts.retain(|p| !matches!(p, Part::Text { .. }));
        anyhow::ensure!(!text.is_empty() || !parts.is_empty(), "Write a message first");
        parts.push(Part::Text { text: text.into() });
        if at == 0 && c.title == conductor::title_from(&c.messages[0].text()) {
            c.title = conductor::title_from(text);
        }
        c.messages.truncate(at);
        c.messages.push(Message::new("user", parts));
        self.begin(c, None)
    }

    /// A second chat that goes on from one of the messages, without touching the first.
    pub fn fork(&self, chat: &str, message: &str) -> Result<Chat> {
        let mut c = store::load_chat(&self.paths, chat)?;
        let at = c.messages.iter().position(|m| m.id == message).context("This message no longer exists")?;
        c.messages.truncate(at + 1);
        c.id = new_id();
        c.title = format!("{} (copy)", c.title.trim_end_matches(" (copy)"));
        c.pinned = false;
        (c.created, c.updated) = (now(), now());
        for m in &mut c.messages {
            // The files on the disk belong to the first chat, so only that one can undo them.
            m.id = new_id();
            m.changed.clear();
            for p in &mut m.parts {
                match p {
                    // Deleting one chat must not take the attachments of the other.
                    Part::Attachment { path, .. } if path.starts_with(self.paths.attachments()) => {
                        let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or("txt".into());
                        let to = self.paths.attachments().join(format!("{}.{ext}", new_id()));
                        if std::fs::copy(&*path, &to).is_ok() {
                            *path = to;
                        }
                    }
                    Part::Offer { status, plan, .. } if status == "waiting" || status == "downloading" => {
                        *status = "declined".into();
                        *plan = None;
                    }
                    _ => {}
                }
            }
        }
        store::save_chat(&self.paths, &c)?;
        self.emit(Event::Changed);
        Ok(c)
    }

    pub fn pin_chat(&self, id: &str, pinned: bool) -> Result<()> {
        anyhow::ensure!(!self.turns.lock().contains_key(id), "Wait for the answer to finish first");
        let mut c = store::load_chat(&self.paths, id)?;
        c.pinned = pinned;
        store::save_chat(&self.paths, &c)
    }

    /// Keeps a picture from the clipboard so it can be attached.
    pub fn paste_image(&self, bytes: &[u8], ext: &str) -> Result<PathBuf> {
        let ext = match ext {
            "jpeg" => "jpg",
            e if ["png", "jpg", "webp", "gif", "bmp"].contains(&e) => e,
            _ => bail!("This kind of picture cannot be pasted"),
        };
        anyhow::ensure!(!bytes.is_empty(), "The clipboard is empty");
        anyhow::ensure!(bytes.len() < 25_000_000, "This picture is too big. The limit is 25 MB.");
        let dir = self.paths.pasted();
        std::fs::create_dir_all(&dir)?;
        // What was pasted but never sent does not stay for ever.
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let old = f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if old.is_some_and(|t| t > Duration::from_secs(86_400)) {
                let _ = std::fs::remove_file(f.path());
            }
        }
        let p = dir.join(format!("Pasted picture {}.{ext}", &new_id()[..4]));
        std::fs::write(&p, bytes)?;
        Ok(p)
    }

    /// Reads an answer aloud again without adding it to the chat.
    pub async fn read_aloud(&self, text: &str, cancel: &CancellationToken) -> Result<ImageInfo> {
        self.speak(SpeechRequest { text: text.into(), ..Default::default() }, None, cancel).await
    }

    fn begin(self: &Arc<Self>, mut c: Chat, plan: Option<Plan>) -> Result<Chat> {
        self.stop_finding();
        self.ready_stop.lock().cancel();
        let cancel = CancellationToken::new();
        {
            let mut t = self.turns.lock();
            anyhow::ensure!(
                !t.contains_key(&c.id),
                "This chat is still working. Stop it first."
            );
            t.insert(c.id.clone(), cancel.clone());
        }
        c.updated = now();
        if let Err(e) = store::save_chat(&self.paths, &c) {
            self.turns.lock().remove(&c.id);
            return Err(e);
        }
        let (core, chat) = (self.clone(), c.clone());
        tokio::spawn(async move {
            let id = chat.id.clone();
            // Its own task, so even a panic cannot leave the chat marked as busy.
            let r = tokio::spawn(conductor::run(core.clone(), chat, plan, cancel)).await;
            core.turns.lock().remove(&id);
            if let Err(e) = r {
                tracing::error!("turn crashed: {e}");
                core.status(&id, Doing::Wait, "");
            }
            core.emit(Event::Changed);
        });
        Ok(c)
    }

    fn attach(&self, f: &Path) -> Result<Part> {
        let name = f
            .file_name()
            .context("not a file")?
            .to_string_lossy()
            .into_owned();
        let meta = std::fs::metadata(f).with_context(|| format!("{name} cannot be read"))?;
        anyhow::ensure!(
            meta.is_file(),
            "{name} is a folder. Open it as a project instead."
        );
        anyhow::ensure!(
            meta.len() < 25_000_000,
            "{name} is too big to attach. The limit is 25 MB."
        );
        let ext = f
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        let picture = ["png", "jpg", "jpeg", "webp", "gif", "bmp"].contains(&ext.as_str());
        let new = |ext: &str| self.paths.attachments().join(format!("{}.{ext}", new_id()));
        // A copy, so the chat still makes sense after the original moves.
        let (kind, path) = if picture {
            let to = new(&ext);
            std::fs::copy(f, &to)?;
            ("image", to)
        } else if documents::knows(&ext) {
            let text = documents::text(f).with_context(|| format!("{name} could not be read"))?;
            let to = new("txt");
            std::fs::write(&to, text)?;
            ("file", to)
        } else {
            let b = std::fs::read(f)?;
            anyhow::ensure!(
                !b.iter().take(8000).any(|c| *c == 0),
                "Lumus cannot read {name}. Pictures, PDFs, Word, Excel and PowerPoint files and anything with plain text work."
            );
            let to = new(if ext.is_empty() { "txt" } else { &ext });
            std::fs::write(&to, b)?;
            ("file", to)
        };
        Ok(Part::Attachment {
            name,
            kind: kind.into(),
            path,
        })
    }

    pub fn rename_chat(&self, id: &str, title: &str) -> Result<()> {
        let mut c = store::load_chat(&self.paths, id)?;
        let t = title.trim();
        anyhow::ensure!(!t.is_empty(), "A chat needs a name");
        c.title = t.chars().take(120).collect();
        store::save_chat(&self.paths, &c)
    }

    pub fn set_project(&self, id: &str, p: Option<PathBuf>) -> Result<()> {
        anyhow::ensure!(
            !self.turns.lock().contains_key(id),
            "Wait for the answer to finish first"
        );
        let mut c = store::load_chat(&self.paths, id)?;
        c.project = p;
        store::save_chat(&self.paths, &c)
    }

    pub fn undo(&self, chat: &str, message: &str) -> Result<usize> {
        anyhow::ensure!(
            !self.turns.lock().contains_key(chat),
            "Wait for the answer to finish first"
        );
        let mut c = store::load_chat(&self.paths, chat)?;
        let m = c
            .messages
            .iter_mut()
            .find(|m| m.id == message)
            .context("This message no longer exists")?;
        anyhow::ensure!(!m.undone, "These changes were already undone");
        let n = tools::undo(&self.paths, message)?;
        m.undone = true;
        store::save_chat(&self.paths, &c)?;
        self.emit(Event::Files { chat: chat.into() });
        Ok(n)
    }

    pub async fn preview(&self, folder: PathBuf) -> Result<String> {
        let p = self
            .preview
            .get_or_try_init(gateway::Preview::start)
            .await?;
        p.show(folder);
        Ok(format!("http://127.0.0.1:{}/", p.port))
    }

    pub async fn shutdown(&self) {
        self.turns.lock().values().for_each(|c| c.cancel());
        self.jobs.lock().iter().for_each(|j| j.cancel.cancel());
        let engines = tokio::time::timeout(Duration::from_secs(5), self.stage.unload());
        let window = tokio::time::timeout(Duration::from_secs(9), self.close_browser());
        let search = tokio::time::timeout(Duration::from_secs(5), self.embedder.stop());
        let _ = tokio::join!(engines, window, search);
    }
}

fn part_of(p: &Path) -> PathBuf {
    let mut n = p.as_os_str().to_os_string();
    n.push(".part");
    n.into()
}

fn remove_part(p: &Path) {
    let _ = std::fs::remove_file(part_of(p));
}

fn custom_id(s: &str) -> String {
    let s: String = s
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!(
        "my-{}",
        s.split('-')
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("-")
    )
}

/// Suits all-in-one Stable Diffusion checkpoints, the usual kind people bring along.
fn checkpoint_defaults() -> ImageDefaults {
    ImageDefaults {
        steps: 25,
        cfg: 6.0,
        width: 1024,
        height: 1024,
        ..Default::default()
    }
}
