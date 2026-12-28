//! Finds, downloads and unpacks the engines: llama.cpp for text,
//! stable-diffusion.cpp for pictures and video, and sherpa-onnx for speech.

use crate::catalog::Role;
use crate::downloads::fetch_url;
use crate::hardware::Hardware;
use crate::paths::{write_atomic, Paths};
use crate::settings::Backend;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Text,
    Image,
    Speech,
}

impl Engine {
    pub const ALL: [Engine; 3] = [Engine::Text, Engine::Image, Engine::Speech];
    pub fn repo(self) -> &'static str {
        match self {
            Engine::Text => "ggml-org/llama.cpp",
            Engine::Image => "leejet/stable-diffusion.cpp",
            Engine::Speech => "k2-fsa/sherpa-onnx",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Engine::Text => "Text engine",
            Engine::Image => "Picture and video engine",
            Engine::Speech => "Voice engine",
        }
    }
    fn dir(self) -> &'static str {
        match self {
            Engine::Text => "text",
            Engine::Image => "image",
            Engine::Speech => "speech",
        }
    }
    /// Name of this engine in the download list.
    pub fn job(self) -> String {
        format!("engine-{}", self.dir())
    }
    pub fn from_job(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.job() == id)
    }
    pub fn for_role(r: Role) -> Self {
        match r {
            Role::Chat | Role::Code | Role::Embed => Engine::Text,
            Role::Image | Role::Video => Engine::Image,
            Role::Speech | Role::Listen => Engine::Speech,
        }
    }
    fn exes(self) -> &'static [&'static str] {
        match self {
            Engine::Text => &["llama-server"],
            Engine::Image => &["sd-cli", "sd"],
            Engine::Speech => &["sherpa-onnx-offline-tts"],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub engine: Engine,
    pub tag: String,
    pub backend: Backend,
    pub exe: PathBuf,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    pub browser_download_url: String,
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

pub fn resolve_backend(b: Backend, hw: &Hardware) -> Backend {
    match b {
        // Vulkan runs on NVIDIA, AMD and Intel cards and is a fraction of the CUDA download.
        Backend::Auto if hw.vram_mb() > 0 => Backend::Vulkan,
        Backend::Auto => Backend::Cpu,
        b => b,
    }
}

/// Picks the archives for this system. The first is the engine, the rest are libraries it needs.
pub fn choose<'a>(
    assets: &'a [Asset],
    engine: Engine,
    backend: Backend,
    os: &str,
    arch: &str,
) -> Vec<&'a Asset> {
    let arch_words: &[&str] = if arch == "aarch64" {
        &["arm64", "aarch64"]
    } else {
        &["x64", "x86_64", "amd64"]
    };
    let os_words: &[&str] = match os {
        "windows" => &["-win-", "windows"],
        "macos" => &["macos", "darwin"],
        _ => &["ubuntu", "linux"],
    };
    let archive = |n: &str| n.ends_with(".zip") || n.ends_with(".tar.gz");
    let mut c: Vec<(&Asset, String)> = assets
        .iter()
        .map(|a| (a, a.name.to_lowercase()))
        .filter(|(_, n)| {
            archive(n)
                && !n.starts_with("cudart")
                && os_words.iter().any(|w| n.contains(w))
                && arch_words.iter().any(|w| n.contains(w))
        })
        .collect();
    let gpu = [
        "vulkan", "cuda", "rocm", "hip", "sycl", "openvino", "opencl", "kleidiai", "metal",
        "radeon",
    ];
    let is_plain = |n: &str| !gpu.iter().any(|g| n.contains(g));
    match backend {
        Backend::Cuda => c.retain(|(_, n)| n.contains("cuda")),
        Backend::Vulkan | Backend::Auto => c.retain(|(_, n)| n.contains("vulkan")),
        Backend::Cpu => {
            c.retain(|(_, n)| is_plain(n));
            // Newer CPU builds pick the right instruction set by themselves; older image
            // engine releases ship one archive per set, and AVX2 suits nearly every PC.
            c.sort_by_key(|(_, n)| {
                (
                    n.contains("avx512") || n.contains("noavx"),
                    !n.contains("cpu"),
                    !n.contains("avx2"),
                )
            });
        }
    }
    // Several CUDA versions may be offered. The oldest works with the widest range of drivers.
    if backend == Backend::Cuda {
        c.sort_by(|a, b| a.1.cmp(&b.1));
    }
    let _ = engine;
    let Some((main, name)) = c.first().cloned() else {
        return vec![];
    };
    let mut out = vec![main];
    if backend == Backend::Cuda {
        let key = |n: &str| {
            n.split("cuda").last().map(|s| {
                s.trim_start_matches('-')
                    .split(['.', '-'])
                    .next()
                    .unwrap_or("")
                    .to_string()
            })
        };
        let want = key(&name);
        let rt: Vec<&Asset> = assets
            .iter()
            .filter(|a| {
                let n = a.name.to_lowercase();
                n.starts_with("cudart") && os_words.iter().any(|w| n.contains(w))
            })
            .collect();
        let hit = rt.iter().find(|a| {
            a.name
                .to_lowercase()
                .contains(&format!("cuda-{}", want.clone().unwrap_or_default()))
                || a.name
                    .to_lowercase()
                    .contains(&format!("cu{}", want.clone().unwrap_or_default()))
        });
        if let Some(a) = hit.or(rt.first()) {
            out.push(a);
        }
    }
    out
}

