//! AI services on the internet that the user signed up for, most of them free up to a limit.
//! A small relay on this PC looks like a local engine to the rest of the app. It sends each
//! question to one of them and goes on to the next when that one has had enough for now.

use crate::catalog::{FileKind, Model, ModelFile, Role};
use crate::llm;
use crate::settings::Settings;
use crate::stage::Loaded;
use crate::Core;
use anyhow::{bail, ensure, Context, Result};
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The model that stands for whichever service has room. `cloud:groq` is one of them alone.
pub const ID: &str = "cloud";
const CONTEXT: u32 = 65_536;
/// Says in an answer of the relay who gave it.
pub(crate) const BY: &str = "x-lumus-by";

pub fn is_cloud(id: &str) -> bool {
    id == ID || id.starts_with("cloud:")
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Chat,
    Voice,
}

/// When questions may leave this PC. Never by itself: the user decides.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Use {
    /// Only where the user picks one as the model.
    #[default]
    Picked,
    /// Hard questions go there, everything else stays here.
    Hard,
    /// All of the chat and the coding.
    All,
}

/// One that Lumus knows how to talk to.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Known {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    pub url: &'static str,
    /// Where the user gets a key. Empty when none is needed.
    pub keys: &'static str,
    pub about: &'static str,
    /// What happens to the words that are sent there.
    pub privacy: &'static str,
    /// Good models first, by a piece of their name.
    #[serde(skip)]
    prefer: &'static [&'static str],
    /// Only names that end like this cost nothing.
    #[serde(skip)]
    only: &'static str,
    /// The user can say where it runs.
    pub own_address: bool,
}

const fn chat(
    id: &'static str,
    name: &'static str,
    url: &'static str,
    keys: &'static str,
    about: &'static str,
    privacy: &'static str,
    prefer: &'static [&'static str],
) -> Known {
    Known {
        id,
        name,
        kind: Kind::Chat,
        url,
        keys,
        about,
        privacy,
        prefer,
        only: "",
        own_address: false,
    }
}

const fn voice(id: &'static str, name: &'static str, url: &'static str, keys: &'static str, about: &'static str) -> Known {
    Known {
        id,
        name,
        kind: Kind::Voice,
        url,
        keys,
        about,
        privacy: "The text that is read aloud goes to them.",
        prefer: &[],
        only: "",
        own_address: false,
    }
}

