use crate::downloads::fetch_url;
use crate::engines::{releases, Release};
use crate::paths::Paths;
use crate::{Core, Event};
use anyhow::{Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub const REPO: &str = "FerraroGage/lumus";
pub const SETUP: &str = "Lumus-Setup-x64.exe";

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
    let size = a.size;
    // Downloaded on an earlier day and never installed.
    if dest.is_file() {
        let (d, want) = (dest.clone(), sha.to_string());
        if tokio::task::spawn_blocking(move || {
            hash(&d).is_ok_and(|h| h.eq_ignore_ascii_case(&want))
        })
        .await?
        {
            return Ok(dest);
        }
        let _ = std::fs::remove_file(&dest);
    }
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

fn hash(p: &Path) -> std::io::Result<String> {
    let mut h = Sha256::new();
    std::io::copy(&mut std::fs::File::open(p)?, &mut h)?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Installers of versions that are no longer newer than this one.
fn tidy(paths: &Paths) {
    let Ok(dir) = std::fs::read_dir(paths.root.join("update")) else {
        return;
    };
    for f in dir.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let version = name.split(&format!("-{SETUP}")).next().unwrap_or("");
        if !newer(version, env!("CARGO_PKG_VERSION")) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// Looks for a new version now and then, downloads it quietly and leaves it to be installed
/// when the app closes, so nobody is interrupted.
pub async fn keep_current(core: Arc<Core>) {
    tidy(&core.paths);
    tokio::time::sleep(Duration::from_secs(10)).await;
    loop {
        if core.settings().check_updates {
            if let Err(e) = fetch(&core).await {
                tracing::warn!("update: {e:#}");
            }
        }
        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
    }
}

async fn fetch(core: &Arc<Core>) -> Result<()> {
    let Some(u) = check(&core.http).await?.filter(|u| u.automatic) else {
        return Ok(());
    };
    let exe = download(&core.http, &core.paths, &mut |_, _| {}).await?;
    let mut staged = core.staged_update.lock();
    if staged.as_ref() != Some(&exe) {
        tracing::info!(
            "version {} is downloaded and installs on closing",
            u.version
        );
        *staged = Some(exe);
        core.emit(Event::UpdateReady { update: u });
    }
    Ok(())
}

/// Called as the app closes. The installer waits for it to be gone.
pub fn install_on_exit(core: &Core) {
    let staged = core.staged_update.lock().take();
    if let Some(exe) = staged.filter(|_| core.settings().check_updates) {
        let mut cmd = std::process::Command::new(exe);
        cmd.args(["--update", "--silent", "--no-launch", "--wait-pid"])
            .arg(std::process::id().to_string());
        if let Err(e) = crate::proc::spawn_detached(&mut cmd) {
            tracing::error!("the update could not be started: {e}");
        }
    }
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
