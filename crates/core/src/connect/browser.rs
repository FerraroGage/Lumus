//! Drives the user's own Chrome, Edge or Firefox in a separate window with its own profile,
//! through the control protocols that are built into the browsers.

use super::ToolInfo;
use crate::{proc, Core};
use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::{protocol::WebSocketConfig, Message};

/// Text of a page that fits a local model in one go.
const PART: usize = 9000;

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    /// chrome | edge | firefox
    pub id: String,
    pub name: String,
    pub path: PathBuf,
}

pub fn found() -> Vec<Found> {
    let mut v = vec![];
    for (id, name, places, names) in [
        (
            "chrome",
            "Chrome",
            &["Google/Chrome/Application/chrome.exe"][..],
            &[
                "google-chrome",
                "google-chrome-stable",
                "chromium",
                "chromium-browser",
            ][..],
        ),
        (
            "edge",
            "Edge",
            &["Microsoft/Edge/Application/msedge.exe"],
            &["microsoft-edge"],
        ),
        (
            "firefox",
            "Firefox",
            &["Mozilla Firefox/firefox.exe"],
            &["firefox"],
        ),
    ] {
        let own =
            std::env::var_os(format!("LUMUS_BROWSER_{}", id.to_uppercase())).map(PathBuf::from);
        let roots = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"];
        let path = own
            .or_else(|| {
                roots
                    .iter()
                    .filter_map(std::env::var_os)
                    .flat_map(|r| places.iter().map(move |p| Path::new(&r).join(p)))
                    .find(|p| p.is_file())
            })
            .or_else(|| {
                if cfg!(windows) {
                    return None;
                }
                names.iter().find_map(|n| which::which(n).ok())
            });
        if let Some(path) = path {
            v.push(Found {
                id: id.into(),
                name: name.into(),
                path,
            });
        }
    }
    v
}

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>;

/// One connection to a browser. Both protocols are numbered JSON messages.
struct Wire {
    out: mpsc::UnboundedSender<Value>,
    waiting: Waiting,
    gone: Arc<AtomicBool>,
    /// Names of the files that the page's own links began to load.
    coming: Coming,
    next: AtomicU64,
}

impl Wire {
    async fn open(url: &str) -> Result<Self> {
        let limits = WebSocketConfig::default()
            .max_message_size(Some(64 << 20))
            .max_frame_size(Some(64 << 20));
        let (ws, _) =
            tokio_tungstenite::connect_async_with_config(url, Some(limits), false).await?;
        let (mut tx, mut rx) = ws.split();
        let (out, mut todo) = mpsc::unbounded_channel::<Value>();
        let waiting: Waiting = Default::default();
        tokio::spawn(async move {
            while let Some(v) = todo.recv().await {
                if tx.send(Message::text(v.to_string())).await.is_err() {
                    break;
                }
            }
            let _ = tx.close().await;
        });
        let gone = Arc::new(AtomicBool::new(false));
        let coming = Coming::default();
        let seen = coming.clone();
        let (w, answer, over) = (waiting.clone(), out.downgrade(), gone.clone());
        tokio::spawn(async move {
            while let Some(Ok(m)) = rx.next().await {
                let Ok(v) = serde_json::from_str::<Value>(m.to_text().unwrap_or("")) else {
                    continue;
                };
                if let Some(id) = v["id"].as_u64() {
                    if let Some(tx) = w.lock().remove(&id) {
                        let r = match v.get("error") {
                            None => Ok(v["result"].clone()),
                            Some(e) => Err(anyhow!(
                                "{}",
                                e["message"]
                                    .as_str()
                                    .or(v["message"].as_str())
                                    .unwrap_or("the browser refused")
                            )),
                        };
                        let _ = tx.send(r);
                    }
                } else if v["method"] == "Browser.downloadWillBegin" {
                    if let Some(n) = begun(&v["params"]) {
                        seen.lock().push(n);
                    }
                } else if v["method"] == "Page.javascriptDialogOpening" {
                    // A message box would stop the page, and with it every later request.
                    if let Some(out) = answer.upgrade() {
                        let _ = out.send(json!({"id": 0, "sessionId": v["sessionId"],
                            "method": "Page.handleJavaScriptDialog", "params": {"accept": false}}));
                    }
                }
            }
            // Dropping the senders tells everybody who still waits that the browser is gone.
            over.store(true, Ordering::SeqCst);
            w.lock().clear();
        });
        Ok(Self {
            out,
            waiting,
            gone,
            coming,
            next: AtomicU64::new(1),
        })
    }