pub const KNOWN: [Known; 12] = [
    chat(
        "google",
        "Google Gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
        "https://aistudio.google.com/app/apikey",
        "Google's Gemini models. The key is free, with a limit for each day.",
        "On the free plan Google may use what you type to improve its products, except in Europe.",
        &["gemini-3.8-flash", "gemini-4-flash", "gemini-3.7-flash", "flash-latest", "flash"],
    ),
    chat(
        "groq",
        "Groq",
        "https://api.groq.com/openai/v1",
        "https://console.groq.com/keys",
        "Very quick answers from open models. The free plan has a limit for each day.",
        "Groq says it does not train on what you type.",
        &["gpt-oss-120b", "qwen3.8", "gpt-oss-20b"],
    ),
    Known {
        only: ":free",
        ..chat(
            "openrouter",
            "OpenRouter",
            "https://openrouter.ai/api/v1",
            "https://openrouter.ai/settings/keys",
            "Many models from many makers with one key. Lumus uses only the free ones.",
            "Some makers of free models there keep what you type.",
            &["nemotron-3-ultra", "glm-5", "gemma-4-31b", "gpt-oss-120b", "qwen"],
        )
    },
    chat(
        "nvidia",
        "NVIDIA",
        "https://integrate.api.nvidia.com/v1",
        "https://build.nvidia.com/settings/api-keys",
        "Big open models on NVIDIA's own cards, free for trying out. It asks for a phone number once.",
        "NVIDIA may use what you type to improve its services.",
        &["gpt-oss-120b", "nemotron-3-super", "nemotron-3", "glm-5"],
    ),
    chat(
        "mistral",
        "Mistral",
        "https://api.mistral.ai/v1",
        "https://console.mistral.ai/api-keys",
        "Models from France. The free plan has changed several times and may ask for a card.",
        "On a free plan Mistral may train on what you type.",
        &["mistral-medium-latest", "mistral-medium", "mistral-small-latest", "mistral-small"],
    ),
    chat(
        "cohere",
        "Cohere",
        "https://api.cohere.ai/compatibility/v1",
        "https://dashboard.cohere.com/api-keys",
        "Good with documents. A trial key is free for about 1,000 questions each month.",
        "Cohere may train on what you type unless you turn that off in its dashboard.",
        &["command-a-03-2025", "command-a"],
    ),
    chat(
        "sambanova",
        "SambaNova",
        "https://api.sambanova.ai/v1",
        "https://cloud.sambanova.ai/apis",
        "Quick answers from open models, with a small free limit for each day.",
        "Its terms say your words are used only to give you the answer.",
        &["gpt-oss-120b", "gemma-4", "llama"],
    ),
    chat(
        "ollama",
        "Ollama Cloud",
        "https://ollama.com/v1",
        "https://ollama.com/settings/keys",
        "Bigger open models than most PCs can run, with a free limit for each session and week.",
        "Ollama says it does not keep what you type.",
        &["gpt-oss:120b", "gemma4", "gpt-oss"],
    ),
    Known {
        keys: "",
        ..chat(
            "ovh",
            "OVHcloud",
            "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1",
            "",
            "Works without an account, but only for about two questions each minute.",
            "It runs in Europe.",
            &["gpt-oss-120b", "qwen3.8-27b", "gpt-oss-20b", "llama"],
        )
    },
    Known {
        own_address: true,
        ..chat(
            "freellmapi",
            "FreeLLMAPI",
            "http://localhost:3001/v1",
            "https://github.com/tashfeenahmed/freellmapi",
            "A program you run yourself that joins the free plans of many services. Enter its address and key.",
            "What you type goes to whichever services you set up in it.",
            &["auto"],
        )
    },
    voice(
        "elevenlabs",
        "ElevenLabs",
        "https://api.elevenlabs.io",
        "https://elevenlabs.io/app/settings/api-keys",
        "Lifelike voices in many languages. The free plan has a limit for each month.",
    ),
    voice(
        "fish",
        "Fish Audio",
        "https://api.fish.audio",
        "https://fish.audio/app/api-keys",
        "Expressive voices in many languages. Lumus uses its free model.",
    ),
];

pub fn known(id: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|k| k.id == id)
}

/// A service the user joined. Its key is with the other secrets.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Joined {
    pub id: String,
    /// Which of its models answers, or which of its voices reads.
    pub model: String,
    pub models: Vec<Named>,
    pub url: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Named {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceView {
    #[serde(flatten)]
    pub known: Known,
    pub joined: Option<Joined>,
    /// Seconds until it is asked again, when it has had enough for now.
    pub resting: Option<u64>,
}

/// When each service may be asked again, and how often it has refused in a row.
#[derive(Default)]
pub struct Rest(Mutex<HashMap<String, (Instant, u32)>>);

impl Rest {
    fn left(&self, id: &str) -> Option<Duration> {
        let all = self.0.lock();
        let until = all.get(id)?.0;
        until.checked_duration_since(Instant::now())
    }
    fn tire(&self, id: &str, said: Option<Duration>) {
        let mut all = self.0.lock();
        let e = all.entry(id.into()).or_insert((Instant::now(), 0));
        e.1 += 1;
        // A limit for the minute ends soon, one for the day does not.
        let guess = Duration::from_secs(30 * 4u64.pow(e.1.min(5) - 1));
        e.0 = Instant::now() + said.unwrap_or(guess).min(Duration::from_secs(6 * 3600));
    }
    fn fine(&self, id: &str) {
        self.0.lock().remove(id);
    }
}

fn secret(id: &str) -> String {
    format!("service-{id}")
}

fn sees(model: &str) -> bool {
    let m = model.to_lowercase();
    ["gemini", "gemma", "-vl", "vision", "pixtral", "llama-4", "mistral-medium", "mistral-small", "omni"]
        .iter()
        .any(|w| m.contains(w))
}

/// Everything in the list of a service that is not for chatting.
fn chats(id: &str) -> bool {
    let m = id.to_lowercase();
    ![
        "embed", "whisper", "tts", "-image", "image-", "guard", "rerank", "live", "audio", "veo", "imagen", "lyria",
        "ocr", "moderation", "transcribe", "aqa", "robotics", "computer-use", "safety", "reward", "parse", "bge",
        "speech", "voxtral", "flux", "diffusion", "deplot", "nv-", "safeguard", "retriev",
    ]
    .iter()
    .any(|w| m.contains(w))
}

/// Puts the models in order, the best for a chat first.
fn sort(k: &Known, mut all: Vec<Named>) -> Vec<Named> {
    all.retain(|m| m.id.ends_with(k.only) && chats(&m.id));
    let rank = |m: &Named| k.prefer.iter().position(|p| m.id.contains(p)).unwrap_or(99);
    all.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.id.cmp(&b.id)));
    all.dedup_by(|a, b| a.id == b.id);
    all.truncate(120);
    all
}

