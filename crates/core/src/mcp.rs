//! The local models as tools for Claude Code and other programs that speak MCP.
//! `handle` answers inside the app. `bridge` is a small go-between that Claude Code starts
//! by itself; it passes calls on to the app and opens the app when it is closed.

use crate::catalog::{FileKind, Role};
use crate::images::{self, ImageRequest};
use crate::paths::Paths;
use crate::settings::Settings;
use crate::speech::SpeechRequest;
use crate::store::{ImageInfo, MediaKind};
use crate::{conductor, sounds, Core};
use anyhow::{bail, ensure, Context, Result};
use base64::Engine as _;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// Many programs give up on a tool after a minute, so slower work carries on as a job.
const PATIENCE: u64 = 45;
const MOST_AT_ONCE: u64 = 8;
const REMEMBERED: usize = 50;

type Outcome = Result<Vec<ImageInfo>, String>;

struct Work {
    id: String,
    what: String,
    cancel: CancellationToken,
    done: watch::Receiver<Option<Outcome>>,
}

#[derive(Default)]
pub struct Desk {
    jobs: Mutex<Vec<Arc<Work>>>,
    /// Step and number of steps of what the graphics card is making.
    at: Mutex<(u32, u32)>,
}

impl Desk {
    pub fn step(&self, step: u32, steps: u32) {
        *self.at.lock() = (step, steps);
    }

    fn find(&self, id: &str) -> Result<Arc<Work>> {
        let l = self.jobs.lock();
        l.iter()
            .find(|w| w.id == id)
            .cloned()
            .with_context(|| format!("There is no job {id:?}. Jobs are forgotten when Lumus closes; what they made is in list_media."))
    }
}

fn tools() -> Value {
    let wait = json!({"type":"integer","description":format!("Seconds to wait for the result, 0 to {PATIENCE}. If it takes longer you get a job id for wait_for_job. Use 0 to start several and collect them later.")});
    let shape = json!({"type":"string","enum":["square","wide","tall"],"description":"Ignored when width and height are given"});
    let model = json!({"type":"string","description":"Id from list_local_models. Leave out for the user's usual one."});
    let save = |ext: &str| json!({"type":"string","description":format!("Full path ending in .{ext} to also save it to, for example in the project. Existing files are not replaced.")});
    json!([
        {"name":"generate_image","description":"Draw pictures with an image model running on the user's own computer. Free and private. Takes from a few seconds to a few minutes each. Every picture is kept as a PNG in the Lumus library. No transparency.",
         "inputSchema":{"type":"object","properties":{"prompt":{"type":"string","description":"Detailed description: subject, setting, style, light, framing"},"negative":{"type":"string","description":"What to avoid; not every model uses it"},"shape":shape,"width":{"type":"integer"},"height":{"type":"integer"},"steps":{"type":"integer","description":"Leave out for the model's own number"},"seed":{"type":"integer","description":"The same seed and prompt give the same picture"},"count":{"type":"integer","description":format!("How many different ones to make, 1 to {MOST_AT_ONCE}")},"model":model,"save_to":save("png"),"wait":wait},"required":["prompt"]}},
        {"name":"generate_video","description":"Make a video of up to 5 seconds, with sound if the model can (LTX 2.3 does: describe what is heard too), with a video model running on the user's own computer. Takes several minutes, so expect a job id. Kept as a WebM in the Lumus library.",
         "inputSchema":{"type":"object","properties":{"prompt":{"type":"string","description":"Detailed description of the scene and what moves"},"seconds":{"type":"integer","description":"1 to 5"},"start":{"type":"string","description":"Full path of a PNG or JPEG to start from. Not every model can."},"shape":shape,"seed":{"type":"integer"},"model":model,"save_to":save("webm"),"wait":wait},"required":["prompt"]}},
        {"name":"speak","description":"Turn English text into speech on the user's own computer. Quick. Kept as a WAV in the Lumus library.",
         "inputSchema":{"type":"object","properties":{"text":{"type":"string"},"voice":{"type":"string","description":"female, male, or a number: 0 to 4 are women, 5 to 9 are men. Leave out for the user's usual voice."},"save_to":save("wav"),"wait":wait},"required":["text"]}},
        {"name":"make_game_sound","description":"Make a short retro game sound. Instant, needs no model. Every seed sounds a little different.",
         "inputSchema":{"type":"object","properties":{"kind":{"type":"string","enum":sounds::KINDS},"seed":{"type":"integer"},"save_to":save("wav")},"required":["kind"]}},
        {"name":"wait_for_job","description":"Wait for a picture, video or recording that was started earlier, and get it when it is done. Call it again while it says the job is still going.",
         "inputSchema":{"type":"object","properties":{"job":{"type":"string"},"wait":wait},"required":["job"]}},
        {"name":"cancel_job","description":"Stop a job that was started earlier.",
         "inputSchema":{"type":"object","properties":{"job":{"type":"string"}},"required":["job"]}},
        {"name":"list_media","description":"List the newest pictures, videos and recordings in the Lumus library with their paths, including ones the user made.",
         "inputSchema":{"type":"object","properties":{"kind":{"type":"string","enum":["image","video","audio"]},"search":{"type":"string","description":"Words from the description"}}}},
        {"name":"ask_local_model","description":"Send a self-contained prompt to a language model running on the user's own computer and get its answer. Good for bulk or private work. It cannot see this conversation or any files, so include everything it needs.",
         "inputSchema":{"type":"object","properties":{"prompt":{"type":"string"},"specialist":{"type":"string","enum":["chat","code"]}},"required":["prompt"]}},
        {"name":"list_local_models","description":"List the AI models installed on the user's computer and which one does which job.","inputSchema":{"type":"object","properties":{}}}
    ])
}

