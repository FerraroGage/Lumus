use crate::catalog::{Fit, Role};
use crate::paths::{write_atomic, Paths};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Part {
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    /// Which specialist took over, shown as a line in the chat.
    Handoff {
        to: String,
        model: String,
    },
    /// One helper's share of a job that a lead model divided up.
    Step {
        title: String,
        job: String,
        model: String,
        /// running | done | failed
        status: String,
        #[serde(default)]
        output: String,
    },
    Tool {
        id: String,
        name: String,
        title: String,
        /// running | waiting | done | failed | denied
        status: String,
        #[serde(default)]
        output: String,
        #[serde(default)]
        diff: Option<String>,
    },
    /// A picture, video or recording; `ImageInfo::kind` says which.
    Image(ImageInfo),
    /// Asks whether to download a model the request needs.
    Offer {
        role: Role,
        /// waiting | downloading | done | declined
        status: String,
        options: Vec<Choice>,
        #[serde(default)]
        chosen: Option<String>,
        /// What to carry on with once the model is here. Empty when the user only asked for a model.
        #[serde(default)]
        plan: Option<Plan>,
    },
    /// Something the model wants to know from the user before it goes on.
    Question {
        id: String,
        /// waiting | done | skipped
        status: String,
        asks: Vec<Ask>,
    },
    Attachment {
        name: String,
        kind: String,
        path: PathBuf,
    },
    Error {
        text: String,
        hint: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    pub question: String,
    /// Ready answers to pick from. The user can always write their own.
    #[serde(default)]
    pub options: Vec<String>,
    /// More than one may be picked.
    #[serde(default)]
    pub many: bool,
    #[serde(default)]
    pub answer: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ImageInfo {
    #[serde(default)]
    pub kind: MediaKind,
    pub path: PathBuf,
    pub prompt: String,
    pub negative: String,
    pub model: String,
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub seed: i64,
    #[serde(default)]
    pub created: i64,
    /// Length of a video or recording.
    #[serde(default)]
    pub seconds: f32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    #[default]
    Image,
    Video,
    Audio,
}

impl MediaKind {
    pub fn word(self) -> &'static str {
        match self {
            MediaKind::Image => "picture",
            MediaKind::Video => "video",
            MediaKind::Audio => "recording",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub size: u64,
    pub fit: Fit,
    pub uncensored: bool,
}

/// Where a request goes and what goes with it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Plan {
    pub route: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub shape: String,
    #[serde(default)]
    pub hard: bool,
    #[serde(default)]
    pub seconds: u32,
    #[serde(default)]
    pub voice: String,
    /// For questions about models: which kind, and whether an uncensored one was asked for.
    #[serde(default)]
    pub model_kind: String,
    /// Which connector, for the route of that name.
    #[serde(default)]
    pub connector: String,
    #[serde(default)]
    pub uncensored: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub role: String,
    pub parts: Vec<Part>,
    pub created: i64,
    #[serde(default)]
    pub model: Option<String>,
    /// Files this turn changed. Not empty means it can be undone.
    #[serde(default)]
    pub changed: Vec<String>,
    #[serde(default)]
    pub undone: bool,
}

impl Message {
    pub fn text(&self) -> String {
        self.parts
            .iter()
            .filter_map(|p| {
                if let Part::Text { text } = p {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub project: Option<PathBuf>,
    pub created: i64,
    pub updated: i64,
    pub messages: Vec<Message>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatInfo {
    pub id: String,
    pub title: String,
    pub project: Option<PathBuf>,
    pub updated: i64,
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Ids become file names, so anything else is refused.
pub fn valid_id(id: &str) -> Result<()> {
    anyhow::ensure!(
        !id.is_empty()
            && id.len() <= 64
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "invalid id"
    );
    Ok(())
}

pub fn save_chat(paths: &Paths, chat: &Chat) -> Result<()> {
    valid_id(&chat.id)?;
    write_atomic(
        &paths.chats().join(format!("{}.json", chat.id)),
        &serde_json::to_vec(chat)?,
    )?;
    Ok(())
}

pub fn load_chat(paths: &Paths, id: &str) -> Result<Chat> {
    valid_id(id)?;
    let b = std::fs::read(paths.chats().join(format!("{id}.json")))
        .context("This chat no longer exists")?;
    Ok(serde_json::from_slice(&b)?)
}

pub fn delete_chat(paths: &Paths, id: &str) -> Result<()> {
    let chat = load_chat(paths, id)?;
    for m in &chat.messages {
        if valid_id(&m.id).is_ok() {
            let _ = std::fs::remove_dir_all(paths.backups().join(&m.id));
        }
        for p in &m.parts {
            if let Part::Attachment { path, .. } = p {
                if path.starts_with(paths.attachments()) {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }
    std::fs::remove_file(paths.chats().join(format!("{id}.json")))?;
    Ok(())
}

pub fn list_chats(paths: &Paths) -> Vec<ChatInfo> {
    let Ok(rd) = std::fs::read_dir(paths.chats()) else {
        return vec![];
    };
    let mut v: Vec<ChatInfo> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice::<Chat>(&std::fs::read(e.path()).ok()?).ok())
        .map(|c| ChatInfo {
            id: c.id,
            title: c.title,
            project: c.project,
            updated: c.updated,
        })
        .collect();
    v.sort_by_key(|c| std::cmp::Reverse(c.updated));
    v
}