fn plain_error(name: &str, status: u16) -> String {
    match status {
        401 | 403 => format!("{name} did not accept this key. Check that you copied all of it."),
        402 => format!("{name} wants a payment method before it answers."),
        429 => format!("The free limit of {name} is used up for now. Try again later."),
        n => format!("{name} does not answer ({n}). Try again later."),
    }
}

impl Core {
    fn joined(&self, kind: Kind) -> Vec<Joined> {
        let is = |j: &Joined| known(&j.id).is_some_and(|k| k.kind == kind);
        self.settings().services.into_iter().filter(is).collect()
    }

    pub fn services(&self) -> Vec<ServiceView> {
        let s = self.settings();
        KNOWN
            .iter()
            .map(|k| ServiceView {
                known: *k,
                joined: s.services.iter().find(|j| j.id == k.id).cloned(),
                resting: self.rest.left(k.id).map(|d| d.as_secs()),
            })
            .collect()
    }

    /// Joins a service after it accepted the key.
    pub async fn join_service(&self, id: &str, key: Option<String>, url: Option<String>) -> Result<()> {
        let k = known(id).context("Lumus does not know this service")?;
        let key = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
        let old = self.vault.get(&secret(id));
        let key = key.or_else(|| old.clone());
        ensure!(key.is_some() || k.keys.is_empty() || k.own_address, "Paste the key first.");
        let own = url.map(|u| u.trim().trim_end_matches('/').to_string()).filter(|u| !u.is_empty() && k.own_address);
        if let Some(u) = &own {
            crate::connect::check_url(u)?;
        }
        let models = self.ask_models(k, own.as_deref(), key.as_deref()).await?;
        ensure!(!models.is_empty(), "{} has nothing that Lumus can use with this key.", k.name);
        if let Some(key) = &key {
            self.vault.set(&secret(id), Some(key))?;
        }
        self.rest.fine(id);
        let mut s = self.settings();
        let had = s.services.iter().position(|j| j.id == id);
        let picked = had
            .map(|i| s.services[i].model.clone())
            .filter(|m| models.iter().any(|x| x.id == *m))
            .unwrap_or_else(|| models[0].id.clone());
        let new = Joined { id: id.into(), model: picked, models, url: own };
        match had {
            Some(i) => s.services[i] = new,
            None => {
                s.services.push(new);
                // The first voice from a service is the one the user wants to hear.
                if k.kind == Kind::Voice {
                    s.speech = Some(format!("cloud:{id}"));
                }
            }
        }
        self.set_settings(s).await
    }

    pub async fn leave_service(&self, id: &str) -> Result<()> {
        self.vault.set(&secret(id), None)?;
        self.rest.fine(id);
        let mut s = self.settings();
        s.services.retain(|j| j.id != id);
        let own = format!("cloud:{id}");
        let chat_left = s.services.iter().any(|j| known(&j.id).is_some_and(|k| k.kind == Kind::Chat));
        let gone = |m: &mut Option<String>| {
            if m.as_deref() == Some(&own) || (!chat_left && m.as_deref() == Some(ID)) {
                *m = None;
            }
        };
        [&mut s.conductor, &mut s.coder, &mut s.speech, &mut s.team_lead, &mut s.sizes.quick, &mut s.sizes.strong, &mut s.live.model]
            .into_iter()
            .for_each(gone);
        let stays = |m: &String| *m != own && (chat_left || m != ID);
        s.compare.retain(stays);
        s.team_helpers.retain(stays);
        if !chat_left {
            s.cloud = Use::Picked;
        }
        self.set_settings(s).await
    }

