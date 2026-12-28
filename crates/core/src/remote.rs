//! Borrows the graphics card of another computer, such as a Google Colab machine that runs
//! `remote/lumus_remote.py`. A small relay on this PC looks like a local engine to the rest of
//! the app and collects the answers from there piece by piece.

use crate::catalog::{FileKind, Model, ModelFile, Role};
use crate::settings::new_id;
use crate::Core;
use anyhow::{bail, ensure, Context, Result};
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Id of the model over there, in every place that names a model.
pub const ID: &str = "remote";
/// Name of its key among the stored secrets.
pub const SECRET: &str = "remote-gpu";
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub model: String,
    pub context: u32,
    #[serde(default)]
    pub vision: bool,
    #[serde(default)]
    pub gpu: Option<String>,
    /// Minutes without a question after which it stops by itself.
    #[serde(default)]
    pub idle: f64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteView {
    #[serde(flatten)]
    pub info: Info,
    /// False while it does not answer. Local models take over until it does.
    pub up: bool,
}

#[derive(Clone)]
pub struct Remote {
    pub url: String,
    pub key: String,
    pub info: Info,
    pub up: bool,
}

/// Address and key out of the link that the notebook shows.
pub fn parse(link: &str) -> Result<(String, String)> {
    const BAD: &str = "This is not a Lumus link. Copy the whole line that starts with lumus://";
    let u = reqwest::Url::parse(link.trim()).context(BAD)?;
    ensure!(
        u.scheme() == "lumus" && u.host_str() == Some("connect"),
        BAD
    );
    let get = |k: &str| u.query_pairs().find(|p| p.0 == k).map(|p| p.1.into_owned());
    let (url, key) = get("url").zip(get("key")).context(BAD)?;
    ensure!(
        key.len() >= 32 && key.bytes().all(|b| b.is_ascii_alphanumeric()),
        BAD
    );
    let url = reqwest::Url::parse(&url).context(BAD)?;
    // The key and everything that is said go along, so never without encryption.
    let here = matches!(url.host_str(), Some("127.0.0.1" | "localhost"));
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && here),
        "This link is not encrypted, so Lumus does not use it."
    );
    ensure!(url.username().is_empty() && url.password().is_none(), BAD);
    Ok((url.origin().ascii_serialization(), key))
}

fn client(core: &Core, url: &str) -> reqwest::Client {
    // A system proxy cannot reach this PC itself.
    if url.starts_with("http://") {
        core.local.clone()
    } else {
        core.http.clone()
    }
}

pub async fn ask_info(core: &Core, url: &str, key: &str) -> Result<Info> {
    let r = client(core, url)
        .get(format!("{url}/lumus/info"))
        .bearer_auth(key)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .context("The remote computer does not answer. Check that the notebook is still running and copy its newest link.")?;
    match r.status().as_u16() {
        200 => {}
        401 => bail!("The remote computer does not accept this link. Copy the newest one from the notebook."),
        n => bail!("The remote computer is not reachable ({n}). Check that the notebook is still running and copy its newest link."),
    }
    let v: Value = r
        .json()
        .await
        .context("Something else answers at this address")?;
    ensure!(
        v["app"] == "lumus-remote",
        "Something else answers at this address"
    );
    ensure!(
        v["version"] == 1,
        "The notebook and this version of Lumus do not fit together. Open the notebook from Lumus again."
    );
    let mut i: Info = serde_json::from_value(v)?;
    i.model = i
        .model
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    i.context = i.context.clamp(2048, 1 << 20);
    Ok(i)
}

/// Ends the program over there, so a borrowed card does not go on counting its hours.
pub async fn stop(core: &Core, r: &Remote) -> Result<()> {
    let a = client(core, &r.url)
        .post(format!("{}/lumus/stop", r.url))
        .bearer_auth(&r.key)
        .timeout(Duration::from_secs(20))
        .send()
        .await;
    ensure!(
        a.is_ok_and(|a| a.status().is_success()),
        "The GPU did not confirm that it stopped. Stop it in the notebook, so it does not use up your hours."
    );
    Ok(())
}

