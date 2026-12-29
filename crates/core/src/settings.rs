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

/// How long a model may think before it answers.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    #[default]
    Auto,
    #[serde(alias = "never")]
    Low,
    #[serde(alias = "always")]
    Medium,
    High,
}

impl Thinking {
    /// The most tokens to think with, where `auto` is what the job itself would ask for.
    pub fn budget(self, auto: u32, context: u32) -> u32 {
        let n = match self {
            Self::Auto => auto,
            Self::Low => 0,
            Self::Medium => auto.max(2048),
            Self::High => 8192,
        };
        n.min(context / 4)
    }
}

/// How to use a second graphics card. Without one this changes nothing.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Cards {
    /// Every text model spreads over all cards.
    #[default]
    Share,
    /// Each card holds a model of its own, so two can work at once. Only a model that is too
    /// big for one card spreads.
    Apart,
    /// Everything on the main card.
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

/// What needs no question first. Everything is off until the user says otherwise.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Free {
    pub commands: bool,
    pub prompt: bool,
    pub sites: bool,
    /// All of the above and whatever else would be asked.
    pub all: bool,
}

impl Free {
    pub fn covers(&self, tool: &str) -> bool {
        self.all
            || match tool {
                "run_command" => self.commands,
                "change_prompt" => self.prompt,
                "open_site" => self.sites,
                _ => false,
            }
    }
}

/// The voice that listens and uses the PC. Everything is off until the user turns it on.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Live {
    pub on: bool,
    /// Keeps the microphone on and waits for "Hey Lumus".
    pub wake: bool,
    /// Empty means the chat model.
    pub model: Option<String>,
}

/// A microphone or a speaker. The number changes when the web view forgets it, the name does not.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Device {
    pub id: String,
    pub name: String,
}

/// What Lumus listens with and speaks through.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Sound {
    /// Lumus looks for the microphone that hears the user. `mic` is then the one it found.
    pub auto: bool,
    /// Empty means what Windows uses.
    pub mic: Option<Device>,
    pub speaker: Option<Device>,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            auto: true,
            mic: None,
            speaker: None,
        }
    }
}

/// A small model answers what is easy, a big one what is hard.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Sizes {
    pub on: bool,
    /// Empty means that Lumus picks.
    pub quick: Option<String>,
    pub strong: Option<String>,
}

impl Default for Sizes {
    fn default() -> Self {
        Self {
            on: true,
            quick: None,
            strong: None,
        }
    }
}

/// A text the user can call up by typing a slash and its name.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Shortcut {
    pub name: String,
    pub text: String,
}

fn shortcuts() -> Vec<Shortcut> {
    [
        ("summarize", "Summarize this in a few short points, the most important first:\n\n"),
        ("explain", "Explain this simply, with one example from everyday life:\n\n"),
        ("quiz", "Quiz me on this. Ask one question at a time, wait for my answer, then tell me if it was right and why:\n\n"),
        ("flashcards", "Make flashcards from this as a table with two columns, question and answer:\n\n"),
        ("proofread", "Correct spelling and grammar in this text. Keep my words and my tone, and list what you changed:\n\n"),
        ("todo", "Turn this into a to-do list with the next step first:\n\n"),
    ]
    .map(|(n, t)| Shortcut {
        name: n.into(),
        text: t.into(),
    })
    .to_vec()
}

/// How the app looks and moves.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Look {
    /// Name of the colors.
    pub color: String,
    /// A color of the user's own for buttons and highlights, as #rrggbb.
    pub accent: Option<String>,
    /// serif | sans, for the answers.
    pub letters: String,
    /// How big everything is, in percent.
    pub size: u32,
    /// full | calm | off
    pub motion: String,
    /// The lamp on its cord in the corner.
    pub lamp: bool,
    /// How long an answer took and how quick it was, below each one.
    pub speed: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            color: "clay".into(),
            accent: None,
            letters: "serif".into(),
            size: 100,
            motion: "full".into(),
            lamp: true,
            speed: true,
        }
    }
}

