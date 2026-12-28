use crate::catalog::{FileKind, ModelFile};
use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Queued,
    Downloading,
    Checking,
    Paused,
    Failed,
    Done,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub id: String,
    pub name: String,
    pub status: Status,
    pub done: u64,
    pub total: u64,
    pub speed: u64,
    pub error: Option<String>,
}

pub fn hf_base() -> String {
    std::env::var("HF_ENDPOINT")
        .ok()
        .filter(|s| s.starts_with("http"))
        .unwrap_or_else(|| "https://huggingface.co".into())
        .trim_end_matches('/')
        .to_string()
}

/// No total timeout: model files take hours on a slow line. A stalled read still fails.
pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("Lumus/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()
        .expect("http client")
}

#[derive(Debug, Deserialize)]
struct Lfs {
    oid: String,
    size: u64,
}

#[derive(Debug, Deserialize)]
struct PathInfo {
    #[serde(default)]
    size: u64,
    lfs: Option<Lfs>,
}

fn auth(r: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
    if token.is_empty() {
        r
    } else {
        r.bearer_auth(token)
    }
}

fn explain(status: reqwest::StatusCode, repo: &str) -> anyhow::Error {
    match status.as_u16() {
        401 | 403 => anyhow::anyhow!("Hugging Face wants you to accept this model's terms first. Open huggingface.co/{repo}, accept them, then add your access token in Settings."),
        404 => anyhow::anyhow!("This file is no longer on Hugging Face ({repo})."),
        429 => anyhow::anyhow!("Hugging Face is limiting downloads right now. Try again in a few minutes."),
        s => anyhow::anyhow!("Hugging Face answered with error {s}."),
    }
}

/// Size and SHA-256 as published by the repo.
async fn lookup(
    http: &reqwest::Client,
    f: &ModelFile,
    token: &str,
) -> Result<(u64, Option<String>)> {
    let url = format!("{}/api/models/{}/paths-info/main", hf_base(), f.repo);
    let r = auth(
        http.post(url)
            .json(&serde_json::json!({ "paths": [f.path] })),
        token,
    )
    .send()
    .await
    .context("Could not reach Hugging Face. Check your internet connection.")?;
    if !r.status().is_success() {
        return Err(explain(r.status(), &f.repo));
    }
    let v: Vec<PathInfo> = r.json().await?;
    let i = v
        .into_iter()
        .next()
        .ok_or_else(|| explain(reqwest::StatusCode::NOT_FOUND, &f.repo))?;
    Ok(match i.lfs {
        Some(l) => (l.size, Some(l.oid)),
        None => (i.size, None),
    })
}

/// Downloads one file, picking up a partial one, and only gives it its real
/// name once the checksum matches. `on` gets bytes on disk so far.
pub async fn fetch(
    http: &reqwest::Client,
    f: &ModelFile,
    dest: &Path,
    token: &str,
    cancel: &CancellationToken,
    on: &mut (dyn FnMut(u64, bool) + Send),
) -> Result<()> {
    if dest.is_file() {
        return Ok(());
    }
    let (size, sha) = lookup(http, f, token).await?;
    let mut url = format!("{}/{}/resolve/main/", hf_base(), f.repo);
    url.push_str(&f.path.split('/').map(encode).collect::<Vec<_>>().join("/"));
    fetch_url(
        http,
        &url,
        dest,
        size,
        sha.as_deref(),
        token,
        &f.repo,
        cancel,
        on,
    )
    .await
}

pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub async fn fetch_url(
    http: &reqwest::Client,
    url: &str,
    dest: &Path,
    size: u64,
    sha: Option<&str>,
    token: &str,
    source: &str,
    cancel: &CancellationToken,
    on: &mut (dyn FnMut(u64, bool) + Send),
) -> Result<()> {
    let dir = dest.parent().context("bad path")?;
    tokio::fs::create_dir_all(dir)
        .await
        .with_context(|| format!("Could not create {}", dir.display()))?;
    let mut name = dest.file_name().context("bad path")?.to_os_string();
    name.push(".part");
    let part = dest.with_file_name(name);

    let mut tries = 0;
    let mut have = tokio::fs::metadata(&part)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    if size > 0 && have > size {
        tokio::fs::remove_file(&part).await?;
        have = 0;
    }
    if let Some(free) = crate::hardware::free_space(dir) {
        let left = size.saturating_sub(have);
        if free < left + 500_000_000 {
            bail!(
                "Not enough disk space. This needs {:.1} GB and {:.1} GB is free.",
                left as f64 / 1e9,
                free as f64 / 1e9
            );
        }
    }
    on(have, false);

    while size == 0 || have < size {
        let before = have;
        match stream_once(http, url, &part, &mut have, token, source, cancel, on).await {
            Ok(()) if size == 0 => break,
            Ok(()) => {}
            Err(e) if cancel.is_cancelled() => return Err(e),
            Err(e) => {
                // Progress resets the count, so a flaky line can still finish a big file.
                tries = if have > before { 1 } else { tries + 1 };
                if tries >= 5 || e.is::<Fatal>() {
                    return Err(e);
                }
                tracing::warn!("download interrupted, retrying: {e:#}");
                tokio::select! {
                    _ = cancel.cancelled() => bail!("paused"),
                    _ = tokio::time::sleep(Duration::from_secs(2 * tries)) => {}
                }
            }
        }
    }

    if let Some(want) = sha {
        on(have, true);
        let got = sha256(&part, cancel).await?;
        if !got.eq_ignore_ascii_case(want) {
            tokio::fs::remove_file(&part).await.ok();
            bail!("The downloaded file was damaged, so it was removed. Try the download again.");
        }
    }
    tokio::fs::rename(&part, dest).await?;
    Ok(())
}

#[derive(Debug)]
struct Fatal(String);
impl std::fmt::Display for Fatal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Fatal {}

#[allow(clippy::too_many_arguments)]
async fn stream_once(
    http: &reqwest::Client,
    url: &str,
    part: &Path,
    have: &mut u64,
    token: &str,
    source: &str,
    cancel: &CancellationToken,
    on: &mut (dyn FnMut(u64, bool) + Send),
) -> Result<()> {
    let mut req = auth(http.get(url), token);
    if *have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let r = req
        .send()
        .await
        .context("Could not reach the download server. Check your internet connection.")?;
    let st = r.status();
    if st.is_client_error() && st.as_u16() != 408 && st.as_u16() != 429 {
        return Err(Fatal(explain(st, source).to_string()).into());
    }
    if !st.is_success() {
        return Err(explain(st, source));
    }
    let resumed = st.as_u16() == 206;
    if !resumed {
        *have = 0;
    }
    let mut out = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(part)
        .await?;
    let mut s = r.bytes_stream();
    loop {
        let chunk = tokio::select! {
            _ = cancel.cancelled() => { out.flush().await.ok(); bail!("paused") }
            c = s.next() => c,
        };
        match chunk {
            None => break,
            Some(Err(e)) => {
                out.flush().await.ok();
                return Err(e).context("The connection dropped.");
            }
            Some(Ok(b)) => {
                out.write_all(&b)
                    .await
                    .map_err(|e| Fatal(format!("Could not write to disk: {e}")))?;
                *have += b.len() as u64;
                on(*have, false);
            }
        }
    }
    out.flush().await?;
    out.sync_all().await.ok();
    Ok(())
}

pub async fn sha256(p: &Path, cancel: &CancellationToken) -> Result<String> {
    let mut f = tokio::fs::File::open(p).await?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 4 << 20];
    loop {
        if cancel.is_cancelled() {
            bail!("paused");
        }
        let n = f.read(&mut buf).await?;
        if n == 0 {
            return Ok(hex::encode(h.finalize()));
        }
        h.update(&buf[..n]);
    }
}

/// Smooths the speed readout and limits how often the UI is told.
pub struct Meter {
    last: Instant,
    bytes: u64,
    pub speed: f64,
}

