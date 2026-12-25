use crate::connect::Connector;
use crate::paths::{write_atomic, Paths};
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    #[default]
    Auto,
    Vulkan,
    Cuda,
    Cpu,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum EditMode {
    #[default]
    Ask,
    Auto,
}

/// When a model may reason before it answers.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    #[default]
    Auto,
    Always,
    Never,
}

/// How to use a second graphics card. Without one this changes nothing.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Cards {
    /// One text model may spread over all cards.
    #[default]
    Share,
    /// Text stays on the best card while pictures and videos are made on the next one.
    Apart,
    One,
}

/// What the models may do in a chat. Checked where the work happens, not only in the prompt.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Can {
    pub edit_files: bool,
    pub run_commands: bool,
    pub draw: bool,
    pub film: bool,
    pub speak: bool,
    /// Rewrite its own system prompt when asked to. The user still sees and approves the new text.
    pub change_prompt: bool,
}

impl Default for Can {
    fn default() -> Self {
        Self {
            edit_files: true,
            run_commands: true,
            draw: true,
            film: true,
            speak: true,
            change_prompt: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub theme: String,
    pub models_dir: PathBuf,
    pub projects_dir: PathBuf,
    pub backend: Backend,
    pub conductor: Option<String>,
    pub coder: Option<String>,
    pub image: Option<String>,
    pub video: Option<String>,
    pub speech: Option<String>,
    /// Voice number used when nobody asks for a particular one.
    pub voice: u32,
    pub context: u32,
    pub claude_context: u32,
    pub edit_mode: EditMode,
    pub thinking: Thinking,
    pub instructions: String,
    /// The user's own system prompts. Empty means the built-in one.
    pub chat_prompt: String,
    pub code_prompt: String,
    pub can: Can,
    /// Let a lead model split big jobs between several models without being told to.
    pub team: bool,
    pub cards: Cards,
    /// Connectors the user added, and the ids of all that are turned on.
    pub connectors: Vec<Connector>,
    pub connected: Vec<String>,
    /// chrome | edge | firefox. Empty means the first one found.
    pub browser: Option<String>,
    /// Empty means the chat model.
    pub team_lead: Option<String>,
    /// Models the lead may use. Empty means all that are installed.
    pub team_helpers: Vec<String>,
    pub idle_minutes: u32,
    pub gateway_port: u16,
    pub gateway_token: String,
    pub hf_token: String,
    pub check_updates: bool,
    /// Looks for new models now and then, when the Models page is opened.
    pub find_models: bool,
    pub setup_done: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            models_dir: PathBuf::new(),
            projects_dir: Paths::projects_default(),
            backend: Backend::Auto,
            conductor: None,
            coder: None,
            image: None,
            video: None,
            speech: None,
            voice: 1,
            context: 32768,
            claude_context: 65536,
            edit_mode: EditMode::Ask,
            thinking: Thinking::Auto,
            instructions: String::new(),
            chat_prompt: String::new(),
            code_prompt: String::new(),
            can: Can::default(),
            team: false,
            cards: Cards::Share,
            connectors: vec![],
            connected: vec![],
            browser: None,
            team_lead: None,
            team_helpers: vec![],
            idle_minutes: 15,
            gateway_port: 4517,
            gateway_token: String::new(),
            hf_token: String::new(),
            check_updates: true,
            find_models: true,
            setup_done: false,
        }
    }
}

impl Settings {
    pub fn load(paths: &Paths) -> Self {
        let mut s: Settings = match std::fs::read(paths.settings()) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
                tracing::warn!("settings.json could not be read, starting fresh: {e}");
                let _ = std::fs::rename(paths.settings(), paths.root.join("settings.broken.json"));
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };
        if s.models_dir.as_os_str().is_empty() {
            s.models_dir = paths.models_default();
        }
        if s.gateway_token.is_empty() {
            s.gateway_token = new_token();
        }
        s
    }

    pub fn save(&self, paths: &Paths) -> anyhow::Result<()> {
        write_atomic(&paths.settings(), &serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
}

pub fn new_token() -> String {
    let b: [u8; 24] = rand::rng().random();
    format!("pl-{}", hex::encode(b))
}

pub fn new_id() -> String {
    let b: [u8; 8] = rand::rng().random();
    hex::encode(b)
}