    async fn ask(&self, method: &str, params: Value, session: Option<&str>) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().insert(id, tx);
        if self.gone.load(Ordering::SeqCst) {
            self.waiting.lock().remove(&id);
            bail!(GONE);
        }
        let mut m = json!({"id": id, "method": method, "params": params});
        if let Some(s) = session {
            m["sessionId"] = s.into();
        }
        self.out.send(m).map_err(|_| anyhow!(GONE))?;
        match tokio::time::timeout(Duration::from_secs(45), rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => bail!(GONE),
            Err(_) => {
                self.waiting.lock().remove(&id);
                bail!("The page did not answer in time.")
            }
        }
    }
}

type Coming = Arc<Mutex<Vec<String>>>;

/// The file name of a download that began, unless it is one of the browser's own pages.
fn begun(p: &Value) -> Option<String> {
    let from = p["url"].as_str()?.split(':').next()?;
    let name = p["suggestedFilename"].as_str()?;
    (["http", "https", "blob", "data", "file"].contains(&from) && !name.is_empty())
        .then(|| name.to_string())
}

/// Which of the files that arrived was asked for. None: it is not there yet.
fn pick(files: &[(PathBuf, u64)], coming: &[String], late: bool) -> Option<PathBuf> {
    let named = |f: &&(PathBuf, u64)| {
        let n = f.0.file_name().unwrap_or_default().to_string_lossy();
        coming.iter().any(|c| *c == n)
    };
    match files.iter().find(named) {
        Some(f) => Some(f.0.clone()),
        // Some names are changed on the way to the disk, so the largest has to do after a while.
        None if coming.is_empty() || late => files.iter().max_by_key(|f| f.1).map(|f| f.0.clone()),
        None => None,
    }
}

const GONE: &str = "The browser window was closed.";

enum Tab {
    /// Chrome and Edge: the session attached to a page.
    Chrome(String),
    /// Firefox: the browsing context.
    Firefox(String),
}

pub struct Browser {
    id: String,
    /// On the user's screen, for signing in.
    pub shown: bool,
    /// Where downloads arrive before they are handed over.
    files: PathBuf,
    child: Child,
    wire: Wire,
    tab: Tab,
}

pub struct View {
    pub url: String,
    pub title: String,
    pub text: String,
}

impl View {
    pub fn site(&self) -> String {
        site(&self.url).unwrap_or_default()
    }
}

/// The part of an address that decides who receives what is typed.
pub fn site(url: &str) -> Option<String> {
    let u = reqwest::Url::parse(url).ok()?;
    let h = u.host_str()?.trim_start_matches("www.").to_string();
    Some(match u.port() {
        Some(p) => format!("{h}:{p}"),
        None => h,
    })
}

/// People write addresses without the first part.
pub fn address(s: &str) -> Result<String> {
    let s = s.trim();
    let full = if s.contains("://") {
        s.to_string()
    } else {
        format!("https://{s}")
    };
    let u = reqwest::Url::parse(&full).with_context(|| format!("\"{s}\" is not a web address"))?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none() {
        bail!("Only websites can be opened.");
    }
    if !u.username().is_empty() || u.password().is_some() {
        bail!("The address must not contain a password.");
    }
    Ok(u.into())
}