/// The build's own tests answer in GitHub's place to try out an update.
fn api() -> String {
    std::env::var("LUMUS_GITHUB_API").unwrap_or_else(|_| "https://api.github.com".into())
}

pub async fn releases(http: &reqwest::Client, repo: &str, n: u32) -> Result<Vec<Release>> {
    let mut req = http
        .get(format!("{}/repos/{repo}/releases?per_page={n}", api()))
        .header("Accept", "application/vnd.github+json");
    // Only set on build servers, where the shared address runs into the anonymous limit.
    if let Ok(t) = std::env::var("LUMUS_GITHUB_TOKEN") {
        req = req.bearer_auth(t);
    }
    let r = req
        .send()
        .await
        .context("Could not reach GitHub. Check your internet connection.")?;
    if r.status().as_u16() == 403 || r.status().as_u16() == 429 {
        bail!("GitHub is limiting requests from your network. Try again in an hour.");
    }
    Ok(r.error_for_status()?.json().await?)
}

pub fn installed(paths: &Paths, engine: Engine) -> Option<Installed> {
    let key = match engine {
        Engine::Text => "LUMUS_TEXT_ENGINE",
        Engine::Image => "LUMUS_IMAGE_ENGINE",
        Engine::Speech => "LUMUS_SPEECH_ENGINE",
    };
    if let Some(exe) = std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Some(Installed {
            engine,
            tag: "local build".into(),
            backend: Backend::Cpu,
            exe,
        });
    }
    let b = std::fs::read(paths.engines().join(format!("{}.json", engine.dir()))).ok()?;
    let i: Installed = serde_json::from_slice(&b).ok()?;
    i.exe.is_file().then_some(i)
}

fn holds(all: &[u8], name: &[u8]) -> bool {
    all.split(|b| *b == 0).any(|w| w == &name[1..name.len() - 1])
}

/// Whether an engine can run this kind of model. The names of all kinds are inside its library.
pub fn knows(i: &Installed, kind: &str) -> bool {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static SEEN: Mutex<Option<HashMap<(PathBuf, String), bool>>> = Mutex::new(None);
    let key = (i.exe.clone(), kind.to_string());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_with(HashMap::new);
    if let Some(k) = seen.get(&key) {
        return *k;
    }
    // Written down beside the engine, since looking through it takes a while.
    let note = i.exe.with_file_name(format!("lumus-{kind}.txt"));
    if let Ok(t) = std::fs::read_to_string(&note) {
        let known = t.trim() == "yes";
        seen.insert(key, known);
        return known;
    }
    let name = [b"\0", kind.as_bytes(), b"\0"].concat();
    let known = i
        .exe
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().contains("llama"))
        .filter_map(|f| std::fs::read(f.path()).ok())
        .any(|b| holds(&b, &name));
    let _ = std::fs::write(note, if known { "yes" } else { "no" });
    seen.insert(key, known);
    known
}