/// How the rest of the app sees it: a text model that is always installed.
pub fn model(i: &Info) -> Model {
    let file = |kind| ModelFile {
        repo: "remote/gpu".into(),
        path: "remote".into(),
        kind,
        size: 0,
    };
    Model {
        id: ID.into(),
        name: i.model.clone(),
        maker: "Remote GPU".into(),
        summary: format!(
            "Runs on {} over the internet.",
            i.gpu.as_deref().unwrap_or("another computer")
        ),
        roles: vec![Role::Chat, Role::Code],
        uncensored: false,
        license: String::new(),
        params: String::new(),
        moe: false,
        max_context: i.context,
        files: i
            .vision
            .then(|| file(FileKind::Vision))
            .into_iter()
            .collect(),
        image: None,
        custom: false,
        external_path: None,
        looped: false,
        needs: None,
    }
}

/// Listens on this PC only, for the app itself.
pub struct Relay {
    pub url: String,
    pub key: String,
}

pub async fn relay(core: &Arc<Core>) -> Result<Relay> {
    let l = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let url = format!("http://{}", l.local_addr()?);
    let key = crate::settings::new_token();
    let app = Router::new()
        .fallback(pass)
        .layer(axum::extract::DefaultBodyLimit::max(64 << 20))
        .with_state((Arc::downgrade(core), key.clone()));
    tokio::spawn(async move { axum::serve(l, app).await });
    Ok(Relay { url, key })
}

fn error(s: StatusCode, msg: &str) -> Response {
    let v = json!({"type": "error", "error": {"type": "api_error", "message": msg}});
    (s, axum::Json(v)).into_response()
}

#[derive(Deserialize)]
struct Piece {
    status: Option<u16>,
    #[serde(rename = "type")]
    kind: Option<String>,
    text: String,
    at: usize,
    done: bool,
}

/// One question over there. Dropping it, because the user pressed stop, ends the work.
struct Errand {
    core: Arc<Core>,
    http: reqwest::Client,
    url: String,
    base: String,
    key: String,
    at: usize,
    over: bool,
}

impl Drop for Errand {
    fn drop(&mut self) {
        if self.over {
            return;
        }
        let r = self.http.delete(&self.url).bearer_auth(&self.key);
        tokio::spawn(r.timeout(Duration::from_secs(20)).send());
    }
}

enum Trouble {
    /// Worth another try.
    Shaky,
    Final(String),
}

const LOST: &str = "The remote computer stopped answering. If its notebook has ended, start it again and connect with the new link. Lumus uses the models on this PC until then.";

impl Errand {
    async fn send(&self, r: reqwest::RequestBuilder) -> Result<Value, Trouble> {
        let r = r
            .bearer_auth(&self.key)
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .map_err(|_| Trouble::Shaky)?;
        let s = r.status();
        let v = r.json::<Value>().await;
        let say = |v: &Value| v["error"]["message"].as_str().map(str::to_string);
        match (s.as_u16(), v) {
            (200, Ok(v)) => Ok(v),
            // Only the program over there answers in this form. Anything else is the tunnel.
            (400..=499, Ok(v)) if say(&v).is_some() => {
                Err(Trouble::Final(say(&v).unwrap_or_default()))
            }
            _ => Err(Trouble::Shaky),
        }
    }

    async fn keep_trying(
        &self,
        make: impl Fn() -> reqwest::RequestBuilder,
    ) -> Result<Value, String> {
        let began = Instant::now();
        let mut pause = Duration::from_millis(300);
        loop {
            match self.send(make()).await {
                Ok(v) => return Ok(v),
                Err(Trouble::Final(m)) => return Err(m),
                Err(Trouble::Shaky) if began.elapsed() > *self.core.remote_patience.lock() => {
                    self.core.remote_lost(&self.base);
                    return Err(LOST.into());
                }
                Err(Trouble::Shaky) => tokio::time::sleep(pause).await,
            }
            pause = (pause * 2).min(Duration::from_secs(5));
        }
    }

