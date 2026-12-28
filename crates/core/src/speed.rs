//! How to start a text model so that it answers as quickly as this PC can: which options the
//! installed engine knows, what suits a model by its size, and what was measured.

use crate::catalog::{FileKind, Model};
use crate::downloads::HubFile;
use crate::engines::Installed;
use crate::gguf::Facts;
use crate::llm;
use crate::proc;
use crate::settings::Backend;
use crate::stage::Loaded;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

/// The choices that change the speed and nothing else.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Tune {
    /// Words the extra head guesses ahead, which the model then checks all at once. Zero is off.
    pub ahead: u32,
    /// How much of a text is read in one go. Zero leaves it to the engine.
    pub batch: u32,
    /// Keeps the chat in half the graphics memory.
    pub small_memory: bool,
    /// Keeps the experts that are used most on the card, for a model that does not fit.
    pub expert_cache: bool,
}

/// Places in the engine that each remember what they read last, so a side job does not make
/// the model forget the chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Chat = 0,
    /// Deciding who answers. The same long rules every time.
    Route = 1,
    /// Files, websites and everything else.
    Work = 2,
}
pub const LANES: u32 = 3;

/// What goes on the command line of the engine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Start {
    pub args: Vec<String>,
    pub lanes: u32,
}

impl Start {
    /// The way that always works.
    pub fn plain() -> Self {
        Self {
            args: vec!["-np".into(), "1".into()],
            lanes: 1,
        }
    }
}

/// Everything the installed engine says about its own options.
#[derive(Clone, Debug, Default)]
pub struct Flags(Arc<str>);

impl Flags {
    pub fn has(&self, word: &str) -> bool {
        self.0.contains(word)
    }
}

/// Asked once for each engine.
pub async fn flags(e: &Installed) -> Flags {
    type Known = HashMap<(PathBuf, String), Flags>;
    static KNOWN: tokio::sync::Mutex<Option<Known>> = tokio::sync::Mutex::const_new(None);
    let key = (e.exe.clone(), e.tag.clone());
    let mut known = KNOWN.lock().await;
    if let Some(f) = known.as_ref().and_then(|k| k.get(&key)) {
        return f.clone();
    }
    let mut cmd = Command::new(&e.exe);
    cmd.arg("--help").stdin(Stdio::null()).kill_on_drop(true);
    if let Some(d) = e.exe.parent() {
        cmd.current_dir(d);
    }
    proc::prepare(&mut cmd);
    let out = tokio::time::timeout(Duration::from_secs(20), cmd.output()).await;
    let Ok(Ok(o)) = out else {
        // Asked again with the next model. It may only have been slow this once.
        return Flags::default();
    };
    let all = [o.stdout, o.stderr].concat();
    let f = Flags(String::from_utf8_lossy(&all).into());
    known.get_or_insert_with(HashMap::new).insert(key, f.clone());
    f
}

/// A small file from the same maker that guesses ahead for the model.
fn is_draft(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    name.starts_with("mtp-") && name.ends_with(".gguf")
}

/// The one to get, out of everything in the folder of a model on Hugging Face.
pub fn draft_of(files: &[HubFile]) -> Option<&HubFile> {
    files
        .iter()
        .filter(|f| is_draft(&f.path) && f.more.is_empty())
        .min_by_key(|f| f.size)
}

/// The file that guesses ahead for this model, if it was downloaded.
pub fn draft(m: &Model, models_dir: &Path) -> Option<PathBuf> {
    if m.external_path.is_some() {
        return None;
    }
    let f = m.files.iter().find(|f| f.kind == FileKind::Model)?;
    let dir = models_dir.join(f.repo.replace('/', "--"));
    walkdir::WalkDir::new(dir)
        .max_depth(3)
        .into_iter()
        .flatten()
        .find(|e| e.file_type().is_file() && is_draft(&e.file_name().to_string_lossy()))
        .map(|e| e.into_path())
}

/// What the start of a model depends on.
#[derive(Clone, Debug)]
pub struct Room {
    /// Graphics memory for this model. None when it runs on the processor.
    pub card_mb: Option<u64>,
    /// What the model needs, the chat included.
    pub need_mb: u64,
    pub ram_mb: u64,
    pub moe: bool,
}

impl Room {
    pub fn spare(&self) -> i64 {
        self.card_mb.map_or(0, |c| c as i64 - self.need_mb as i64)
    }
    pub fn fits(&self) -> bool {
        self.card_mb.is_some() && self.spare() >= 0
    }
}

/// A good start for a model that was never measured. Careful: every extra needs room.
pub fn usual(r: &Room, can_guess: bool) -> Tune {
    if r.card_mb.is_none() {
        return Tune::default();
    }
    let spare = r.spare();
    // A little too big: half the memory for the chat brings all of it onto the card.
    let small_memory = (-1000..300).contains(&spare);
    Tune {
        ahead: if can_guess && spare >= 700 { 2 } else { 0 },
        batch: if spare >= 1500 { 1024 } else { 0 },
        small_memory,
        expert_cache: false,
    }
}