pub async fn install(
    http: &reqwest::Client,
    paths: &Paths,
    engine: Engine,
    backend: Backend,
    cancel: &CancellationToken,
    on: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<Installed> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    if engine == Engine::Speech {
        let assets = speech_assets(http, os, arch).await?;
        return unpack(
            http,
            paths,
            engine,
            Backend::Cpu,
            SPEECH_VERSION.into(),
            assets,
            cancel,
            on,
        )
        .await;
    }
    let rel = releases(http, engine.repo(), 8).await?;
    // A brand-new release can be missing files while its builds are still uploading.
    let (tag, assets) = rel
        .iter()
        .filter(|r| !r.draft)
        .find_map(|r| {
            let c = choose(&r.assets, engine, backend, os, arch);
            (!c.is_empty()).then(|| {
                (
                    r.tag_name.clone(),
                    c.into_iter().cloned().collect::<Vec<_>>(),
                )
            })
        })
        .with_context(|| {
            format!(
                "No {} download exists for this system. Try another engine type in Settings.",
                engine.label().to_lowercase()
            )
        })?;
    unpack(http, paths, engine, backend, tag, assets, cancel, on).await
}

/// The voice engine is published as Python packages. They are plain archives with the
/// program inside, and the package index gives a checksum for each. Pinned, because its
/// options change between versions.
const SPEECH_VERSION: &str = "2.0.4";

async fn speech_assets(http: &reqwest::Client, os: &str, arch: &str) -> Result<Vec<Asset>> {
    #[derive(Deserialize)]
    struct Digests {
        sha256: String,
    }
    #[derive(Deserialize)]
    struct File {
        filename: String,
        size: u64,
        url: String,
        digests: Digests,
    }
    #[derive(Deserialize)]
    struct Index {
        urls: Vec<File>,
    }
    let want = match (os, arch) {
        ("windows", "aarch64") => "win_arm64",
        ("windows", _) => "win_amd64",
        ("linux", "aarch64") => "linux2014_aarch64",
        ("linux", _) => "linux2014_x86_64",
        _ => bail!("The voice engine has no download for this system."),
    };
    let mut out = vec![];
    for pack in ["sherpa-onnx-bin", "sherpa-onnx-core"] {
        let r = http.get(format!("https://pypi.org/pypi/{pack}/{SPEECH_VERSION}/json")).send().await.context("Could not reach the download server for the voice engine. Check your internet connection.")?;
        let i: Index = r.error_for_status()?.json().await?;
        let f = i
            .urls
            .into_iter()
            .find(|f| f.filename.ends_with(".whl") && f.filename.contains(want))
            .context("The voice engine has no download for this system.")?;
        out.push(Asset {
            name: f.filename,
            size: f.size,
            browser_download_url: f.url,
            digest: Some(format!("sha256:{}", f.digests.sha256)),
        });
    }
    Ok(out)
}

/// Folders with libraries the engine needs that are not beside it.
pub fn library_dirs(i: &Installed) -> Vec<PathBuf> {
    libraries_of(&i.exe).into_iter().collect()
}

