use crate::catalog::{Fit, Role};
use crate::paths::{write_atomic, Paths};
use anyhow::{Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::SystemTime;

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
    /// Id of the model that has to answer, when the user named one.
    #[serde(default)]
    pub model: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<Stats>,
}

/// How quick an answer was.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Stats {
    /// Until the first word, in seconds.
    pub first: f32,
    pub seconds: f32,
    /// Words, or pieces of them, that were written, and how many each second.
    pub tokens: u32,
    pub speed: f32,
}

impl Message {
    pub fn new(role: &str, parts: Vec<Part>) -> Self {
        Self {
            id: crate::settings::new_id(),
            role: role.into(),
            parts,
            created: now(),
            model: None,
            changed: vec![],
            undone: false,
            stats: None,
        }
    }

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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub project: Option<PathBuf>,
    pub created: i64,
    pub updated: i64,
    #[serde(default)]
    pub pinned: bool,
    pub messages: Vec<Message>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatInfo {
    pub id: String,
    pub title: String,
    pub project: Option<PathBuf>,
    pub updated: i64,
    pub pinned: bool,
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

/// Only what the list shows. Skipping the messages makes a long history open many times faster.
#[derive(Deserialize)]
struct Head {
    id: String,
    title: String,
    project: Option<PathBuf>,
    updated: i64,
    #[serde(default)]
    pinned: bool,
}

type Heads = HashMap<PathBuf, ((SystemTime, u64), ChatInfo)>;

fn files(paths: &Paths) -> Vec<(PathBuf, (SystemTime, u64))> {
    let rd = std::fs::read_dir(paths.chats()).into_iter().flatten().flatten();
    rd.filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((e.path(), (m.modified().ok()?, m.len())))
        })
        .collect()
}

pub fn list_chats(paths: &Paths) -> Vec<ChatInfo> {
    // A chat that did not change since the last time is not read again.
    static KNOWN: Mutex<Option<Heads>> = Mutex::new(None);
    let now = files(paths);
    let mut lock = KNOWN.lock();
    let known = lock.get_or_insert_with(HashMap::new);
    let fresh = |f: &(PathBuf, (SystemTime, u64))| known.get(&f.0).is_none_or(|k| k.0 != f.1);
    let new: Vec<_> = now.iter().filter(|f| fresh(f)).cloned().collect();
    let read = |f: &(PathBuf, (SystemTime, u64))| {
        let c: Head = serde_json::from_slice(&std::fs::read(&f.0).ok()?).ok()?;
        let i = ChatInfo {
            id: c.id,
            title: c.title,
            project: c.project,
            updated: c.updated,
            pinned: c.pinned,
        };
        Some((f.0.clone(), (f.1, i)))
    };
    let at_once = std::thread::available_parallelism().map_or(2, |n| n.get()).min(8);
    let each = new.len().div_ceil(at_once).max(16);
    let done: Vec<_> = std::thread::scope(|s| {
        let all: Vec<_> = new.chunks(each).map(|c| s.spawn(move || c.iter().filter_map(read).collect::<Vec<_>>())).collect();
        all.into_iter().filter_map(|h| h.join().ok()).flatten().collect()
    });
    known.extend(done);
    let mut v: Vec<ChatInfo> = now.iter().filter_map(|f| known.get(&f.0).map(|k| k.1.clone())).collect();
    let dir = paths.chats();
    known.retain(|p, _| !p.starts_with(&dir) || now.iter().any(|f| f.0 == *p));
    v.sort_by_key(|c| std::cmp::Reverse((c.pinned, c.updated)));
    v
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub id: String,
    pub title: String,
    pub updated: i64,
    /// The words around the place, empty when only the title fits.
    pub text: String,
}