    pub async fn pick_service_model(&self, id: &str, model: &str) -> Result<()> {
        let mut s = self.settings();
        let j = s.services.iter_mut().find(|j| j.id == id).context("This service is not connected")?;
        ensure!(j.models.iter().any(|m| m.id == model), "This service does not have that");
        j.model = model.into();
        self.set_settings(s).await
    }

    async fn ask_models(&self, k: &Known, own: Option<&str>, key: Option<&str>) -> Result<Vec<Named>> {
        let get = |url: String| {
            let r = self.web(&url).get(url).timeout(Duration::from_secs(25));
            match (key, k.id) {
                (Some(key), "elevenlabs") => r.header("xi-api-key", key),
                (Some(key), _) => r.bearer_auth(key),
                _ => r,
            }
        };
        let ask = async |url: String| -> Result<Value> {
            let r = get(url).send().await.with_context(|| format!("{} cannot be reached. Check your internet connection.", k.name))?;
            let s = r.status();
            // Google answers a wrong key like a wrong request.
            ensure!(s.is_success(), plain_error(k.name, if s.as_u16() == 400 { 401 } else { s.as_u16() }));
            r.json().await.with_context(|| format!("{} gave an answer that Lumus does not understand.", k.name))
        };
        let named = |v: &Value, id: &str| -> Vec<Named> {
            let text = |x: &Value| x.as_str().unwrap_or("").to_string();
            let row = |x: &Value| Named { id: text(&x[id]), name: text(&x["name"]) };
            v.as_array().into_iter().flatten().map(row).filter(|n| !n.id.is_empty()).collect()
        };
        match k.id {
            "elevenlabs" => {
                let v = ask(format!("{}/v2/voices?page_size=100", k.url)).await?;
                Ok(named(&v["voices"], "voice_id"))
            }
            "fish" => {
                // The list is open to everybody, so the key is checked where it matters.
                ask(format!("{}/wallet/self/api-credit", k.url)).await?;
                let v = ask(format!("{}/model?page_size=40&language=en&sort_by=task_count", k.url)).await?;
                let mut all: Vec<Named> = v["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|x| Named {
                        id: x["_id"].as_str().unwrap_or("").into(),
                        name: x["title"].as_str().unwrap_or("").chars().take(60).collect(),
                    })
                    .filter(|n| !n.id.is_empty())
                    .collect();
                all.insert(0, Named { id: "default".into(), name: "Its usual voice".into() });
                Ok(all)
            }
            _ => {
                let base = own.unwrap_or(k.url);
                let v = ask(format!("{base}/models")).await?;
                let mut all = named(if v.is_array() { &v } else { &v["data"] }, "id");
                if all.is_empty() {
                    all = named(&v["models"], "name");
                }
                for m in &mut all {
                    m.id = m.id.trim_start_matches("models/").to_string();
                    m.name.clear();
                }
                let all = sort(k, all);
                // An open list says nothing about the key, so a tiny question does.
                if let ("openrouter" | "nvidia" | "sambanova" | "ollama", Some(key), Some(m)) = (k.id, key, all.first()) {
                    let body = json!({"model": m.id, "messages": [{"role": "user", "content": "Hi"}], "max_tokens": 1});
                    let r = self.http.post(format!("{base}/chat/completions")).bearer_auth(key).json(&body);
                    if let Ok(r) = r.timeout(Duration::from_secs(40)).send().await {
                        ensure!(!matches!(r.status().as_u16(), 401 | 403), plain_error(k.name, 401));
                    }
                }
                Ok(all)
            }
        }
    }

    /// A system proxy cannot reach a program on this PC.
    fn web(&self, url: &str) -> &reqwest::Client {
        if url.starts_with("http://") {
            &self.local
        } else {
            &self.http
        }
    }

    // ---- as models ----

    /// The services as models. Nothing about them is on the disk.
    pub(crate) fn cloud_models(&self) -> Vec<Model> {
        let all = self.joined(Kind::Chat);
        let mut out = vec![];
        if all.len() > 1 {
            let names: Vec<&str> = all.iter().filter_map(|j| known(&j.id)).map(|k| k.name).collect();
            out.push(model(ID, "Free services", &format!("Asks {} and moves on when one has had enough.", names.join(", ")), all.iter().any(|j| sees(&j.model)), Role::Chat));
        }
        for j in &all {
            let Some(k) = known(&j.id) else { continue };
            out.push(model(&format!("cloud:{}", j.id), k.name, &format!("{} over the internet.", j.model), sees(&j.model), Role::Chat));
        }
        out
    }

    pub(crate) fn cloud_voices(&self) -> Vec<Model> {
        self.joined(Kind::Voice)
            .iter()
            .filter_map(|j| {
                let k = known(&j.id)?;
                Some(model(&format!("cloud:{}", j.id), k.name, "Reads aloud over the internet.", false, Role::Speech))
            })
            .collect()
    }

    pub(crate) fn cloud_model(&self, id: &str) -> Option<Model> {
        if !is_cloud(id) {
            return None;
        }
        let all = self.cloud_models();
        // With one service left, "whichever has room" is that one.
        let one = (id == ID && all.len() == 1).then(|| Model { id: ID.into(), ..all[0].clone() });
        one.or_else(|| all.into_iter().find(|m| m.id == id))
    }

    /// What answers when questions may leave this PC.
    pub(crate) fn cloud_for(&self, when: Use) -> Option<Model> {
        (self.settings().cloud == when).then(|| self.cloud_model(ID)).flatten()
    }

    pub(crate) async fn lease_cloud(self: &Arc<Self>, m: &Model) -> Result<crate::stage::Lease> {
        let r = self.cloud_relay.get_or_try_init(|| relay(self)).await?;
        let info = crate::remote::Info {
            model: m.name.clone(),
            context: CONTEXT,
            vision: m.files.iter().any(|f| f.kind == FileKind::Vision),
            gpu: None,
            idle: 0.0,
        };
        let l = Loaded::elsewhere(&m.id, &info, r.url.clone(), r.key.clone());
        let slot = Arc::new(tokio::sync::RwLock::new(Some(l)));
        Ok(tokio::sync::OwnedRwLockReadGuard::map(slot.read_owned().await, |s| s.as_ref().expect("just made")))
    }

    // ---- voices ----

    /// Has a service read a text aloud. Gives back a WAV file.
    pub(crate) async fn cloud_speech(&self, id: &str, text: &str) -> Result<(Vec<u8>, String)> {
        let id = id.trim_start_matches("cloud:");
        let k = known(id).context("Lumus does not know this voice")?;
        let j = self.joined(Kind::Voice).into_iter().find(|j| j.id == id).context("This voice is not connected")?;
        let key = self.vault.get(&secret(id)).with_context(|| format!("{} needs its key again. Add it on the Connectors page.", k.name))?;
        let r = if id == "elevenlabs" {
            self.http
                .post(format!("{}/v1/text-to-speech/{}?output_format=wav_24000", k.url, j.model))
                .header("xi-api-key", key)
                .json(&json!({"text": text}))
        } else {
            let mut body = json!({"text": text, "format": "wav", "sample_rate": 24000});
            if j.model != "default" {
                body["reference_id"] = json!(j.model);
            }
            self.http.post(format!("{}/v1/tts", k.url)).bearer_auth(key).header("model", "s3-pro-free").json(&body)
        };
        let r = r
            .timeout(Duration::from_secs(180))
            .send()
            .await
            .with_context(|| format!("{} cannot be reached. Check your internet connection.", k.name))?;
        let s = r.status().as_u16();
        if s != 200 {
            let t = r.text().await.unwrap_or_default();
            tracing::warn!("{id} refused to read: {s} {}", crate::tools::shorten(&t, 300));
            bail!(match s {
                401 if t.contains("quota") => plain_error(k.name, 429),
                400 | 422 => format!("{} cannot read this text with this voice. Pick another voice on the Connectors page.", k.name),
                s => plain_error(k.name, s),
            });
        }
        let name = j.models.iter().find(|m| m.id == j.model).map(|m| m.name.clone()).unwrap_or_default();
        Ok((r.bytes().await?.to_vec(), format!("{} ({name})", k.name)))
    }
}

