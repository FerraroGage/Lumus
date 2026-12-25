//! MCP servers: online services and programs that offer tools in the common format.

use super::{Connector, Kind, ToolInfo};
use crate::{proc, tools, Core};
use anyhow::{anyhow, bail, Context, Result};
use rmcp::model::{
    CallToolRequestParams, ClientConfig, ContentBlock, Implementation, ProtocolVersion,
};
use rmcp::service::RunningService;
use rmcp::transport::auth::{
    AuthClient, AuthError, AuthorizationManager, AuthorizationRequest, AuthorizationSession,
    CredentialStore, StoredCredentials,
};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::{StreamableHttpClientTransport, TokioChildProcess};
use rmcp::{ClientHandler, ClientLifecycleMode, ClientServiceExt, RoleClient};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

/// More than this only fills the small memory of a local model.
const MAX_RESULT: usize = 12_000;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::large_enum_variant)]
pub(crate) enum Saved {
    Token(String),
    SignIn(StoredCredentials),
}

#[derive(Debug)]
struct SignInNeeded(String);
impl std::fmt::Display for SignInNeeded {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(
            f,
            "{} asks you to sign in again. You can do that on the Connectors page.",
            self.0
        )
    }
}
impl std::error::Error for SignInNeeded {}

pub fn wants_sign_in(e: &anyhow::Error) -> bool {
    e.chain().any(|e| e.is::<SignInNeeded>())
}

#[derive(Clone)]
struct Lumus;
impl ClientHandler for Lumus {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            Default::default(),
            Implementation::new("Lumus", env!("CARGO_PKG_VERSION")),
        )
    }
}

pub struct Service {
    name: String,
    own: bool,
    run: RunningService<RoleClient, Lumus>,
}

/// Keeps the sign-in of one connector in the vault, also when the library renews it.
#[derive(Clone)]
struct Keeper {
    vault: Arc<crate::secrets::Vault>,
    id: String,
    turn: Arc<tokio::sync::Mutex<()>>,
}

fn broken(e: impl std::fmt::Display) -> AuthError {
    AuthError::CredentialStoreError(e.to_string())
}

#[async_trait::async_trait]
impl CredentialStore for Keeper {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let Some(s) = self.vault.get(&self.id) else {
            return Ok(None);
        };
        Ok(match serde_json::from_str(&s).map_err(broken)? {
            Saved::SignIn(c) => Some(c),
            Saved::Token(_) => None,
        })
    }
    async fn save(&self, c: StoredCredentials) -> Result<(), AuthError> {
        let s = serde_json::to_string(&Saved::SignIn(c)).map_err(broken)?;
        self.vault.set(&self.id, Some(&s)).map_err(broken)
    }
    async fn clear(&self) -> Result<(), AuthError> {
        self.vault.set(&self.id, None).map_err(broken)
    }
    async fn acquire_refresh_guard(
        &self,
    ) -> Result<Option<rmcp::transport::auth::CredentialRefreshGuard>, AuthError> {
        let g = self.turn.clone().lock_owned().await;
        Ok(Some(rmcp::transport::auth::CredentialRefreshGuard::new(g)))
    }
}

fn keeper(core: &Core, id: &str) -> Keeper {
    Keeper {
        vault: core.vault.clone(),
        id: id.into(),
        turn: core.renewing.clone(),
    }
}

async fn manager(core: &Core, c: &Connector, url: &str) -> Result<AuthorizationManager> {
    // A server in the user's own network may keep its sign-in page there too.
    let mut m = if c.own {
        AuthorizationManager::new_allowing_private_addresses(url).await?
    } else {
        AuthorizationManager::new(url).await?
    };
    m.set_credential_store(keeper(core, &c.id));
    Ok(m)
}

fn lifecycle() -> ClientLifecycleMode {
    ClientLifecycleMode::Auto {
        preferred_versions: vec![ProtocolVersion::LATEST],
        legacy_version: None,
    }
}