/// A model with a character of its own: another model with a system prompt that goes before
/// everything that is said to it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct OwnModel {
    /// What other programs call it.
    pub id: String,
    pub name: String,
    /// The model behind it. Empty means whichever chats.
    pub base: Option<String>,
    pub prompt: String,
    /// None leaves it to the model.
    pub temperature: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub theme: String,
    pub look: Look,
    /// Enter sends a message. Otherwise it starts a new line and Ctrl+Enter sends.
    pub enter_sends: bool,
    /// Opens the last chat at the start, and not a new one.
    pub last_chat: bool,
    /// Reads every answer aloud as soon as it is done.
    pub read_answers: bool,
    /// The button of Lumus in the taskbar blinks when an answer is done in the background.
    pub blink: bool,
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
    pub free: Free,
    pub live: Live,
    pub sound: Sound,
    /// Files outside of projects may be used too. What holds keys or belongs to Windows stays shut.
    pub whole_pc: bool,
    /// Models may ask the user something and wait for the answer.
    pub ask_me: bool,
    /// Let a lead model split big jobs between several models without being told to.
    pub team: bool,
    pub cards: Cards,
    /// Id of the card to use first. Empty means the one with the most memory.
    pub main_card: Option<String>,
    /// Read the chosen models into spare memory ahead of time, so switching is quick.
    pub keep_ready: bool,
    /// Installed models up to this many gigabytes are read into memory too, after the chosen ones.
    pub ready_gb: u32,
    pub sizes: Sizes,
    /// Lets models guess several words ahead where they can.
    pub write_ahead: bool,
    /// Keeps chats in half the graphics memory, with a little less precision.
    pub small_memory: bool,
    /// Loads the model and reads the chat while the user still writes.
    pub get_ready: bool,
    /// Models may keep facts about the user for later chats.
    pub memory: bool,
    /// Folders and files the chat may look things up in.
    pub shelf: Vec<PathBuf>,
    pub shortcuts: Vec<Shortcut>,
    /// Models that answer when the user wants to compare. Empty means the first three.
    pub compare: Vec<String>,
    /// AI services on the internet the user joined, in the order they are asked.
    pub services: Vec<crate::services::Joined>,
    /// When questions may go there.
    pub cloud: crate::services::Use,
    /// Connectors the user added, and the ids of all that are turned on.
    pub connectors: Vec<Connector>,
    pub connected: Vec<String>,
    /// chrome | edge | firefox. Empty means the first one found.
    pub browser: Option<String>,
    /// The browser and the commands of the AI open their windows where nobody sees them.
    pub unseen: bool,
    /// Empty means the chat model.
    pub team_lead: Option<String>,
    /// Models the lead may use. Empty means all that are installed.
    pub team_helpers: Vec<String>,
    /// Address of a computer whose graphics card does the text work. Its key is with the sign-ins.
    pub remote_url: Option<String>,
    pub own_models: Vec<OwnModel>,
    /// The one that answers in the chat instead of plain Lumus.
    pub own: Option<String>,
    pub idle_minutes: u32,
    pub gateway_port: u16,
    /// Lets other devices in the same network in, with the key.
    pub network: bool,
    /// Answers on the port of Ollama in its language, for programs that only know that. Without
    /// a key, as Ollama has none, so never beyond this PC.
    pub ollama: bool,
    /// The app on a phone may use the models of this PC.
    pub phone: crate::phones::Phone,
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
            look: Look::default(),
            enter_sends: true,
            last_chat: true,
            read_answers: false,
            blink: true,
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
            free: Free::default(),
            live: Live::default(),
            sound: Sound::default(),
            whole_pc: false,
            ask_me: true,
            team: false,
            cards: Cards::Share,
            main_card: None,
            keep_ready: true,
            ready_gb: 8,
            sizes: Sizes::default(),
            write_ahead: true,
            small_memory: false,
            get_ready: true,
            memory: true,
            shelf: vec![],
            shortcuts: shortcuts(),
            compare: vec![],
            services: vec![],
            cloud: Default::default(),
            connectors: vec![],
            connected: vec![],
            browser: None,
            unseen: true,
            team_lead: None,
            team_helpers: vec![],
            remote_url: None,
            own_models: vec![],
            own: None,
            idle_minutes: 15,
            gateway_port: 4517,
            network: false,
            ollama: false,
            phone: Default::default(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effort_sets_the_time_to_think() {
        let of = |s: &str| serde_json::from_str::<Thinking>(s).unwrap();
        assert_eq!(of("\"high\"").budget(0, 65_536), 8192);
        assert_eq!(
            of("\"high\"").budget(0, 8192),
            2048,
            "leaves room to answer"
        );
        assert_eq!(of("\"low\"").budget(3072, 65_536), 0);
        assert_eq!(of("\"auto\"").budget(3072, 65_536), 3072);
        // What version 1.0 saved still works.
        assert_eq!(of("\"never\""), Thinking::Low);
        assert_eq!(of("\"always\"").budget(0, 65_536), 2048);
    }
}