#[allow(clippy::too_many_arguments)]
async fn unpack(
    http: &reqwest::Client,
    paths: &Paths,
    engine: Engine,
    backend: Backend,
    tag: String,
    assets: Vec<Asset>,
    cancel: &CancellationToken,
    on: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<Installed> {
    let old = installed(paths, engine);
    let safe_tag: String = tag
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dir = paths.engines().join(format!(
        "{}-{safe_tag}-{}",
        engine.dir(),
        format!("{backend:?}").to_lowercase()
    ));
    let total: u64 = assets.iter().map(|a| a.size).sum();
    let mut base = 0;
    let tmp = paths.engines().join("download");
    tokio::fs::create_dir_all(&tmp).await?;
    for a in &assets {
        let name = Path::new(&a.name).file_name().context("bad archive name")?;
        let file = tmp.join(name);
        let sha = a.digest.as_deref().and_then(|d| d.strip_prefix("sha256:"));
        fetch_url(
            http,
            &a.browser_download_url,
            &file,
            a.size,
            sha,
            "",
            engine.repo(),
            cancel,
            &mut |n, _| on(base + n, total),
        )
        .await?;
        base += a.size;
        let (f, d) = (file.clone(), dir.clone());
        tokio::task::spawn_blocking(move || extract(&f, &d))
            .await?
            .context("The engine download could not be unpacked")?;
        tokio::fs::remove_file(&file).await.ok();
    }
    let mut exe = find_exe(&dir, engine)
        .context("The engine download did not contain the program it should")?;
    if cfg!(windows) && engine == Engine::Speech {
        exe = beside_libraries(exe)?;
    }
    let i = Installed {
        engine,
        tag,
        backend,
        exe,
    };
    write_atomic(
        &paths.engines().join(format!("{}.json", engine.dir())),
        &serde_json::to_vec_pretty(&i)?,
    )?;
    if let Some(o) = old {
        // Best effort: files of a running engine stay until the next update.
        if let Ok(rel) = o.exe.strip_prefix(paths.engines()) {
            if let Some(first) = rel.components().next() {
                let p = paths.engines().join(first);
                if p != dir {
                    let _ = std::fs::remove_dir_all(p);
                }
            }
        }
    }
    Ok(i)
}

/// Another program from the same download as the voice engine.
pub fn sibling(i: &Installed, name: &str) -> Result<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let here = i.exe.with_file_name(&file);
    if here.is_file() {
        return Ok(here);
    }
    let top = i
        .exe
        .ancestors()
        .find(|d| d.join("sherpa_onnx").is_dir())
        .context("The voice engine download is incomplete. Update the engines in Settings.")?;
    let found = walkdir::WalkDir::new(top)
        .into_iter()
        .flatten()
        .find(|e| e.file_name().to_string_lossy() == file && e.file_type().is_file())
        .context("The voice engine download is incomplete. Update the engines in Settings.")?
        .into_path();
    if cfg!(windows) {
        return beside_libraries(found);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&found, std::fs::Permissions::from_mode(0o755));
    }
    Ok(found)
}

/// Windows brings its own copy of a library that the voice engine needs in another version,
/// and prefers it to anything in PATH. Only the program's own folder comes before it.
fn beside_libraries(exe: PathBuf) -> Result<PathBuf> {
    let lib = libraries_of(&exe).context("The voice engine download is incomplete")?;
    let to = lib.join(exe.file_name().context("bad program name")?);
    if to != exe {
        std::fs::copy(&exe, &to)?;
    }
    Ok(to)
}

fn libraries_of(exe: &Path) -> Option<PathBuf> {
    let top = exe.ancestors().find(|d| d.join("sherpa_onnx").is_dir())?;
    Some(top.join("sherpa_onnx").join("lib"))
}

fn find_exe(dir: &Path, engine: Engine) -> Option<PathBuf> {
    for want in engine.exes() {
        let name = format!("{want}{}", std::env::consts::EXE_SUFFIX);
        if let Some(e) = walkdir::WalkDir::new(dir)
            .into_iter()
            .flatten()
            .find(|e| e.file_name().to_string_lossy() == name && e.file_type().is_file())
        {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o755));
            }
            return Some(e.into_path());
        }
    }
    None
}