    async fn piece(&mut self) -> Result<Piece, String> {
        let url = format!("{}?at={}&wait=20", self.url, self.at);
        let v = self.keep_trying(|| self.http.get(&url)).await?;
        let p: Piece = serde_json::from_value(v).map_err(|e| e.to_string())?;
        self.at = p.at;
        self.over = p.done;
        Ok(p)
    }
}

async fn pass(
    State((core, key)): State<(std::sync::Weak<Core>, String)>,
    req: Request,
) -> Response {
    let h = req.headers();
    let auth = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
    if !crate::gateway::is_local_host(h) || auth != Some(&format!("Bearer {key}")) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let path = req.uri().path().to_string();
    let Ok(body) = axum::body::to_bytes(req.into_body(), 64 << 20).await else {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "This request is too big.");
    };
    let Ok(body) = serde_json::from_slice::<Value>(&body) else {
        return error(StatusCode::BAD_REQUEST, "The request is not valid JSON.");
    };
    let Some((core, r)) = core.upgrade().and_then(|c| {
        let r = c.remote_state()?;
        Some((c, r))
    }) else {
        return error(StatusCode::BAD_GATEWAY, "The remote GPU was disconnected.");
    };
    let mut e = Errand {
        http: client(&core, &r.url),
        core,
        url: format!("{}/lumus/jobs/{}", r.url, new_id()),
        base: r.url,
        key: r.key,
        at: 0,
        over: false,
    };
    let q = json!({"path": path, "body": body});
    if let Err(m) = e.keep_trying(|| e.http.post(&e.url).json(&q)).await {
        return error(StatusCode::BAD_GATEWAY, &m);
    }
    // The status comes with the first words, which can take a while.
    let first = loop {
        match e.piece().await {
            Ok(p) if p.status.is_some() || p.done => break p,
            Ok(_) => {}
            Err(m) => return error(StatusCode::BAD_GATEWAY, &m),
        }
    };
    let status = first
        .status
        .and_then(|s| StatusCode::from_u16(s).ok())
        .unwrap_or(StatusCode::BAD_GATEWAY);
    let kind = first.kind.clone().unwrap_or("application/json".into());
    let anthropic = path.starts_with("/v1/messages");
    let out = async_stream::stream! {
        let mut p = first;
        loop {
            if !p.text.is_empty() {
                yield Ok::<_, std::io::Error>(Bytes::from(p.text));
            }
            if p.done {
                break;
            }
            p = match e.piece().await {
                Ok(p) => p,
                Err(m) => {
                    let v = json!({"type": "error", "error": {"type": "api_error", "message": m}});
                    let name = if anthropic { "event: error\n" } else { "" };
                    yield Ok(Bytes::from(format!("\n\n{name}data: {v}\n\n")));
                    break;
                }
            };
        }
    };
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, kind)
        .body(Body::from_stream(out))
        .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_safe_links() {
        let k = "a".repeat(64);
        let ok = |s: &str| parse(&format!("lumus://connect?url={s}&key={k}"));
        assert_eq!(
            ok("https%3A%2F%2Fnice-cat.trycloudflare.com%2Fx").unwrap(),
            ("https://nice-cat.trycloudflare.com".into(), k.clone())
        );
        assert!(ok("http%3A%2F%2F127.0.0.1%3A8080").is_ok());
        assert!(ok("http%3A%2F%2Fnice-cat.trycloudflare.com").is_err());
        assert!(ok("http%3A%2F%2F127.0.0.1.evil.test").is_err());
        assert!(ok("https%3A%2F%2Fa%3Ab%40evil.test").is_err());
        assert!(ok("file%3A%2F%2F%2Fetc").is_err());
        assert!(parse("https://nice-cat.trycloudflare.com").is_err());
        assert!(parse("lumus://connect?url=https%3A%2F%2Fx.test&key=short").is_err());
        assert!(parse("").is_err());
    }
}
