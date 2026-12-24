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
    pub idle_minutes: u32,
    pub gateway_port: u16,
    pub gateway_token: String,
    pub hf_token: String,
    pub check_updates: bool,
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
            idle_minutes: 15,
            gateway_port: 4517,
            gateway_token: String::new(),
            hf_token: String::new(),
            check_updates: true,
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