/// Turns the choices into options, leaving out what this engine does not know.
pub fn start(t: &Tune, f: &Flags, facts: &Facts, draft: Option<&Path>, r: &Room) -> Start {
    let mut args: Vec<String> = vec![];
    let mut add = |a: &[&str]| args.extend(a.iter().map(|s| s.to_string()));
    let lanes = if f.has("--kv-unified") && f.has("--no-cache-idle-slots") {
        // The lanes share the memory of one chat, so they cost next to nothing.
        let n = LANES.to_string();
        add(&["-np", &n, "--kv-unified", "--no-cache-idle-slots"]);
        LANES
    } else {
        add(&["-np", "1"]);
        1
    };
    if f.has("--cache-ram") {
        // Older chats wait in system memory. The engine would take 8 GB for that on any PC.
        add(&["--cache-ram", &(r.ram_mb / 8).clamp(1024, 8192).to_string()]);
    }
    let mut kinds = vec![];
    let guess = t.ahead > 0 && f.has("draft-mtp") && (facts.ahead || draft.is_some());
    if guess {
        kinds.push("draft-mtp");
    }
    if f.has("ngram-mod") {
        // Text that was there before, such as a file with one changed line, is written in big steps.
        kinds.push("ngram-mod");
    }
    if !kinds.is_empty() {
        add(&["--spec-type", &kinds.join(",")]);
    }
    if guess {
        add(&["--spec-draft-n-max", &t.ahead.to_string()]);
        if let (Some(d), false) = (draft, facts.ahead) {
            add(&["--spec-draft-model", &d.to_string_lossy()]);
        }
    }
    if t.batch > 0 && f.has("--ubatch-size") {
        add(&["-b", &t.batch.max(2048).to_string(), "-ub", &t.batch.to_string()]);
    }
    if t.small_memory && f.has("--cache-type-k") {
        add(&["-ctk", "q8_0", "-ctv", "q8_0"]);
    }
    if t.expert_cache && f.has("--moe-cache-fit") {
        add(&["--moe-cache-fit"]);
    }
    Start { args, lanes }
}

/// Words per second, reading and writing.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Pace {
    pub read: f32,
    pub write: f32,
}