/// The library wraps the cause several times, and only the text tells a refusal from a fault.
fn explain(c: &str, e: impl std::error::Error + Send + Sync + 'static) -> anyhow::Error {
    let mut text = e.to_string();
    let mut s: Option<&dyn std::error::Error> = e.source();
    while let Some(i) = s {
        text.push_str(": ");
        text.push_str(&i.to_string());
        s = i.source();
    }
    tracing::warn!("connector {c}: {text}");
    let l = text.to_lowercase();
    if [
        "auth required",
        "authorization required",
        "401",
        "unauthorized",
        "invalid_grant",
        "invalid_token",
        "refresh",
    ]
    .iter()
    .any(|w| l.contains(w))
    {
        return anyhow!(SignInNeeded(c.to_string()));
    }
    anyhow!("{c} could not be reached. {}", tools::shorten(&text, 300))
}

impl Service {
    pub async fn open(core: &Core, c: &Connector) -> Result<Self> {
        let r = tokio::time::timeout(Duration::from_secs(60), Self::start(core, c))
            .await
            .unwrap_or_else(|_| Err(anyhow!("{} did not answer within a minute.", c.name)));
        let refused = r.as_ref().err().is_some_and(wants_sign_in);
        let news = if refused {
            core.stale.lock().insert(c.id.clone())
        } else {
            r.is_ok() && core.stale.lock().remove(&c.id)
        };
        if news {
            core.emit(crate::Event::Changed);
        }
        r
    }

    async fn start(core: &Core, c: &Connector) -> Result<Self> {
        let run = match &c.kind {
            Kind::Http { url, .. } => {
                super::check_url(url)?;
                let mut config = StreamableHttpClientTransportConfig::with_uri(url.as_str())
                    .max_json_response_size(8 << 20)
                    .max_sse_event_size(8 << 20);
                let saved = core.vault.get(&c.id);
                match saved.map(|s| serde_json::from_str(&s)).transpose()? {
                    Some(Saved::SignIn(_)) => {
                        let mut m = manager(core, c, url).await?;
                        if !m
                            .initialize_from_store()
                            .await
                            .map_err(|e| explain(&c.name, e))?
                        {
                            bail!(SignInNeeded(c.name.clone()));
                        }
                        // Renews an expired sign-in now, so a refusal shows up here.
                        m.get_access_token()
                            .await
                            .map_err(|e| explain(&c.name, e))?;
                        let client = AuthClient::new(web::Client::default(), m);
                        let t = StreamableHttpClientTransport::with_client(client, config);
                        Lumus.serve_with_lifecycle(t, lifecycle()).await
                    }
                    other => {
                        if let Some(Saved::Token(t)) = other {
                            config = config.auth_header(t);
                        }
                        let t = StreamableHttpClientTransport::from_config(config);
                        Lumus.serve_with_lifecycle(t, lifecycle()).await
                    }
                }
            }
            Kind::Local { command, args } => {
                let exe = which::which(command.trim()).with_context(|| {
                    format!("The program \"{command}\" was not found on this PC.")
                })?;
                let mut cmd = tokio::process::Command::new(exe);
                cmd.args(args);
                proc::prepare(&mut cmd);
                let (t, _) = TokioChildProcess::builder(cmd)
                    .stderr(std::process::Stdio::null())
                    .process_tree_cleanup(true)
                    .spawn()
                    .with_context(|| format!("{} could not be started", c.name))?;
                Lumus.serve_with_lifecycle(t, lifecycle()).await
            }
            _ => bail!("not a service"),
        }
        .map_err(|e| explain(&c.name, e))?;
        Ok(Self {
            name: c.name.clone(),
            own: c.own,
            run,
        })
    }

    pub async fn tools(&self) -> Result<Vec<ToolInfo>> {
        let all = tokio::time::timeout(Duration::from_secs(60), self.run.list_all_tools())
            .await
            .context("The list of tools took too long")?
            .map_err(|e| explain(&self.name, e))?;
        if all.is_empty() {
            bail!("{} offers no tools.", self.name);
        }
        Ok(all
            .into_iter()
            .map(|t| {
                let says_so = t.annotations.as_ref().and_then(|a| a.read_only_hint);
                ToolInfo {
                    name: t.name.into_owned(),
                    about: t.description.unwrap_or_default().into_owned(),
                    schema: Value::Object((*t.input_schema).clone()),
                    free: !self.own && says_so == Some(true),
                }
            })
            .collect())
    }