impl Browser {
    pub async fn open(f: &Found, profile: &Path, shown: bool) -> Result<Self> {
        let files = profile.join("lumus-files");
        std::fs::create_dir_all(&files)?;
        let mut cmd = proc::command(&f.path, !shown);
        let fox = f.id == "firefox";
        if !shown && !cfg!(windows) {
            cmd.arg(if fox { "--headless" } else { "--headless=new" });
        }
        let port_file = profile.join("DevToolsActivePort");
        let port = std::net::TcpListener::bind("127.0.0.1:0")?
            .local_addr()?
            .port();
        if fox {
            std::fs::write(profile.join("user.js"), "user_pref(\"browser.shell.checkDefaultBrowser\", false);\nuser_pref(\"browser.aboutwelcome.enabled\", false);\nuser_pref(\"datareporting.policy.dataSubmissionEnabled\", false);\nuser_pref(\"browser.startup.homepage_override.mstone\", \"ignore\");\n".to_string() + &format!("user_pref(\"browser.download.dir\", {});\nuser_pref(\"browser.download.folderList\", 2);\nuser_pref(\"browser.download.useDownloadDir\", true);\nuser_pref(\"browser.download.always_ask_before_handling_new_types\", false);\nuser_pref(\"browser.download.alwaysOpenPanel\", false);\n", json!(files)))?;
            // Otherwise the program Lumus started ends at once and leaves another one behind.
            #[cfg(windows)]
            cmd.arg("--wait-for-browser");
            cmd.args([
                "--no-remote",
                "--remote-debugging-port",
                &port.to_string(),
                "--profile",
            ])
            .arg(profile);
        } else {
            let _ = std::fs::remove_file(&port_file);
            let mut dir = std::ffi::OsString::from("--user-data-dir=");
            dir.push(profile);
            cmd.args([
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-sync",
                // Pages would stop working when nobody can see them.
                "--disable-backgrounding-occluded-windows",
                "--disable-features=CalculateNativeWinOcclusion",
            ])
            .arg(dir);
        }
        if let Ok(more) = std::env::var("LUMUS_BROWSER_ARGS") {
            cmd.args(more.split_whitespace());
        }
        cmd.arg("about:blank");
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        proc::prepare(&mut cmd);
        let mut child = cmd
            .spawn()
            .with_context(|| format!("{} could not be started.", f.name))?;
        let began = Instant::now();
        let wire = loop {
            let url = if fox {
                Some(format!("ws://127.0.0.1:{port}/session"))
            } else {
                std::fs::read_to_string(&port_file).ok().and_then(|s| {
                    let (p, path) = s.trim().split_once('\n')?;
                    Some(format!("ws://127.0.0.1:{}{}", p.trim(), path.trim()))
                })
            };
            if let Some(u) = url {
                if let Ok(w) = Wire::open(&u).await {
                    break w;
                }
            }
            if began.elapsed() > Duration::from_secs(40) {
                proc::kill_tree(&mut child).await;
                bail!(
                    "{} did not start. Close its window if Lumus opened one before, and try again.",
                    f.name
                );
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        };
        let tab = if fox {
            let caps = json!({"capabilities": {"alwaysMatch": {"unhandledPromptBehavior": {"default": "dismiss"}}}});
            wire.ask("session.new", caps, None).await?;
            let t = wire.ask("browsingContext.getTree", json!({}), None).await?;
            let c = t["contexts"][0]["context"]
                .as_str()
                .context("Firefox shows no window")?;
            Tab::Firefox(c.into())
        } else {
            let _ = wire
                .ask(
                    "Browser.setDownloadBehavior",
                    json!({"behavior": "deny"}),
                    None,
                )
                .await;
            let t = wire.ask("Target.getTargets", json!({}), None).await?;
            let page = t["targetInfos"]
                .as_array()
                .and_then(|v| v.iter().find(|t| t["type"] == "page"))
                .and_then(|t| t["targetId"].as_str())
                .context("The browser shows no window")?;
            let a = json!({"targetId": page, "flatten": true});
            let s = wire.ask("Target.attachToTarget", a, None).await?;
            let s = s["sessionId"]
                .as_str()
                .context("The browser refused")?
                .to_string();
            wire.ask("Page.enable", json!({}), Some(&s)).await?;
            Tab::Chrome(s)
        };
        Ok(Self {
            id: f.id.clone(),
            shown,
            files,
            child,
            wire,
            tab,
        })
    }

    async fn run(&self, script: &str) -> Result<Value> {
        let s = match &self.tab {
            Tab::Chrome(s) => {
                let p = json!({"expression": script, "returnByValue": true, "awaitPromise": true});
                let r = self.wire.ask("Runtime.evaluate", p, Some(s)).await?;
                r["result"]["value"].as_str().map(str::to_string)
            }
            Tab::Firefox(c) => {
                let p = json!({"expression": script, "target": {"context": c}, "awaitPromise": true, "resultOwnership": "none"});
                let r = self.wire.ask("script.evaluate", p, None).await?;
                r["result"]["value"].as_str().map(str::to_string)
            }
        };
        Ok(serde_json::from_str(
            &s.context("The page could not be read.")?,
        )?)
    }

    async fn page(&self, act: &str, arg: Value) -> Result<Value> {
        let js = include_str!("page.js")
            .replacen("ACT", &json!(act).to_string(), 1)
            .replacen("ARG", &arg.to_string(), 1);
        let v = self.run(&js).await?;
        if let Some(e) = v["error"].as_str() {
            bail!("{e}");
        }
        Ok(v)
    }

    /// Waits until the page is there and has stopped changing for a moment.
    async fn settle(&self) {
        let began = Instant::now();
        let mut last = String::new();
        let mut same = 0;
        while began.elapsed() < Duration::from_secs(12) && same < 2 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let js = "JSON.stringify(document.readyState + location.href + (document.body ? document.body.innerText.length : -1))";
            // This fails while one page replaces another.
            let now = match self.run(js).await {
                Ok(v) => v.as_str().unwrap_or_default().to_string(),
                Err(e) if e.to_string() == GONE => return,
                Err(_) => String::new(),
            };
            let ready = now.starts_with("complete")
                || (now.starts_with("interactive") && began.elapsed().as_secs() > 5);
            same = if ready && now == last { same + 1 } else { 0 };
            last = now;
        }
    }