fn model(id: &str, name: &str, summary: &str, vision: bool, role: Role) -> Model {
    let eye = ModelFile { repo: "cloud/service".into(), path: "cloud".into(), kind: FileKind::Vision, size: 0 };
    Model {
        id: id.into(),
        name: name.into(),
        maker: "On the internet".into(),
        summary: summary.into(),
        roles: if role == Role::Chat { vec![Role::Chat, Role::Code] } else { vec![role] },
        uncensored: false,
        license: String::new(),
        params: String::new(),
        moe: false,
        max_context: CONTEXT,
        files: vision.then_some(eye).into_iter().collect(),
        image: None,
        custom: false,
        external_path: None,
        looped: false,
        needs: None,
    }
}

// ---- the relay ----

type Shared = (std::sync::Weak<Core>, String);

/// Listens on this PC only, for the app itself.
async fn relay(core: &Arc<Core>) -> Result<crate::remote::Relay> {
    let l = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let url = format!("http://{}", l.local_addr()?);
    let key = crate::settings::new_token();
    let app = Router::new()
        .fallback(pass)
        .layer(axum::extract::DefaultBodyLimit::max(64 << 20))
        .with_state((Arc::downgrade(core), key.clone()));
    tokio::spawn(async move { axum::serve(l, app).await });
    Ok(crate::remote::Relay { url, key })
}