impl Pace {
    /// Seconds for a usual question with some history and a usual answer.
    pub fn seconds(&self) -> f32 {
        1200.0 / self.read.max(0.1) + 300.0 / self.write.max(0.1)
    }
    pub fn beats(&self, other: &Pace) -> bool {
        self.seconds() < other.seconds() * 0.97
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tuned {
    pub tune: Tune,
    /// The engine and the cards it was measured on. Anything else has to be measured again.
    pub on: String,
    pub before: Pace,
    pub after: Pace,
}

pub type Tunes = HashMap<String, Tuned>;

pub fn place_name(b: Backend, card: Option<&str>) -> String {
    format!("{b:?} {}", card.unwrap_or("all")).to_lowercase()
}

/// Different settings worth a try from here, one change at a time.
pub fn tries(best: &Tune, first: &Tune, can_guess: bool, f: &Flags, r: &Room, round: usize) -> Vec<Tune> {
    let gpu = r.card_mb.is_some();
    let all: Vec<Tune> = match round {
        0 if can_guess && f.has("draft-mtp") => [0, 2, 4]
            .map(|ahead| Tune { ahead, ..*best })
            .to_vec(),
        // Between the two best ones.
        1 if can_guess && best.ahead == 4 => [3, 6].map(|ahead| Tune { ahead, ..*best }).to_vec(),
        1 if can_guess && best.ahead == 2 => [1, 3].map(|ahead| Tune { ahead, ..*best }).to_vec(),
        2 if gpu => [0, 1024, 2048].map(|batch| Tune { batch, ..*best }).to_vec(),
        3 if gpu && r.spare() < 1500 => [true, false]
            .map(|small_memory| Tune { small_memory, ..*best })
            .to_vec(),
        4 if gpu && r.moe && !r.fits() && f.has("--moe-cache-fit") => vec![Tune {
            expert_cache: true,
            batch: 0,
            ..*best
        }],
        _ => vec![],
    };
    all.into_iter().filter(|t| t != best && t != first).collect()
}
pub const ROUNDS: usize = 5;

impl Tune {
    /// For the line that tells the user what is being tried.
    pub fn words(&self, before: &Tune) -> &'static str {
        if self.ahead != before.ahead {
            "guessing ahead"
        } else if self.batch != before.batch {
            "reading in bigger pieces"
        } else if self.small_memory != before.small_memory {
            "less graphics memory for the chat"
        } else if self.expert_cache != before.expert_cache {
            "keeping the busiest parts on the card"
        } else {
            "the usual way"
        }
    }
}

/// Reads a page and writes an answer, and says how quick that was.
pub async fn measure(http: &reqwest::Client, l: &Loaded, cancel: &CancellationToken) -> Result<Pace> {
    let mut page = String::from("Here are the notes of a small workshop.\n");
    for i in 1..=70 {
        page.push_str(&format!(
            "{i}. On day {i} the shelf held {} lamps, and somebody asked for {} more before the evening.\n",
            i * 7 % 31,
            i * 5 % 13
        ));
    }
    let run = async |body: serde_json::Value| {
        let r = llm::chat(http, l, body, cancel, |_| {}).await?;
        let n = |k: &str| r.timings[k].as_f64().unwrap_or(0.0);
        let (read, write) = (n("prompt_per_second"), n("predicted_per_second"));
        anyhow::ensure!(write > 0.0, "the engine did not say how quick it was");
        Ok(Pace {
            read: read as f32,
            write: write as f32,
        })
    };
    let ask = |what: &str, most: u32| {
        json!({
            "messages": [{"role": "user", "content": what}],
            "temperature": 0.0, "max_tokens": most, "cache_prompt": false, "ignore_eos": true,
            "chat_template_kwargs": {"enable_thinking": false},
        })
    };
    // The first words after a start are always slow.
    run(ask("Say hello.", 8)).await?;
    let text = run(ask(
        &format!("{page}\nWhat went on in this workshop? Answer in three paragraphs."),
        160,
    ))
    .await
    .context("reading test")?;
    let code = run(ask(
        "Write a small web page with a stopwatch: HTML, CSS and JavaScript in one file.",
        160,
    ))
    .await
    .context("writing test")?;
    Ok(Pace {
        read: text.read,
        write: 2.0 / (1.0 / text.write + 1.0 / code.write),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELP: &str = "-np --kv-unified, --no-kv-unified --cache-idle-slots, --no-cache-idle-slots --cache-ram N --spec-type none,draft-mtp,ngram-mod --ubatch-size --cache-type-k --moe-cache-fit";

    fn room(card: u64, need: u64) -> Room {
        Room {
            card_mb: Some(card),
            need_mb: need,
            ram_mb: 32_000,
            moe: true,
        }
    }

    #[test]
    fn extras_only_where_there_is_room() {
        let t = usual(&room(16_000, 7_000), true);
        assert_eq!((t.ahead, t.batch, t.small_memory), (2, 1024, false));
        assert_eq!(usual(&room(16_000, 7_000), false).ahead, 0);
        let tight = usual(&room(8_000, 8_400), true);
        assert_eq!((tight.ahead, tight.batch, tight.small_memory), (0, 0, true));
        assert!(!usual(&room(8_000, 20_000), true).small_memory);
        let cpu = Room {
            card_mb: None,
            ..room(0, 5_000)
        };
        assert_eq!(usual(&cpu, true), Tune::default());
    }

    #[test]
    fn an_older_engine_gets_only_what_it_knows() {
        let f = Facts {
            ahead: true,
            ..Default::default()
        };
        let r = room(16_000, 7_000);
        let t = usual(&r, true);
        assert_eq!(
            start(&t, &Flags("usage: llama-server".into()), &f, None, &r),
            Start::plain()
        );
        let s = start(&t, &Flags(HELP.into()), &f, Some(Path::new("/x/mtp-a.gguf")), &r);
        assert_eq!(s.lanes, LANES);
        let all = s.args.join(" ");
        assert!(all.contains("--spec-type draft-mtp,ngram-mod --spec-draft-n-max 2"), "{all}");
        assert!(!all.contains("mtp-a"), "its own head comes first: {all}");
        assert!(all.contains("-b 2048 -ub 1024") && all.contains("--cache-ram 4000"), "{all}");
        let s = start(&t, &Flags(HELP.into()), &Facts::default(), Some(Path::new("/x/mtp-a.gguf")), &r);
        assert!(s.args.join(" ").contains("--spec-draft-model /x/mtp-a.gguf"));
        let s = start(&t, &Flags(HELP.into()), &Facts::default(), None, &r);
        assert!(s.args.join(" ").contains("--spec-type ngram-mod"));
    }

    #[test]
    fn picks_the_small_file_that_guesses() {
        let f = |p: &str, size| HubFile {
            path: p.into(),
            size,
            kind: FileKind::Model,
            more: vec![],
        };
        let v = [
            f("model-Q4_K_M.gguf", 5),
            f("MTP/mtp-model-F16.gguf", 4),
            f("mtp-model.gguf", 2),
        ];
        assert_eq!(draft_of(&v).unwrap().path, "mtp-model.gguf");
        assert!(draft_of(&v[..1]).is_none());
    }

    #[test]
    fn tries_one_thing_at_a_time() {
        let f = Flags(HELP.into());
        let r = room(16_000, 7_000);
        let first = usual(&r, true);
        let a = tries(&first, &first, true, &f, &r, 0);
        assert_eq!(a.iter().map(|t| t.ahead).collect::<Vec<_>>(), [0, 4]);
        assert!(tries(&first, &first, false, &f, &r, 0).is_empty());
        assert!(tries(&first, &first, true, &f, &r, 4).is_empty(), "it fits");
        assert!(tries(&first, &first, true, &f, &room(8_000, 20_000), 4)[0].expert_cache);
        assert_eq!(a[1].words(&first), "guessing ahead");
        let p = |read, write| Pace { read, write };
        assert!(p(1000.0, 80.0).beats(&p(1000.0, 40.0)));
        assert!(!p(1000.0, 41.0).beats(&p(1000.0, 40.5)), "that is only noise");
    }
}