/// What can be answered without the app. None means the app is needed.
fn simple(q: &Value) -> Option<Value> {
    Some(match q["method"].as_str().unwrap_or("") {
        "initialize" => json!({
            "protocolVersion": q["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "lumus", "title": "Lumus", "version": env!("CARGO_PKG_VERSION")},
            "instructions": "Makes pictures, short videos, speech and game sounds on the user's own computer with Lumus. Use it when the user wants media made or a project needs it. Pass save_to to put the result in the project."
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        _ => return None,
    })
}

fn reply(q: &Value, r: Value) -> Value {
    json!({"jsonrpc":"2.0","id":q["id"],"result":r})
}

fn failed(q: &Value, e: &anyhow::Error) -> Value {
    reply(
        q,
        json!({"content":[{"type":"text","text":format!("{e:#}")}],"isError":true}),
    )
}

/// None for notifications, which get no answer.
pub async fn handle(core: &Arc<Core>, q: &Value) -> Option<Value> {
    if q["id"].is_null() {
        return None;
    }
    if let Some(r) = simple(q) {
        return Some(reply(q, r));
    }
    if q["method"] != "tools/call" {
        return Some(
            json!({"jsonrpc":"2.0","id":q["id"],"error":{"code":-32601,"message":format!("unknown method {}", q["method"])}}),
        );
    }
    let p = &q["params"];
    Some(
        match call(core, p["name"].as_str().unwrap_or(""), &p["arguments"]).await {
            Ok(c) => reply(q, json!({"content": c})),
            Err(e) => failed(q, &e),
        },
    )
}

/// A full path on one of this PC's own drives. Network paths would send the user's sign-in there.
fn local(p: &str) -> Result<PathBuf> {
    let path = PathBuf::from(p.trim());
    let mut ok = path.is_absolute();
    for c in path.components() {
        match c {
            Component::Prefix(x) => ok &= matches!(x.kind(), std::path::Prefix::Disk(_)),
            Component::ParentDir => ok = false,
            Component::Normal(s) => ok &= !cfg!(windows) || !s.to_string_lossy().contains(':'),
            _ => {}
        }
    }
    ensure!(
        ok,
        "{p:?} has to be a full path on this computer, without \"..\""
    );
    Ok(path)
}

/// Checked before any work is done, so minutes of drawing are not lost to a bad path.
fn targets(a: &Value, ext: &str, count: u64) -> Result<Vec<PathBuf>> {
    let Some(p) = a["save_to"].as_str().filter(|p| !p.trim().is_empty()) else {
        return Ok(vec![]);
    };
    let p = local(p)?;
    ensure!(
        p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)),
        "save_to has to end in .{ext}"
    );
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let all: Vec<PathBuf> = (1..=count)
        .map(|n| match n {
            1 => p.clone(),
            n => p.with_file_name(format!("{stem}-{n}.{ext}")),
        })
        .collect();
    for f in &all {
        ensure!(
            !f.exists(),
            "{} already exists. Choose another name.",
            f.display()
        );
    }
    Ok(all)
}

fn copy_new(from: &Path, to: &Path) -> Result<()> {
    let put = || -> std::io::Result<()> {
        if let Some(d) = to.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut out = std::fs::File::options()
            .write(true)
            .create_new(true)
            .open(to)?;
        std::io::copy(&mut std::fs::File::open(from)?, &mut out)?;
        Ok(())
    };
    put().with_context(|| {
        format!(
            "It was made and is at {}, but could not be saved to {}",
            from.display(),
            to.display()
        )
    })
}

enum Ask {
    Draw(ImageRequest, u64),
    Speak(SpeechRequest),
}

fn start(core: &Arc<Core>, what: String, ask: Ask, to: Vec<PathBuf>) -> Arc<Work> {
    let (tx, done) = watch::channel(None);
    let w = Arc::new(Work {
        id: crate::settings::new_id()[..8].to_string(),
        what,
        cancel: CancellationToken::new(),
        done,
    });
    let mut l = core.desk.jobs.lock();
    while l.len() >= REMEMBERED {
        let Some(old) = l.iter().position(|w| w.done.borrow().is_some()) else {
            break;
        };
        l.remove(old);
    }
    l.push(w.clone());
    drop(l);
    let (core, cancel) = (core.clone(), w.cancel.clone());
    tokio::spawn(async move {
        // Its own task, so a panic ends the job instead of leaving it waiting for ever.
        let r = tokio::spawn(async move { work(&core, ask, &to, &cancel).await }).await;
        let r = r.unwrap_or_else(|e| Err(e.into()));
        let _ = tx.send(Some(r.map_err(|e| format!("{e:#}"))));
    });
    w
}

async fn work(
    core: &Arc<Core>,
    ask: Ask,
    to: &[PathBuf],
    cancel: &CancellationToken,
) -> Result<Vec<ImageInfo>> {
    let mut made = vec![];
    match ask {
        Ask::Draw(r, count) => {
            for n in 0..count {
                let r = ImageRequest {
                    seed: r.seed.map(|s| s + n as i64),
                    ..r.clone()
                };
                made.push(core.clone().draw(r, None, cancel).await?);
                if let Some(to) = to.get(n as usize) {
                    copy_new(&made[n as usize].path, to)?;
                }
            }
        }
        Ask::Speak(r) => {
            made.push(core.speak(r, None, cancel).await?);
            if let Some(to) = to.first() {
                copy_new(&made[0].path, to)?;
            }
        }
    }
    Ok(made)
}

async fn collect(core: &Core, w: &Work, a: &Value) -> Result<Value> {
    let wait = Duration::from_secs(a["wait"].as_u64().unwrap_or(PATIENCE).min(PATIENCE));
    let mut done = w.done.clone();
    let r = match tokio::time::timeout(wait, done.wait_for(|d| d.is_some())).await {
        Ok(r) => r?.clone(),
        Err(_) => None,
    };
    match r {
        Some(Ok(made)) => Ok(show(&made).await),
        Some(Err(e)) => bail!(e),
        None => {
            let (step, steps) = *core.desk.at.lock();
            let at = if step > 0 && step < steps {
                format!(" The graphics card is at step {step} of {steps}.")
            } else {
                String::new()
            };
            Ok(
                json!([{"type":"text","text":format!("Still working on {}, job {}.{at} Call wait_for_job with this id to get it.", w.what, w.id)}]),
            )
        }
    }
}

async fn show(made: &[ImageInfo]) -> Value {
    let mut out = vec![];
    // One picture is shown; more would fill up the conversation, so those are read from their paths.
    if let [i] = made {
        if let (MediaKind::Image, Ok(b)) = (i.kind, tokio::fs::read(&i.path).await) {
            out.push(json!({"type":"image","mimeType":"image/png","data":base64::engine::general_purpose::STANDARD.encode(b)}));
        }
    }
    let lines: Vec<String> = made.iter().map(line).collect();
    out.push(json!({"type":"text","text":lines.join("\n")}));
    json!(out)
}

fn line(i: &ImageInfo) -> String {
    let p = i.path.display();
    match i.kind {
        MediaKind::Image => format!(
            "Saved to {p} ({}x{}, seed {}, {})",
            i.width, i.height, i.seed, i.model
        ),
        MediaKind::Video => format!(
            "Saved to {p} ({}x{}, {:.1} seconds, seed {}, {})",
            i.width, i.height, i.seconds, i.seed, i.model
        ),
        MediaKind::Audio => format!("Saved to {p} ({:.1} seconds)", i.seconds),
    }
}

/// Starts the work and waits a while. Hanging up during that wait stops it.
async fn run(
    core: &Arc<Core>,
    a: &Value,
    what: String,
    ask: Ask,
    to: Vec<PathBuf>,
) -> Result<Value> {
    let w = start(core, what, ask, to);
    let stop = w.cancel.clone().drop_guard();
    let r = collect(core, &w, a).await;
    stop.disarm();
    r
}

async fn call(core: &Arc<Core>, name: &str, a: &Value) -> Result<Value> {
    match name {
        "generate_image" | "generate_video" => {
            let video = name == "generate_video";
            let mut r: ImageRequest = serde_json::from_value(a.clone())?;
            r.video = video;
            let role = if video { Role::Video } else { Role::Image };
            let m = match &r.model {
                Some(id) => core.installed_model(id)?,
                None => core.pick(role)?,
            };
            ensure!(m.has(role), "{} cannot make this", m.name);
            if r.width == 0 && r.height == 0 {
                (r.width, r.height) = images::shape(&m, a["shape"].as_str().unwrap_or(""));
            }
            if let Some(p) = r.start.take().filter(|_| video) {
                let p = local(&p.to_string_lossy())?;
                ensure!(p.is_file(), "{} does not exist", p.display());
                ensure!(
                    m.image.as_ref().is_some_and(|d| d.from_picture),
                    "{} cannot start from a picture",
                    m.name
                );
                r.start = Some(p);
            }
            // Finds an empty prompt now instead of after waiting for the card.
            images::fill(r.clone(), &m)?;
            let count = if video {
                1
            } else {
                a["count"].as_u64().unwrap_or(1).clamp(1, MOST_AT_ONCE)
            };
            let to = targets(a, if video { "webm" } else { "png" }, count)?;
            let what = match (video, count) {
                (true, _) => "the video".into(),
                (_, 1) => "the picture".into(),
                (_, n) => format!("{n} pictures"),
            };
            run(core, a, what, Ask::Draw(r, count), to).await
        }
        "speak" => {
            let to = targets(a, "wav", 1)?;
            // Models write a voice number as a number as often as in quotes.
            let voice = match &a["voice"] {
                Value::Number(n) => n.to_string(),
                v => v.as_str().unwrap_or("").to_string(),
            };
            let r = SpeechRequest {
                text: a["text"].as_str().unwrap_or("").into(),
                voice,
            };
            run(core, a, "the recording".into(), Ask::Speak(r), to).await
        }
        "make_game_sound" => {
            let to = targets(a, "wav", 1)?;
            let i = core.make_sound(a["kind"].as_str().unwrap_or(""), a["seed"].as_i64())?;
            if let Some(to) = to.first() {
                copy_new(&i.path, to)?;
            }
            Ok(show(&[i]).await)
        }
        "wait_for_job" => {
            let w = core.desk.find(a["job"].as_str().unwrap_or(""))?;
            collect(core, &w, a).await
        }
        "cancel_job" => {
            let w = core.desk.find(a["job"].as_str().unwrap_or(""))?;
            let over = w.done.borrow().is_some();
            w.cancel.cancel();
            let t = if over {
                "It had already ended."
            } else {
                "Stopped."
            };
            Ok(json!([{"type":"text","text":t}]))
        }
        "list_media" => {
            let find = a["search"].as_str().unwrap_or("").to_lowercase();
            let list: Vec<String> = images::list(&core.paths)
                .iter()
                .filter(|i| a["kind"].is_null() || json!(i.kind) == a["kind"])
                .filter(|i| i.prompt.to_lowercase().contains(&find))
                .take(25)
                .map(|i| {
                    let said = i.prompt.split_whitespace().collect::<Vec<_>>().join(" ");
                    format!(
                        "- {}: {}",
                        i.path.display(),
                        crate::tools::shorten(&said, 160)
                    )
                })
                .collect();
            let t = if list.is_empty() {
                "Nothing found.".into()
            } else {
                list.join("\n")
            };
            Ok(json!([{"type":"text","text":t}]))
        }
        "ask_local_model" => {
            // Dropped, and so cancelled, when the caller hangs up.
            let cancel = CancellationToken::new();
            let _stop = cancel.clone().drop_guard();
            let role = if a["specialist"] == "code" {
                Role::Code
            } else {
                Role::Chat
            };
            let p = a["prompt"]
                .as_str()
                .filter(|p| !p.trim().is_empty())
                .context("prompt is missing")?;
            let (t, _) = conductor::ask(core, role, p, &cancel).await?;
            Ok(json!([{"type":"text","text": t}]))
        }
        "list_local_models" => {
            let job = |r: Role| {
                core.pick(r)
                    .map(|m| m.id)
                    .unwrap_or_else(|_| "none installed".into())
            };
            let jobs: Vec<String> = Role::ALL
                .iter()
                .map(|r| format!("{} = {}", r.word(), job(*r)))
                .collect();
            let mut t = format!("In use: {}\nInstalled:\n", jobs.join(", "));
            for m in core.ready_models() {
                let roles: Vec<&str> = m.roles.iter().map(|r| r.word()).collect();
                let mut does = roles.join(", ");
                if m.image.as_ref().is_some_and(|d| d.from_picture) {
                    does.push_str(", can start from a picture");
                }
                if m.files.iter().any(|f| f.kind == FileKind::Vision) {
                    does.push_str(", can see pictures");
                }
                t.push_str(&format!(
                    "- {}: {} ({does}, {:.1} GB)\n",
                    m.id,
                    m.name,
                    m.size() as f64 / 1e9
                ));
            }
            Ok(json!([{"type":"text","text": t}]))
        }
        _ => bail!("There is no tool called {name}"),
    }
}

/// Runs for as long as Claude Code keeps its end open.
pub async fn bridge(root: PathBuf) -> Result<()> {
    let app = Arc::new(App {
        root,
        web: crate::stage::local_client(),
        opening: Default::default(),
    });
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        let mut out = tokio::io::stdout();
        while let Some(v) = rx.recv().await {
            if out.write_all(format!("{v}\n").as_bytes()).await.is_err()
                || out.flush().await.is_err()
            {
                break;
            }
        }
    });
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut running: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
    while let Some(l) = lines.next_line().await? {
        let Ok(q) = serde_json::from_str::<Value>(&l) else {
            continue;
        };
        running.retain(|_, t| !t.is_finished());
        if q["method"] == "notifications/cancelled" {
            // Dropping the request hangs up on the app, which stops the work.
            if let Some(t) = running.remove(&q["params"]["requestId"].to_string()) {
                t.abort();
            }
        }
        if q["id"].is_null() || q["method"].is_null() {
            continue;
        }
        let (app, tx) = (app.clone(), tx.clone());
        running.insert(
            q["id"].to_string(),
            tokio::spawn(async move {
                let r = match simple(&q) {
                    Some(r) => reply(&q, r),
                    None => app.pass(&q).await.unwrap_or_else(|e| failed(&q, &e)),
                };
                let _ = tx.send(r);
            }),
        );
    }
    Ok(())
}