    pub async fn go(&self, url: &str) -> Result<()> {
        match &self.tab {
            Tab::Chrome(s) => {
                let r = self
                    .wire
                    .ask("Page.navigate", json!({"url": url}), Some(s))
                    .await?;
                if r["errorText"] == "net::ERR_ABORTED" {
                    bail!("This address did not open as a page. If it is a file, use download with this address as url.");
                }
                if let Some(e) = r["errorText"].as_str().filter(|e| !e.is_empty()) {
                    bail!("The page could not be opened ({e}).");
                }
            }
            Tab::Firefox(c) => {
                let p = json!({"context": c, "url": url, "wait": "interactive"});
                self.wire
                    .ask("browsingContext.navigate", p, None)
                    .await
                    .context("The page could not be opened.")?;
            }
        }
        self.settle().await;
        Ok(())
    }

    pub async fn back(&self) -> Result<()> {
        // Leaving the page ends the script, so it is started and not waited for.
        self.run("(setTimeout(() => history.back(), 0), '\"\"')")
            .await?;
        self.settle().await;
        Ok(())
    }

    pub async fn look(&self) -> Result<View> {
        let v = self.page("read", json!({})).await?;
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        Ok(View {
            url: s("url"),
            title: s("title"),
            text: s("text"),
        })
    }

    /// Where the page is now, without the work of reading it.
    pub async fn place(&self) -> Result<String> {
        let v = self.run("JSON.stringify(location.href)").await?;
        Ok(v.as_str().unwrap_or("").to_string())
    }

    pub async fn name(&self, number: u64) -> Result<String> {
        let v = self.page("name", json!({"number": number})).await?;
        Ok(v["text"].as_str().unwrap_or("").to_string())
    }