pub fn extract(archive: &Path, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let f = std::fs::File::open(archive)?;
    if archive.to_string_lossy().ends_with(".tar.gz") {
        // The tar crate refuses entries that leave the target folder.
        tar::Archive::new(flate2::read::GzDecoder::new(f)).unpack(dir)?;
        return Ok(());
    }
    let mut z = zip::ZipArchive::new(f)?;
    for i in 0..z.len() {
        let mut e = z.by_index(i)?;
        let Some(rel) = e.enclosed_name() else {
            bail!("unsafe path in archive")
        };
        let out = dir.join(rel);
        if e.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(p) = out.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::io::copy(&mut e, &mut std::fs::File::create(&out)?)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(names: &[&str]) -> Vec<Asset> {
        names
            .iter()
            .map(|n| Asset {
                name: n.to_string(),
                size: 1,
                browser_download_url: String::new(),
                digest: None,
            })
            .collect()
    }

    #[test]
    fn picks_text_engine() {
        let v = a(&[
            "cudart-llama-b9000-bin-ubuntu-cuda-12.8-x64.tar.gz",
            "cudart-llama-bin-win-cuda-12.4-x64.zip",
            "cudart-llama-bin-win-cuda-13.1-x64.zip",
            "llama-b9000-bin-win-cuda-12.4-x64.zip",
            "llama-b9000-bin-win-cuda-13.1-x64.zip",
            "llama-b9000-bin-win-cpu-x64.zip",
            "llama-b9000-bin-win-cpu-arm64.zip",
            "llama-b9000-bin-win-vulkan-x64.zip",
            "llama-b9000-bin-win-hip-radeon-x64.zip",
            "llama-b9000-bin-ubuntu-x64.tar.gz",
            "llama-b9000-bin-ubuntu-vulkan-x64.tar.gz",
            "llama-b9000-xcframework.zip",
        ]);
        let n = |b, os| {
            choose(&v, Engine::Text, b, os, "x86_64")
                .iter()
                .map(|a| a.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            n(Backend::Vulkan, "windows"),
            ["llama-b9000-bin-win-vulkan-x64.zip"]
        );
        assert_eq!(
            n(Backend::Cpu, "windows"),
            ["llama-b9000-bin-win-cpu-x64.zip"]
        );
        assert_eq!(
            n(Backend::Cuda, "windows"),
            [
                "llama-b9000-bin-win-cuda-12.4-x64.zip",
                "cudart-llama-bin-win-cuda-12.4-x64.zip"
            ]
        );
        assert_eq!(
            n(Backend::Cpu, "linux"),
            ["llama-b9000-bin-ubuntu-x64.tar.gz"]
        );
    }

    #[test]
    fn picks_image_engine() {
        let v = a(&[
            "cudart-sd-bin-win-cu12.2.0-x64.zip",
            "sd-master-abc-bin-Linux-Ubuntu-24.04-x86_64.zip",
            "sd-master-abc-bin-Linux-Ubuntu-24.04-x86_64-vulkan.zip",
            "sd-master-abc-bin-win-avx-x64.zip",
            "sd-master-abc-bin-win-avx2-x64.zip",
            "sd-master-abc-bin-win-avx512-x64.zip",
            "sd-master-abc-bin-win-noavx-x64.zip",
            "sd-master-abc-bin-win-cuda12-x64.zip",
            "sd-master-abc-bin-win-vulkan-x64.zip",
            "sd-master-abc-bin-win-rocm-x64.zip",
        ]);
        let n = |b, os| {
            choose(&v, Engine::Image, b, os, "x86_64")
                .iter()
                .map(|a| a.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            n(Backend::Vulkan, "windows"),
            ["sd-master-abc-bin-win-vulkan-x64.zip"]
        );
        assert_eq!(
            n(Backend::Cpu, "windows"),
            ["sd-master-abc-bin-win-avx2-x64.zip"]
        );
        assert_eq!(
            n(Backend::Cuda, "windows"),
            [
                "sd-master-abc-bin-win-cuda12-x64.zip",
                "cudart-sd-bin-win-cu12.2.0-x64.zip"
            ]
        );
        assert_eq!(
            n(Backend::Cpu, "linux"),
            ["sd-master-abc-bin-Linux-Ubuntu-24.04-x86_64.zip"]
        );
    }

    #[test]
    fn voice_engine_moves_to_its_libraries() {
        let t = tempfile::tempdir().unwrap();
        let lib = t.path().join("sherpa_onnx/lib");
        let bin = t.path().join("bin-2.0.data/data/Scripts");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("tts.exe"), "x").unwrap();
        let exe = beside_libraries(bin.join("tts.exe")).unwrap();
        assert_eq!(exe, lib.join("tts.exe"));
        assert!(exe.is_file());
        // Doing it again must not empty the file.
        assert_eq!(beside_libraries(exe.clone()).unwrap(), exe);
        assert_eq!(std::fs::read(&exe).unwrap(), b"x");
    }

    #[test]
    fn refuses_archives_that_escape() {
        use std::io::Write;
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("x.zip");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        z.start_file("../evil.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(b"x").unwrap();
        z.finish().unwrap();
        assert!(extract(&p, &t.path().join("out")).is_err());
        assert!(!t.path().join("evil.txt").exists());
    }
}
