use crate::downloads::fetch_url;
use crate::engines::{releases, Release};
use crate::paths::Paths;
use anyhow::{Context, Result};
use serde::Serialize;
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;

pub const REPO: &str = "FerraroGage/luminaire";
pub const SETUP: &str = "Luminaire-Setup-x64.exe";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub version: String,
    pub notes: String,
    pub url: String,
    /// False where there is no installer to run, so the page is opened instead.
    pub automatic: bool,
}

fn newer(tag: &str, current: &str) -> bool {
    match (
        semver::Version::parse(tag.trim_start_matches('v')),
        semver::Version::parse(current),
    ) {
        (Ok(a), Ok(b)) => a > b,
        _ => false,
    }
}

async fn latest(http: &reqwest::Client) -> Result<Option<Release>> {
    let v = releases(http, REPO, 10).await?;
    Ok(v.into_iter()
        .find(|r| !r.draft && !r.prerelease && newer(&r.tag_name, env!("CARGO_PKG_VERSION"))))
}

pub async fn check(http: &reqwest::Client) -> Result<Option<Update>> {
    Ok(latest(http).await?.map(|r| Update {
        version: r.tag_name.trim_start_matches('v').to_string(),
        notes: r.body.clone().unwrap_or_default(),
        url: r.html_url.clone(),
        automatic: cfg!(windows)
            && r.assets
                .iter()
                .any(|a| a.name == SETUP && a.digest.is_some()),
    }))
}

pub async fn download(
    http: &reqwest::Client,
    paths: &Paths,
    on: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<PathBuf> {
    let r = latest(http)
        .await?
        .context("You already have the newest version")?;
    let a = r
        .assets
        .iter()
        .find(|a| a.name == SETUP)
        .context("This release has no Windows installer")?;
    let sha = a
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .context("This release has no checksum, so it was not downloaded")?;
    let dest = paths.root.join("update").join(format!(
        "{}-{SETUP}",
        r.tag_name.trim_start_matches('v').replace(['/', '\\'], "_")
    ));
    let _ = std::fs::remove_file(&dest);
    let size = a.size;
    fetch_url(
        http,
        &a.browser_download_url,
        &dest,
        size,
        Some(sha),
        "",
        REPO,
        &CancellationToken::new(),
        &mut |n, _| on(n, size),
    )
    .await?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    #[test]
    fn compares_versions() {
        assert!(super::newer("v1.2.0", "1.1.9"));
        assert!(!super::newer("v1.0.0", "1.0.0"));
        assert!(!super::newer("nightly", "1.0.0"));
    }
}