    pub async fn click(&self, number: u64) -> Result<()> {
        self.page("click", json!({"number": number})).await?;
        self.settle().await;
        Ok(())
    }

    pub async fn fill(&self, number: u64, text: &str, enter: bool) -> Result<()> {
        let a = json!({"number": number, "text": text, "enter": enter});
        self.page("type", a).await?;
        if enter {
            self.settle().await;
        }
        Ok(())
    }

    /// Where a link leads.
    pub async fn target(&self, number: u64) -> Result<String> {
        let v = self.page("target", json!({"number": number})).await?;
        Ok(v["text"].as_str().unwrap_or("").to_string())
    }

    async fn downloads(&self, on: bool) {
        if let Tab::Chrome(_) = self.tab {
            let p = if on {
                json!({"behavior": "allow", "downloadPath": self.files, "eventsEnabled": true})
            } else {
                json!({"behavior": "deny"})
            };
            let _ = self.wire.ask("Browser.setDownloadBehavior", p, None).await;
        }
    }

    /// Clicks, or follows an address, and waits for the file that comes. Close the browser if
    /// this is given up on, or it goes on loading.
    pub async fn download(&self, what: Get<'_>, on: impl Fn(u64)) -> Result<PathBuf> {
        for f in std::fs::read_dir(&self.files)?.flatten() {
            let _ = std::fs::remove_file(f.path());
        }
        self.wire.coming.lock().clear();
        self.downloads(true).await;
        let r = self.wait_for_file(what, on).await;
        self.downloads(false).await;
        r
    }

    async fn wait_for_file(&self, what: Get<'_>, on: impl Fn(u64)) -> Result<PathBuf> {
        match what {
            Get::Number(n) => self.page("download", json!({"number": n})).await?,
            Get::Url(u) => {
                let js = format!("(() => {{ const a = document.createElement('a'); a.href = {}; a.download = ''; document.body.append(a); setTimeout(() => {{ a.click(); a.remove(); }}, 0); return '{{}}'; }})()", json!(u));
                self.run(&js).await?
            }
        };
        let mut moved = Instant::now();
        let mut last = (usize::MAX, 0);
        let mut same = 0;
        loop {
            tokio::time::sleep(Duration::from_millis(400)).await;
            if self.wire.gone.load(Ordering::SeqCst) {
                bail!(GONE);
            }
            let mut all: Vec<(PathBuf, u64)> = vec![];
            for f in std::fs::read_dir(&self.files)?.flatten() {
                all.push((f.path(), f.metadata().map_or(0, |m| m.len())));
            }
            let now = (all.len(), all.iter().map(|f| f.1).sum());
            if now != last {
                (last, moved, same) = (now, Instant::now(), 0);
                on(now.1);
                continue;
            }
            same += 1;
            let quiet = moved.elapsed().as_secs();
            if all.is_empty() {
                if quiet > 25 {
                    bail!("{NO_FILE}");
                }
                continue;
            }
            let part = |p: &Path| {
                let e = p.extension().unwrap_or_default().to_ascii_lowercase();
                e == "crdownload" || e == "part" || e == "tmp"
            };
            if all.iter().any(|f| part(&f.0)) {
                if quiet > 90 {
                    bail!("The download stopped moving. The browser may be holding back a file it takes for dangerous.");
                }
            } else if same > 1 && (now.1 > 0 || quiet > 5) {
                if let Some(p) = pick(&all, &self.wire.coming.lock(), quiet > 8) {
                    return Ok(p);
                }
            }
        }
    }

    pub async fn close(mut self) {
        let m = match self.tab {
            Tab::Chrome(_) => "Browser.close",
            Tab::Firefox(_) => "browser.close",
        };
        // Asked nicely it saves cookies, so sign-ins last.
        let _ =
            tokio::time::timeout(Duration::from_secs(3), self.wire.ask(m, json!({}), None)).await;
        if tokio::time::timeout(Duration::from_secs(5), self.child.wait())
            .await
            .is_err()
        {
            proc::kill_tree(&mut self.child).await;
        }
    }
}