fn error(s: StatusCode, msg: &str) -> Response {
    let v = json!({"type": "error", "error": {"type": "api_error", "message": msg}});
    (s, axum::Json(v)).into_response()
}

/// Services refuse a request with anything in it that they do not know.
fn clean(body: &Value, model: &str, service: &str) -> Value {
    let mut out = json!({"model": model});
    for k in ["messages", "stream", "temperature", "top_p", "max_tokens", "stop", "tools", "tool_choice", "response_format"] {
        if let Some(v) = body.get(k).filter(|v| !v.is_null()) {
            out[k] = v.clone();
        }
    }
    if let Some(all) = out["messages"].as_array_mut() {
        for m in all {
            if m["role"] == "assistant" && m["tool_calls"].is_array() && m["content"] == "" {
                m["content"] = Value::Null;
            }
        }
    }
    let effort = body["chat_template_kwargs"]["reasoning_effort"].as_str();
    if let (Some(e), "groq" | "google" | "ollama") = (effort, service) {
        out["reasoning_effort"] = json!(e);
    }
    out
}

/// The least a service has to understand.
fn simpler(mut body: Value) -> Value {
    llm::ask_in_words(&mut body);
    if let Some(o) = body.as_object_mut() {
        ["reasoning_effort", "temperature", "top_p", "stop"].iter().for_each(|k| {
            o.remove(*k);
        });
    }
    body
}

fn has_pictures(body: &Value) -> bool {
    let all = body["messages"].as_array().into_iter().flatten();
    all.flat_map(|m| m["content"].as_array().into_iter().flatten()).any(|p| p["type"] == "image_url")
}

fn wait_for(h: &reqwest::header::HeaderMap) -> Option<Duration> {
    let s = h.get("retry-after")?.to_str().ok()?.trim().parse::<f64>().ok()?;
    (0.0..1e6).contains(&s).then(|| Duration::from_secs_f64(s + 1.0))
}

fn order(s: &Settings, want: &str, pictures: bool) -> Vec<Joined> {
    let mut all: Vec<Joined> = s
        .services
        .iter()
        .filter(|j| known(&j.id).is_some_and(|k| k.kind == Kind::Chat))
        .filter(|j| want == ID || want == format!("cloud:{}", j.id))
        .cloned()
        .collect();
    if pictures && all.iter().any(|j| sees(&j.model)) {
        all.retain(|j| sees(&j.model));
    }
    all
}

