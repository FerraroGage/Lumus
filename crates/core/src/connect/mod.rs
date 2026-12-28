//! Connectors: sets of tools outside the app that the chat may use once the user turns them on.

pub mod browser;
pub mod claude;
pub mod service;
pub mod turn;

use crate::settings::Settings;
use crate::Core;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Kind {
    Browser,
    Claude,
    /// An MCP server on the internet. `token` means the user pastes one instead of signing in.
    #[serde(rename_all = "camelCase")]
    Http {
        url: String,
        token: bool,
    },
    /// An MCP server that runs as a program on this PC.
    Local {
        command: String,
        args: Vec<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Connector {
    pub id: String,
    pub name: String,
    pub about: String,
    pub kind: Kind,
    /// Added by the user. Nobody vouches for what it says about its own tools.
    #[serde(default)]
    pub own: bool,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Off,
    On,
    /// Turned on, but the service no longer accepts the saved sign-in.
    Again,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorView {
    #[serde(flatten)]
    pub connector: Connector,
    pub state: State,
}

/// A tool as the chat model sees it.
#[derive(Clone, Debug)]
pub struct ToolInfo {
    pub name: String,
    pub about: String,
    pub schema: Value,
    /// Runs without asking. Only for tools that change nothing.
    pub free: bool,
}

pub fn presets() -> Vec<Connector> {
    let c = |id: &str, name: &str, about: &str, kind: Kind| Connector {
        id: id.into(),
        name: name.into(),
        about: about.into(),
        kind,
        own: false,
    };
    let web = |url: &str| Kind::Http {
        url: url.into(),
        token: false,
    };
    vec![
        c(
            "browser",
            "Web browser",
            "Opens and reads websites, fills in forms and clicks for you, in Chrome, Edge or Firefox.",
            Kind::Browser,
        ),
        c(
            "claude",
            "Claude",
            "Asks Claude for help with hard questions, through Claude Code on this PC.",
            Kind::Claude,
        ),
        c(
            "exa",
            "Web search",
            "Searches the web and reads what it finds, through Exa. No account needed.",
            web("https://mcp.exa.ai/mcp"),
        ),
        c(
            "deepwiki",
            "DeepWiki",
            "Explains any public project on GitHub. No account needed.",
            web("https://mcp.deepwiki.com/mcp"),
        ),
        c(
            "context7",
            "Context7",
            "Up-to-date guides for code libraries, so coding models stop guessing. No account needed.",
            web("https://mcp.context7.com/mcp"),
        ),
        c(
            "huggingface",
            "Hugging Face",
            "Finds models, data and papers. No account needed.",
            web("https://huggingface.co/mcp"),
        ),
        c(
            "github",
            "GitHub",
            "Repositories, issues, pull requests and code on GitHub.",
            Kind::Http {
                url: "https://api.githubcopilot.com/mcp/".into(),
                token: true,
            },
        ),
        c(
            "notion",
            "Notion",
            "Finds, reads and writes pages in Notion.",
            web("https://mcp.notion.com/mcp"),
        ),
        c(
            "linear",
            "Linear",
            "Issues and projects in Linear.",
            web("https://mcp.linear.app/mcp"),
        ),
        c(
            "atlassian",
            "Jira and Confluence",
            "Jira issues and Confluence pages.",
            web("https://mcp.atlassian.com/v2/mcp"),
        ),
        c(
            "sentry",
            "Sentry",
            "Errors and performance reports from Sentry.",
            web("https://mcp.sentry.dev/mcp"),
        ),
        c(
            "canva",
            "Canva",
            "Finds and makes designs in Canva.",
            web("https://mcp.canva.com/mcp"),
        ),
        c(
            "todoist",
            "Todoist",
            "Your tasks and projects in Todoist.",
            web("https://ai.todoist.net/mcp"),
        ),
        c(
            "airtable",
            "Airtable",
            "Reads and changes your tables in Airtable.",
            web("https://mcp.airtable.com/mcp"),
        ),
    ]
}

pub fn all(s: &Settings) -> Vec<Connector> {
    let mut v = presets();
    v.extend(s.connectors.iter().cloned());
    v
}

/// Only encrypted addresses, except for a server on this very PC.
pub fn check_url(url: &str) -> Result<()> {
    let u = reqwest::Url::parse(url.trim()).context("That is not a web address")?;
    let here = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if u.scheme() != "https" && !(u.scheme() == "http" && here) {
        bail!("The address has to start with https://");
    }
    if !u.username().is_empty() || u.password().is_some() {
        bail!("Leave the user name and password out of the address.");
    }
    Ok(())
}

impl Core {
    pub fn connectors(&self) -> Vec<ConnectorView> {
        let s = self.settings();
        let stale = self.stale.lock();
        all(&s)
            .into_iter()
            .map(|c| ConnectorView {
                state: match (s.connected.contains(&c.id), stale.contains(&c.id)) {
                    (false, _) => State::Off,
                    (true, false) => State::On,
                    (true, true) => State::Again,
                },
                connector: c,
            })
            .collect()
    }

    /// Those the chat may use now.
    pub fn connected(&self) -> Vec<Connector> {
        self.connectors()
            .into_iter()
            .filter(|c| c.state != State::Off)
            .map(|c| c.connector)
            .collect()
    }

    pub fn connector(&self, id: &str) -> Result<Connector> {
        all(&self.settings())
            .into_iter()
            .find(|c| c.id == id)
            .context("This connector is no longer in the list")
    }

    async fn turn(&self, id: &str, on: bool) -> Result<()> {
        self.stale.lock().remove(id);
        let mut s = self.settings();
        s.connected.retain(|c| c != id);
        if on {
            s.connected.push(id.into());
        }
        self.set_settings(s).await
    }

    /// Turns a connector on after proving that it works. `open` shows a sign-in page.
    pub async fn connect(
        &self,
        id: &str,
        token: Option<String>,
        open: impl Fn(&str) + Send,
    ) -> Result<()> {
        let c = self.connector(id)?;
        match &c.kind {
            Kind::Browser => {
                if browser::found().is_empty() {
                    bail!("I could not find Chrome, Edge or Firefox on this PC.");
                }
            }
            Kind::Claude => claude::check().await?,
            Kind::Http { .. } | Kind::Local { .. } => {
                let old = self.vault.get(id);
                let token = token
                    .map(|t| t.trim().to_string())
                    .filter(|t| !t.is_empty());
                if let Some(t) = &token {
                    self.vault.set(
                        id,
                        Some(&serde_json::to_string(&service::Saved::Token(t.clone()))?),
                    )?;
                }
                let r = self.prove(&c, token.is_some(), &open).await;
                if let Err(e) = r {
                    if token.is_some() {
                        self.vault.set(id, old.as_deref())?;
                    }
                    return Err(e);
                }
            }
        }
        self.turn(id, true).await
    }

    async fn prove(&self, c: &Connector, token: bool, open: &(impl Fn(&str) + Send)) -> Result<()> {
        let first = service::Service::open(self, c).await;
        match (first, &c.kind) {
            (Ok(s), _) => {
                s.tools().await?;
                Ok(())
            }
            (Err(e), _) if !service::wants_sign_in(&e) => Err(e),
            (Err(_), _) if token => {
                bail!("{} did not accept this token. Check that you copied all of it and that it has not expired.", c.name)
            }
            (Err(_), Kind::Http { token: true, .. }) => {
                bail!("{} needs a token.", c.name)
            }
            (Err(_), _) => {
                service::sign_in(self, c, open).await?;
                service::Service::open(self, c).await?.tools().await?;
                Ok(())
            }
        }
    }

    pub async fn disconnect(&self, id: &str) -> Result<()> {
        self.vault.set(id, None)?;
        if id == "browser" {
            self.close_browser().await;
        }
        self.turn(id, false).await
    }

    pub async fn add_connector(&self, name: &str, kind: Kind) -> Result<String> {
        let name = name.trim();
        if name.is_empty() {
            bail!("Give the connector a name.");
        }
        match &kind {
            Kind::Http { url, .. } => check_url(url)?,
            Kind::Local { command, .. } if command.trim().is_empty() => {
                bail!("Enter the command that starts the server.")
            }
            Kind::Local { .. } => {}
            _ => bail!("This kind of connector is already in the list."),
        }
        let mut s = self.settings();
        let id = format!("own-{}", crate::settings::new_id());
        s.connectors.push(Connector {
            id: id.clone(),
            name: name.chars().take(40).collect(),
            about: "Added by you.".into(),
            kind,
            own: true,
        });
        self.set_settings(s).await?;
        Ok(id)
    }

    pub async fn remove_connector(&self, id: &str) -> Result<()> {
        self.disconnect(id).await?;
        let mut s = self.settings();
        s.connectors.retain(|c| c.id != id);
        self.set_settings(s).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_must_be_safe() {
        for ok in [
            "https://mcp.example.com/mcp",
            "http://127.0.0.1:3000/mcp",
            "http://localhost:3000",
        ] {
            assert!(check_url(ok).is_ok(), "{ok}");
        }
        for no in [
            "http://example.com",
            "file:///etc/passwd",
            "example.com",
            "https://me:pw@example.com",
        ] {
            assert!(check_url(no).is_err(), "{no}");
        }
        for c in presets() {
            if let Kind::Http { url, .. } = &c.kind {
                assert!(check_url(url).is_ok(), "{url}");
            }
        }
    }
}