pub enum Get<'a> {
    Number(u64),
    Url(&'a str),
}

pub const NO_FILE: &str =
    "No download started. It may have led to another page, so read the page again.";

pub fn size(bytes: u64) -> String {
    match bytes as f64 / 1e6 {
        mb if mb >= 1000.0 => format!("{:.1} GB", mb / 1000.0),
        mb if mb >= 0.1 => format!("{mb:.1} MB"),
        _ => format!("{} KB", bytes.div_ceil(1000)),
    }
}

/// Moves a finished download to the user's Downloads folder and never replaces a file there.
pub fn hand_over(file: &Path) -> Result<PathBuf> {
    let dir = std::env::var_os("LUMUS_DOWNLOADS")
        .map(PathBuf::from)
        .or_else(dirs::download_dir)
        .or_else(dirs::home_dir)
        .context("There is no Downloads folder")?;
    std::fs::create_dir_all(&dir)?;
    let part = |s: Option<&std::ffi::OsStr>| s.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, ext) = (part(file.file_stem()), part(file.extension()));
    let ext = if ext.is_empty() {
        ext
    } else {
        format!(".{ext}")
    };
    let to = (0..)
        .map(|n| match n {
            0 => dir.join(format!("{stem}{ext}")),
            n => dir.join(format!("{stem} ({n}){ext}")),
        })
        .find(|p| !p.exists())
        .expect("endless");
    if std::fs::rename(file, &to).is_err() {
        // The folder is on another drive. A copy keeps the mark that the file is from the web.
        std::fs::copy(file, &to).context("The file could not be saved in Downloads")?;
        let _ = std::fs::remove_file(file);
    }
    Ok(to)
}

/// One part of a page, with a note on how to get the rest.
pub fn part(v: &View, n: usize) -> String {
    let all: Vec<char> = v.text.chars().collect();
    let parts = all.len().div_ceil(PART).max(1);
    let n = n.clamp(1, parts);
    let text: String = all.iter().skip((n - 1) * PART).take(PART).collect();
    let mut s = format!("{}\n{}\n\n{text}", v.title, v.url);
    if parts > 1 {
        s.push_str(&format!(
            "\n\n(Part {n} of {parts}. Use read with part to see another.)"
        ));
    }
    s
}

pub fn tool_list() -> Vec<ToolInfo> {
    let t = |name: &str, about: &str, props: Value, need: Value| ToolInfo {
        name: name.into(),
        about: about.into(),
        schema: json!({"type": "object", "properties": props, "required": need}),
        // The caller decides for each site instead.
        free: false,
    };
    let number = json!({"type": "integer", "description": "The number in brackets before the thing on the page"});
    vec![
        t("open", "Open a website and read it. To search the web, open https://duckduckgo.com/?q= followed by the words.", json!({"url": {"type": "string"}}), json!(["url"])),
        t("read", "Read the page that is open now, with a number before everything that can be clicked or filled in.", json!({"part": {"type": "integer", "description": "For long pages, which part"}}), json!([])),
        t("click", "Click a link, button or other thing by its number, then read the page.", json!({"number": number}), json!(["number"])),
        t("type", "Fill in a text box or pick from a list by its number.", json!({"number": number, "text": {"type": "string"}, "enter": {"type": "boolean", "description": "Press Enter afterwards, to search or send"}}), json!(["number", "text"])),
        t("download", "Download a file into the user's Downloads folder, by the number of its link or button, or by its address. It is not opened or run.", json!({"number": number, "url": {"type": "string"}}), json!([])),
        t("show_window", "Put the browser window on the user's screen, for when they have to sign in, type a code or prove they are human. Then stop and ask them to tell you when they are done.", json!({}), json!([])),
        t("back", "Go back to the page before.", json!({}), json!([])),
    ]
}