impl Meter {
    pub fn new(bytes: u64) -> Self {
        Self {
            last: Instant::now(),
            bytes,
            speed: 0.0,
        }
    }
    pub fn tick(&mut self, bytes: u64) -> bool {
        let dt = self.last.elapsed().as_secs_f64();
        if dt < 0.4 {
            return false;
        }
        let now = bytes.saturating_sub(self.bytes) as f64 / dt;
        self.speed = if self.speed == 0.0 {
            now
        } else {
            self.speed * 0.7 + now * 0.3
        };
        self.last = Instant::now();
        self.bytes = bytes;
        true
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HubRepo {
    pub id: String,
    pub downloads: u64,
    pub likes: u64,
    pub gated: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubFile {
    pub path: String,
    pub size: u64,
    pub kind: FileKind,
    /// The later parts of a model that is split over several files.
    pub more: Vec<HubPart>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HubPart {
    pub path: String,
    pub size: u64,
}

/// "x-00002-of-00003.gguf" is part 2 of 3 of "x".
fn part_number(path: &str) -> Option<(&str, u32, u32)> {
    let stem = path.strip_suffix(".gguf")?;
    let (rest, total) = stem.rsplit_once("-of-")?;
    let (name, n) = rest.rsplit_once('-')?;
    Some((name, n.parse().ok()?, total.parse().ok()?))
}

/// Joins split models into one entry each and drops those with missing parts.
fn join_parts(files: Vec<HubFile>) -> Vec<HubFile> {
    let mut out: Vec<HubFile> = vec![];
    for f in &files {
        match part_number(&f.path) {
            None => out.push(f.clone()),
            Some((name, 1, total)) => {
                let more: Vec<HubPart> = (2..=total)
                    .filter_map(|n| {
                        files
                            .iter()
                            .find(|o| part_number(&o.path) == Some((name, n, total)))
                    })
                    .map(|o| HubPart {
                        path: o.path.clone(),
                        size: o.size,
                    })
                    .collect();
                if more.len() as u32 + 1 == total {
                    out.push(HubFile {
                        size: f.size,
                        more,
                        ..f.clone()
                    });
                }
            }
            Some(_) => {}
        }
    }
    out.sort_by_key(|f| f.size + f.more.iter().map(|m| m.size).sum::<u64>());
    out
}

pub async fn hub_search(http: &reqwest::Client, query: &str, token: &str) -> Result<Vec<HubRepo>> {
    let r = auth(http.get(format!("{}/api/models", hf_base())), token)
        .query(&[
            ("search", query),
            ("filter", "gguf"),
            ("sort", "downloads"),
            ("direction", "-1"),
            ("limit", "30"),
        ])
        .send()
        .await
        .context("Could not reach Hugging Face. Check your internet connection.")?;
    if !r.status().is_success() {
        return Err(explain(r.status(), "models"));
    }
    let v: Vec<serde_json::Value> = r.json().await?;
    Ok(v.iter()
        .filter_map(|m| {
            Some(HubRepo {
                id: m["id"].as_str()?.to_string(),
                downloads: m["downloads"].as_u64().unwrap_or(0),
                likes: m["likes"].as_u64().unwrap_or(0),
                gated: m["gated"].as_bool().unwrap_or(m["gated"].is_string()),
            })
        })
        .collect())
}

/// A model people are looking at right now.
#[derive(Clone, Debug)]
pub struct NewRepo {
    pub id: String,
    pub downloads: u64,
    pub gated: bool,
    pub created: String,
    pub created_ms: i64,
    /// What the engine calls this kind of model.
    pub family: String,
    /// How many numbers it is made of, as far as the site knows.
    pub numbers: u64,
    /// The model it was packed from.
    pub base: String,
}

/// Text models in the order of how much attention they get now.
pub async fn hub_new(http: &reqwest::Client, token: &str) -> Result<Vec<NewRepo>> {
    let mut q = vec![
        ("filter", "gguf"),
        ("sort", "trendingScore"),
        ("direction", "-1"),
        ("limit", "100"),
    ];
    q.extend(
        [
            "createdAt",
            "downloads",
            "gated",
            "tags",
            "gguf",
            "pipeline_tag",
        ]
        .map(|e| ("expand[]", e)),
    );
    let r = auth(http.get(format!("{}/api/models", hf_base())), token)
        .query(&q)
        .send()
        .await
        .context("Could not reach Hugging Face. Check your internet connection.")?;
    if !r.status().is_success() {
        return Err(explain(r.status(), "models"));
    }
    let v: Vec<serde_json::Value> = r.json().await?;
    Ok(v.iter()
        .filter(|m| {
            matches!(
                m["pipeline_tag"].as_str(),
                None | Some("text-generation" | "image-text-to-text")
            )
        })
        .filter_map(|m| {
            let created = m["createdAt"].as_str()?.to_string();
            let time = time::OffsetDateTime::parse(
                &created,
                &time::format_description::well_known::Rfc3339,
            )
            .ok()?;
            let base = m["tags"]
                .as_array()?
                .iter()
                .filter_map(|t| t.as_str()?.strip_prefix("base_model:"))
                .find(|t| !t.contains(':'))
                .unwrap_or("");
            Some(NewRepo {
                id: m["id"].as_str()?.to_string(),
                downloads: m["downloads"].as_u64().unwrap_or(0),
                gated: m["gated"].as_bool().unwrap_or(m["gated"].is_string()),
                created,
                created_ms: time.unix_timestamp() * 1000,
                family: m["gguf"]["architecture"].as_str()?.to_string(),
                numbers: m["gguf"]["total"].as_u64().unwrap_or(0),
                base: base.to_string(),
            })
        })
        .collect())
}

/// The start of the text its maker wrote about a model.
pub async fn hub_page(http: &reqwest::Client, repo: &str, token: &str) -> Result<String> {
    let mut r = auth(
        http.get(format!("{}/{repo}/raw/main/README.md", hf_base())),
        token,
    )
    .send()
    .await?
    .error_for_status()?;
    let mut b = vec![];
    while let Some(c) = r.chunk().await? {
        b.extend_from_slice(&c);
        if b.len() > 40_000 {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&b).into_owned())
}

pub async fn hub_files(http: &reqwest::Client, repo: &str, token: &str) -> Result<Vec<HubFile>> {
    let ok = repo.matches('/').count() == 1
        && repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
        && !repo.contains("..");
    anyhow::ensure!(
        ok,
        "That does not look like a Hugging Face model name. It should look like maker/model."
    );
    let r = auth(
        http.get(format!(
            "{}/api/models/{repo}/tree/main?recursive=true",
            hf_base()
        )),
        token,
    )
    .send()
    .await
    .context("Could not reach Hugging Face. Check your internet connection.")?;
    if !r.status().is_success() {
        return Err(explain(r.status(), repo));
    }
    let v: Vec<serde_json::Value> = r.json().await?;
    let out: Vec<HubFile> = v
        .iter()
        .filter_map(|f| {
            let path = f["path"].as_str()?.to_string();
            let l = path.to_lowercase();
            if !l.ends_with(".gguf") {
                return None;
            }
            let kind = if l.contains("mmproj") {
                FileKind::Vision
            } else if l.rsplit('/').next().is_some_and(|n| n.starts_with("mtp-")) {
                FileKind::Draft
            } else {
                FileKind::Model
            };
            Some(HubFile {
                size: f["lfs"]["size"].as_u64().or(f["size"].as_u64())?,
                path,
                kind,
                more: vec![],
            })
        })
        .collect();
    Ok(join_parts(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_split_models() {
        let f = |p: &str, size| HubFile {
            path: p.into(),
            size,
            kind: FileKind::Model,
            more: vec![],
        };
        let v = join_parts(vec![
            f("b-00002-of-00002.gguf", 7),
            f("b-00001-of-00002.gguf", 1),
            f("one.gguf", 3),
            f("gone-00001-of-00003.gguf", 1),
        ]);
        assert_eq!(
            v.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            ["one.gguf", "b-00001-of-00002.gguf"]
        );
        assert_eq!(v[1].more[0].size, 7);
    }
}