struct App {
    root: PathBuf,
    web: reqwest::Client,
    opening: tokio::sync::Mutex<()>,
}

impl App {
    /// Read each time, because the port and key can change while this runs.
    fn settings(&self) -> Settings {
        Settings::load(&Paths {
            root: self.root.clone(),
        })
    }

    async fn up(&self) -> bool {
        let url = format!("http://127.0.0.1:{}/health", self.settings().gateway_port);
        let r = self.web.get(url).timeout(Duration::from_secs(3)).send();
        r.await.is_ok_and(|r| r.status().is_success())
    }

    async fn pass(&self, q: &Value) -> Result<Value> {
        if !self.up().await {
            let _one = self.opening.lock().await;
            if !self.up().await {
                open_app()?;
                let mut tries = 0;
                while !self.up().await {
                    tries += 1;
                    ensure!(
                        tries < 90,
                        "Lumus did not open. Open it from the Start menu and try again."
                    );
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
        }
        let s = self.settings();
        let r = self
            .web
            .post(format!("http://127.0.0.1:{}/mcp", s.gateway_port))
            .bearer_auth(&s.gateway_token)
            .json(q)
            .send()
            .await
            .context("Lumus was closed while it was working on this")?;
        ensure!(
            r.status().is_success(),
            "Another program answers at port {} instead of Lumus. Pick another port in Settings in Lumus.",
            s.gateway_port
        );
        r.json()
            .await
            .context("Lumus was closed while it was working on this")
    }
}

fn open_app() -> Result<()> {
    let exe = std::env::current_exe()?;
    // Through Explorer the app belongs to the desktop, so it stays open when Claude Code closes
    // and does not end up inside another app's sandbox.
    let mut c = if cfg!(windows) {
        let mut c = std::process::Command::new("explorer.exe");
        c.arg(exe);
        c
    } else {
        std::process::Command::new(exe)
    };
    crate::proc::spawn_detached(&mut c).context("Lumus could not be opened")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_only_to_new_files_on_this_computer() {
        let t = tempfile::tempdir().unwrap();
        let p = |n: &str| json!({"save_to": t.path().join(n)});
        assert!(targets(&json!({}), "png", 1).unwrap().is_empty());
        let l = targets(&p("art/a.png"), "png", 3).unwrap();
        assert!(l[0].ends_with("art/a.png") && l[2].ends_with("art/a-3.png"));
        assert!(targets(&p("a.exe"), "png", 1).is_err());
        assert!(targets(&p("../a.png"), "png", 1).is_err());
        assert!(targets(&json!({"save_to":"a.png"}), "png", 1).is_err());
        std::fs::write(t.path().join("b-2.png"), "mine").unwrap();
        assert!(targets(&p("b.png"), "png", 1).is_ok());
        assert!(targets(&p("b.png"), "png", 2).is_err());
        assert!(copy_new(&t.path().join("b-2.png"), &t.path().join("b-2.png")).is_err());
        assert_eq!(std::fs::read(t.path().join("b-2.png")).unwrap(), b"mine");
        #[cfg(windows)]
        for bad in [r"\\server\x\a.png", r"C:\x\a.txt:b.png", r"\\?\C:\a.png"] {
            assert!(local(bad).is_err(), "{bad}");
        }
    }
}