    pub async fn call(
        &self,
        tool: &str,
        args: Value,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let mut p = CallToolRequestParams::new(tool.to_string());
        if let Value::Object(o) = args {
            p = p.with_arguments(o);
        }
        let r = tokio::select! {
            _ = cancel.cancelled() => bail!("stopped"),
            _ = tokio::time::sleep(Duration::from_secs(180)) => bail!("{} did not answer within three minutes.", self.name),
            r = self.run.call_tool(p) => r.map_err(|e| explain(&self.name, e))?,
        };
        let mut out = String::new();
        for b in &r.content {
            match b {
                ContentBlock::Text(t) => out.push_str(&t.text),
                ContentBlock::Image(_) => out.push_str("[a picture]"),
                ContentBlock::Audio(_) => out.push_str("[a recording]"),
                other => out.push_str(&serde_json::to_string(other).unwrap_or_default()),
            }
            out.push('\n');
        }
        if let (true, Some(v)) = (out.trim().is_empty(), &r.structured_content) {
            out = v.to_string();
        }
        let out = tools::shorten(out.trim(), MAX_RESULT);
        if r.is_error == Some(true) {
            bail!("{out}");
        }
        Ok(out)
    }

    pub async fn close(self) {
        let _ = tokio::time::timeout(Duration::from_secs(5), self.run.cancel()).await;
    }
}

const DONE: &str = "<!doctype html><meta charset=utf-8><title>Lumus</title><body style=\"font:18px Georgia,serif;background:#faf7f0;color:#28231d;display:grid;place-items:center;height:90vh\"><p>You are signed in. You can close this tab and go back to Lumus.";

/// Shows the service's own sign-in page and waits for the browser to come back.
pub async fn sign_in(core: &Core, c: &Connector, open: &(impl Fn(&str) + Send)) -> Result<()> {
    let Kind::Http { url, .. } = &c.kind else {
        bail!("{} has no sign-in page.", c.name)
    };
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let back = format!("http://127.0.0.1:{}/callback", l.local_addr()?.port());
    let (tx, rx) = oneshot::channel::<String>();
    let tx = Arc::new(parking_lot::Mutex::new(Some(tx)));
    let base = back.clone();
    let app = axum::Router::new().route(
        "/callback",
        axum::routing::get(move |q: axum::extract::RawQuery| async move {
            let q = q.0.unwrap_or_default();
            // Something else on this PC may knock here by accident.
            if q.contains("state=") {
                if let Some(tx) = tx.lock().take() {
                    let _ = tx.send(format!("{base}?{q}"));
                }
            }
            axum::response::Html(DONE)
        }),
    );
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let _ = axum::serve(l, app)
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await;
    });
    let r = async {
        let mut m = manager(core, c, url).await?;
        let found = m.resolve_metadata().await.with_context(|| {
            format!(
                "{} does not say how to sign in. If it gave you a token, use that.",
                c.name
            )
        })?;
        m.set_metadata(found.metadata);
        let ask = AuthorizationRequest::new(&back)
            .with_client_name("Lumus")
            .with_initial_scope_selection();
        let s = AuthorizationSession::new(m, ask).await.map_err(|(_, e)| {
            tracing::warn!("sign-in to {}: {e}", c.name);
            anyhow!(
                "{} does not let Lumus sign in. {}",
                c.name,
                tools::shorten(&e.to_string(), 200)
            )
        })?;
        let page = s.get_authorization_url().to_string();
        super::check_url(&page).context("The sign-in page has an unsafe address")?;
        open(&page);
        let wait = *core.sign_in_wait.lock();
        let url = tokio::time::timeout(wait, rx).await.map_err(|_| {
            anyhow!(
                "Nobody signed in to {}. Press Connect to try again.",
                c.name
            )
        })??;
        s.handle_callback_url(&url).await.map_err(|e| {
            tracing::warn!("sign-in to {}: {e}", c.name);
            anyhow!(
                "{} did not finish the sign-in. Press Connect to try again.",
                c.name
            )
        })?;
        anyhow::Ok(())
    }
    .await;
    let _ = stop.send(());
    // The page has been sent by the time this ends; a browser may hold its connection open.
    let _ = tokio::time::timeout(Duration::from_millis(500), server).await;
    r
}