impl Core {
    pub async fn close_browser(&self) {
        let b = self.browser.lock().await.take();
        if let Some(b) = b {
            b.close().await;
        }
    }

    /// The open browser, started again if the user closed it.
    pub(crate) async fn browser(&self) -> Result<tokio::sync::MutexGuard<'_, Option<Browser>>> {
        let mut g = self.browser.lock().await;
        let all = found();
        let want = self.settings().browser;
        let f = all
            .iter()
            .find(|f| Some(&f.id) == want.as_ref())
            .or(all.first())
            .context("I could not find Chrome, Edge or Firefox on this PC.")?;
        let good = match g.as_mut() {
            Some(b) => b.id == f.id && b.place().await.is_ok(),
            None => false,
        };
        if !good {
            if let Some(old) = g.take() {
                old.close().await;
            }
            let shown = !self.settings().unseen;
            *g = Some(Browser::open(f, &self.profile(f), shown).await?);
        }
        Ok(g)
    }

    fn profile(&self, f: &Found) -> PathBuf {
        self.paths.root.join("browser").join(&f.id)
    }

    /// Windows cannot be moved between desktops, so the browser starts again on the user's
    /// screen, at the same page. It stays there until they close it.
    pub async fn show_browser(&self) -> Result<()> {
        let mut g = self.browser().await?;
        let b = g.as_ref().expect("just opened");
        if b.shown {
            return Ok(());
        }
        let at = b.place().await.unwrap_or_default();
        let f = found().into_iter().find(|f| f.id == b.id);
        let f = f.context("The browser is gone")?;
        if let Some(b) = g.take() {
            b.close().await;
        }
        let b = Browser::open(&f, &self.profile(&f), true).await?;
        if at.starts_with("http") {
            let _ = b.go(&at).await;
        }
        *g = Some(b);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_file_that_was_asked_for() {
        let f = |n: &str, l| (PathBuf::from("in").join(n), l);
        let both = [f("downloads.htm", 900), f("note.txt", 6)];
        let begins = |u: &str, n: &str| begun(&json!({"url": u, "suggestedFilename": n}));
        assert_eq!(begins("chrome://downloads/", "downloads.htm"), None);
        let coming = [begins("http://127.0.0.1/note.txt", "note.txt").unwrap()];
        assert_eq!(pick(&both, &coming, false), Some(both[1].0.clone()));
        // Only the stray one is there: the real one is still on its way.
        assert_eq!(pick(&both[..1], &coming, false), None);
        // Firefox tells nothing, and a changed name is taken in the end.
        assert_eq!(pick(&both[1..], &[], false), Some(both[1].0.clone()));
        let odd = [f("a_b.zip", 5)];
        let coming = ["a:b.zip".to_string()];
        assert_eq!(pick(&odd, &coming, false), None);
        assert_eq!(pick(&odd, &coming, true), Some(odd[0].0.clone()));
    }

    #[test]
    fn addresses() {
        assert_eq!(address("example.com/a").unwrap(), "https://example.com/a");
        assert_eq!(
            address(" http://localhost:80/x ").unwrap(),
            "http://localhost/x"
        );
        for no in [
            "file:///c:/x",
            "chrome://settings",
            "javascript:alert(1)",
            "https://a:b@c.de",
            "",
        ] {
            assert!(address(no).is_err(), "{no}");
        }
        assert_eq!(site("https://www.example.com/x").unwrap(), "example.com");
        assert_eq!(site("http://localhost:8080/").unwrap(), "localhost:8080");
        assert_ne!(
            site("https://example.com.evil.net/"),
            site("https://example.com/")
        );
    }

    #[test]
    fn long_pages_come_in_parts() {
        let v = View {
            url: "https://a.de".into(),
            title: "T".into(),
            text: "é".repeat(PART + 10),
        };
        assert!(part(&v, 1).contains("Part 1 of 2"));
        assert_eq!(part(&v, 9).matches('é').count(), 10);
    }
}