/// Chats with all of these words somewhere, the newest first.
pub fn search_chats(paths: &Paths, ask: &str) -> Vec<Found> {
    let want: Vec<String> = ask.to_lowercase().split_whitespace().map(str::to_string).collect();
    if want.is_empty() {
        return vec![];
    }
    let mut out: Vec<Found> = vec![];
    for i in list_chats(paths) {
        let Ok(raw) = std::fs::read_to_string(paths.chats().join(format!("{}.json", i.id))) else {
            continue;
        };
        let title = i.title.to_lowercase();
        let low = raw.to_lowercase();
        // A quick look first; most chats end here without being taken apart.
        if !want.iter().all(|w| title.contains(w) || low.contains(&json_words(w))) {
            continue;
        }
        let Ok(c) = serde_json::from_str::<Chat>(&raw) else {
            continue;
        };
        let texts: Vec<String> = c.messages.iter().map(Message::text).collect();
        let all = texts.join("\n").to_lowercase();
        if !want.iter().all(|w| title.contains(w) || all.contains(w)) {
            continue;
        }
        let hit = texts.iter().find_map(|t| around(t, &want));
        out.push(Found {
            id: i.id,
            title: i.title,
            updated: i.updated,
            text: hit.unwrap_or_default(),
        });
        if out.len() >= 40 {
            break;
        }
    }
    out
}

/// The way a word stands in the file.
fn json_words(w: &str) -> String {
    let s = serde_json::to_string(w).unwrap_or_default();
    s.trim_matches('"').to_string()
}

fn around(text: &str, want: &[String]) -> Option<String> {
    let line = text.lines().find(|l| {
        let l = l.to_lowercase();
        want.iter().any(|w| l.contains(w))
    })?;
    let low = line.to_lowercase();
    let at = want.iter().filter_map(|w| low.find(w.as_str())).min()?;
    let skip = low[..at].chars().count().saturating_sub(40);
    let cut: String = line.chars().skip(skip).take(140).collect();
    Some(format!("{}{}", if skip > 0 { "…" } else { "" }, cut.trim()))
}

/// The whole chat as Markdown.
pub fn as_markdown(c: &Chat) -> String {
    let mut out = format!("# {}\n", c.title);
    for m in &c.messages {
        let who = match m.role.as_str() {
            "user" => "You".to_string(),
            _ => m.model.clone().unwrap_or("Lumus".into()),
        };
        out.push_str(&format!("\n## {who}\n"));
        for p in &m.parts {
            match p {
                Part::Text { text } if !text.trim().is_empty() => out.push_str(&format!("\n{}\n", text.trim())),
                Part::Attachment { name, .. } => out.push_str(&format!("\n*Attached: {name}*\n")),
                Part::Image(i) => out.push_str(&format!("\n*Made a {}: {}*\n\n`{}`\n", i.kind.word(), i.prompt.trim(), i.path.display())),
                Part::Step { title, output, .. } => out.push_str(&format!("\n### {title}\n\n{}\n", output.trim())),
                Part::Question { asks, .. } => {
                    for a in asks {
                        out.push_str(&format!("\n**{}**\n\n{}\n", a.question, a.answer));
                    }
                }
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, title: &str, text: &str) -> Chat {
        Chat {
            id: id.into(),
            title: title.into(),
            project: None,
            created: 1,
            updated: 1,
            pinned: false,
            messages: vec![Message::new("user", vec![Part::Text { text: text.into() }])],
        }
    }

    #[test]
    fn lists_and_finds_chats() {
        let t = tempfile::tempdir().unwrap();
        let p = Paths::new(t.path().into()).unwrap();
        let mut a = chat("a", "Trip", "Where is the \"Blue Lagoon\"?\nIn Iceland, near the airport.");
        let mut b = chat("b", "Homework", "Solve x + 2 = 5");
        b.updated = 5;
        save_chat(&p, &a).unwrap();
        save_chat(&p, &b).unwrap();
        let ids = |v: Vec<ChatInfo>| v.into_iter().map(|c| c.id).collect::<String>();
        assert_eq!(ids(list_chats(&p)), "ba");
        a.pinned = true;
        a.title = "Iceland trip".into();
        save_chat(&p, &a).unwrap();
        let l = list_chats(&p);
        assert_eq!((l[0].id.as_str(), l[0].title.as_str()), ("a", "Iceland trip"));
        let f = search_chats(&p, "ICELAND airport");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].text, "In Iceland, near the airport.");
        assert_eq!(search_chats(&p, "\"blue")[0].id, "a");
        assert_eq!(search_chats(&p, "homework")[0].text, "");
        assert!(search_chats(&p, "messages").is_empty(), "never the names in the file");
        delete_chat(&p, "b").unwrap();
        assert_eq!(ids(list_chats(&p)), "a");
        assert!(as_markdown(&a).starts_with("# Iceland trip\n\n## You\n\nWhere is"));
    }
}