async fn pass(State((core, key)): State<Shared>, req: Request) -> Response {
    let h = req.headers();
    let auth = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
    if !crate::gateway::is_local_host(h) || auth != Some(&format!("Bearer {key}")) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if req.uri().path() != "/v1/chat/completions" {
        return error(StatusCode::NOT_FOUND, "The free services only answer chats. Pick a model on this PC for this.");
    }
    let Ok(body) = axum::body::to_bytes(req.into_body(), 64 << 20).await else {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "This request is too big.");
    };
    let Ok(body) = serde_json::from_slice::<Value>(&body) else {
        return error(StatusCode::BAD_REQUEST, "The request is not valid JSON.");
    };
    let Some(core) = core.upgrade() else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let all = order(&core.settings(), body["model"].as_str().unwrap_or(ID), has_pictures(&body));
    if all.is_empty() {
        return error(StatusCode::BAD_GATEWAY, "No free service is connected. Add one on the Connectors page.");
    }
    let mut why = String::new();
    // Those that said they are full come last. Their guess may have been too careful.
    let (ready, tired): (Vec<_>, Vec<_>) = all.into_iter().partition(|j| core.rest.left(&j.id).is_none());
    let soon = |j: &Joined| core.rest.left(&j.id).is_none_or(|d| d < Duration::from_secs(20));
    let tired: Vec<Joined> = tired.into_iter().filter(soon).collect();
    for j in ready.iter().chain(&tired) {
        match ask(&core, j, &body).await {
            Ok(r) => return r,
            Err(m) => {
                tracing::warn!("{}: {m}", j.id);
                why = m;
            }
        }
    }
    if why.is_empty() {
        why = "All of your free services have reached their limit for now.".into();
    }
    match here(&core, body).await {
        Ok(r) => r,
        Err(e) => {
            tracing::info!("nothing on this PC to go on with: {e:#}");
            error(StatusCode::SERVICE_UNAVAILABLE, &why)
        }
    }
}

/// None of them answers, so a model on this PC does.
fn here(core: &Arc<Core>, body: Value) -> futures_util::future::BoxFuture<'_, Result<Response>> {
    // In a box, as loading a model can itself lead to this relay.
    Box::pin(go_on_here(core, body))
}

async fn go_on_here(core: &Arc<Core>, mut body: Value) -> Result<Response> {
    let m = core.pick_here(Role::Chat)?;
    let l = core.load(Role::Chat, Some(&m.id), None).await?;
    body["model"] = json!(l.model);
    if l.lanes > 1 {
        body["id_slot"] = json!(crate::speed::Lane::Work as u32);
    }
    let r = core.local.post(format!("{}/v1/chat/completions", l.url)).bearer_auth(&l.key).json(&body).send().await?;
    let status = r.status().as_u16();
    let kind = r.headers().get(header::CONTENT_TYPE).cloned();
    let mut out = Response::builder().status(status).header(BY, plain(&m.name));
    if let Some(v) = kind {
        out = out.header(header::CONTENT_TYPE, v);
    }
    let body = async_stream::stream! {
        // Nobody may take the model away while it answers.
        let _held = l;
        let mut s = r.bytes_stream();
        while let Some(b) = futures_util::StreamExt::next(&mut s).await {
            yield b;
        }
    };
    Ok(out.body(Body::from_stream(body))?)
}

/// Names go into a header, which takes only simple letters.
fn plain(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').collect()
}

