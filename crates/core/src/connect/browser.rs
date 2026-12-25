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
use tokio::process::{Child, Command};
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

const GONE: &str = "The browser window was closed.";

enum Tab {
    /// Chrome and Edge: the session attached to a page.
    Chrome(String),
    /// Firefox: the browsing context.
    Firefox(String),
}

pub struct Browser {
    id: String,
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
    pub async fn open(f: &Found, profile: &Path) -> Result<Self> {
        std::fs::create_dir_all(profile)?;
        let mut cmd = Command::new(&f.path);
        let fox = f.id == "firefox";
        let port_file = profile.join("DevToolsActivePort");
        let port = std::net::TcpListener::bind("127.0.0.1:0")?
            .local_addr()?
            .port();
        if fox {
            std::fs::write(profile.join("user.js"), "user_pref(\"browser.shell.checkDefaultBrowser\", false);\nuser_pref(\"browser.aboutwelcome.enabled\", false);\nuser_pref(\"datareporting.policy.dataSubmissionEnabled\", false);\nuser_pref(\"browser.startup.homepage_override.mstone\", \"ignore\");\n")?;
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
            *g = Some(Browser::open(f, &self.paths.root.join("browser").join(&f.id)).await?);
        }
        Ok(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