async fn ask(core: &Arc<Core>, j: &Joined, body: &Value) -> Result<Response, String> {
    let Some(k) = known(&j.id) else {
        return Err("unknown service".into());
    };
    let url = format!("{}/chat/completions", j.url.as_deref().unwrap_or(k.url));
    let key = core.vault.get(&secret(&j.id));
    if key.is_none() && !k.keys.is_empty() && !k.own_address {
        return Err(format!("{} needs its key again. Add it on the Connectors page.", k.name));
    }
    let mut send = clean(body, &j.model, &j.id);
    let mut simple = false;
    let r = loop {
        let mut r = core.web(&url).post(&url).json(&send);
        if let Some(key) = &key {
            r = r.bearer_auth(key);
        }
        // Until the first word. After that it may take as long as it likes.
        let r = tokio::time::timeout(Duration::from_secs(60), r.send()).await;
        let Ok(Ok(r)) = r else {
            core.rest.tire(&j.id, Some(Duration::from_secs(45)));
            return Err(format!("{} cannot be reached right now.", k.name));
        };
        let s = r.status().as_u16();
        if s == 200 {
            break r;
        }
        let said = wait_for(r.headers());
        let t = r.text().await.unwrap_or_default();
        tracing::warn!("{} refused a question: {s} {}", j.id, crate::tools::shorten(&t, 300));
        if matches!(s, 400 | 422) && !simple {
            simple = true;
            send = simpler(send);
            continue;
        }
        if t.contains("Quota") || t.contains("quota") || matches!(s, 402 | 429 | 500..=599) {
            core.rest.tire(&j.id, said);
        } else if matches!(s, 401 | 403) {
            core.rest.tire(&j.id, Some(Duration::from_secs(600)));
        }
        return Err(match s {
            400 | 413 | 422 => format!("This chat is too long or not suited for {}.", k.name),
            s => plain_error(k.name, s),
        });
    };
    core.rest.fine(&j.id);
    let kind = r.headers().get(header::CONTENT_TYPE).cloned();
    let mut out = Response::builder().status(200).header(BY, plain(&format!("{} ({})", k.name, j.model)));
    if let Some(v) = kind {
        out = out.header(header::CONTENT_TYPE, v);
    }
    out.body(Body::from_stream(r.bytes_stream())).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_good_chat_models_first() {
        let n = |s: &str| Named { id: s.into(), name: String::new() };
        let k = known("groq").unwrap();
        let v = sort(k, ["whisper-large-v3", "llama-3.3-70b", "openai/gpt-oss-20b", "openai/gpt-oss-120b"].map(n).to_vec());
        assert_eq!(v.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["openai/gpt-oss-120b", "openai/gpt-oss-20b", "llama-3.3-70b"]);
        let k = known("openrouter").unwrap();
        let v = sort(k, ["a/paid", "b/cheap:free", "google/gemma-4-31b-it:free"].map(n).to_vec());
        assert_eq!(v[0].id, "google/gemma-4-31b-it:free");
        assert_eq!(v.len(), 2, "never one that costs money");
    }

    #[test]
    fn sends_only_what_they_understand() {
        let b = json!({"model": "cloud", "messages": [{"role": "system", "content": "s"}], "id_slot": 1, "thinking_budget_tokens": 9,
            "chat_template_kwargs": {"enable_thinking": false, "reasoning_effort": "low"}, "stream": true,
            "response_format": {"type": "json_schema", "json_schema": {"schema": {"type": "object", "properties": {"a": {"type": "string"}}}}}});
        let c = clean(&b, "m", "groq");
        assert_eq!(c["model"], "m");
        assert_eq!(c["reasoning_effort"], "low");
        assert!(c.get("id_slot").is_none() && c.get("chat_template_kwargs").is_none());
        let s = simpler(c);
        assert!(s.get("response_format").is_none() && s.get("reasoning_effort").is_none());
        assert!(s["messages"][0]["content"].as_str().unwrap().contains("\"a\": \"text\""));
    }

    #[test]
    fn rests_longer_each_time() {
        let r = Rest::default();
        assert!(r.left("a").is_none());
        r.tire("a", None);
        assert!(r.left("a").unwrap() <= Duration::from_secs(30));
        r.tire("a", None);
        assert!(r.left("a").unwrap() > Duration::from_secs(100));
        r.fine("a");
        assert!(r.left("a").is_none());
    }

    #[test]
    fn every_address_is_safe() {
        for k in KNOWN {
            assert!(crate::connect::check_url(k.url).is_ok(), "{}", k.id);
            assert!(k.keys.is_empty() || k.keys.starts_with("https://"), "{}", k.id);
        }
    }
}
