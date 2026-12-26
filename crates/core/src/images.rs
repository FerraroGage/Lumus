//! Pictures and short videos, both drawn by stable-diffusion.cpp.

use crate::cards::Only;
use crate::catalog::{FileKind, Model, Role};
use crate::engines::Installed;
use crate::paths::Paths;
use crate::proc;
use crate::store::{now, ImageInfo, MediaKind};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ImageRequest {
    pub prompt: String,
    pub negative: String,
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub cfg: Option<f32>,
    pub seed: Option<i64>,
    pub model: Option<String>,
    pub video: bool,
    /// Length of a video.
    pub seconds: u32,
    /// Picture a video starts from.
    pub start: Option<PathBuf>,
    #[serde(skip)]
    pub frames: u32,
}

const MAX_SECONDS: u32 = 5;

fn side(v: u32, default: u32, step: u32) -> u32 {
    let v = if v == 0 { default } else { v };
    (v.clamp(256, 2048) + step / 2) / step * step
}

/// Width and height for "wide", "tall" or "square". Zeros mean the model's own size.
pub fn shape(m: &Model, s: &str) -> (u32, u32) {
    let d = m.image.clone().unwrap_or_default();
    if m.has(Role::Video) {
        return match s {
            "tall" => (d.height, d.width),
            "square" => (d.height * 5 / 4, d.height * 5 / 4),
            _ => (d.width, d.height),
        };
    }
    let n = if d.width == 0 { 1024 } else { d.width };
    match s {
        "wide" => (1216 * n / 1024, 832 * n / 1024),
        "tall" => (832 * n / 1024, 1216 * n / 1024),
        _ => (0, 0),
    }
}

pub fn fill(mut r: ImageRequest, m: &Model) -> Result<ImageRequest> {
    r.prompt = r.prompt.trim().to_string();
    if r.prompt.is_empty() {
        bail!("Describe what you want to see first.");
    }
    let d = m.image.clone().unwrap_or_default();
    let step = if r.video { 32 } else { 16 };
    r.width = side(r.width, if d.width == 0 { 1024 } else { d.width }, step);
    r.height = side(r.height, if d.height == 0 { 1024 } else { d.height }, step);
    if r.video {
        let want = if r.seconds == 0 {
            d.frames
        } else {
            r.seconds.min(MAX_SECONDS) * d.fps
        };
        // These models work in groups of frames plus the first.
        let group = if d.group == 0 { 4 } else { d.group };
        r.frames = want.max(group + 1) / group * group + 1;
        r.start = r.start.filter(|_| d.from_picture);
        if r.negative.trim().is_empty() {
            r.negative =
                "blurry, low quality, distorted, still picture, subtitles, watermark".into();
        }
    }
    r.steps = if r.steps == 0 {
        d.steps.max(1)
    } else {
        r.steps.min(100)
    };
    r.cfg = Some(r.cfg.unwrap_or(d.cfg).clamp(0.0, 30.0));
    r.seed = Some(
        r.seed
            .filter(|s| *s >= 0)
            .unwrap_or_else(|| rand::random_range(0..i32::MAX as i64)),
    );
    Ok(r)
}

fn args(
    m: &Model,
    r: &ImageRequest,
    models_dir: &Path,
    out: &Path,
    vram_mb: u64,
) -> Result<Vec<std::ffi::OsString>> {
    let d = m.image.clone().unwrap_or_default();
    let mut a: Vec<std::ffi::OsString> = vec![];
    if r.video {
        for v in [
            "-M",
            "vid_gen",
            "--video-frames",
            &r.frames.to_string(),
            "--fps",
            &d.fps.to_string(),
        ] {
            a.push(v.into());
        }
        if let Some(p) = &r.start {
            a.push("-i".into());
            a.push(p.into());
        }
    }
    let main = m
        .path_of(FileKind::Model, models_dir)
        .context("This model has no weights file")?;
    if !main.is_file() {
        bail!("{} is not downloaded. Get it on the Models page.", m.name);
    }
    a.push(if d.split { "--diffusion-model" } else { "-m" }.into());
    a.push(main.into());
    if let Some(v) = m.path_of(FileKind::Vae, models_dir) {
        a.push("--vae".into());
        a.push(v.into());
    }
    if let (Some(e), Some(flag)) = (m.path_of(FileKind::Encoder, models_dir), &d.encoder_flag) {
        a.push(flag.into());
        a.push(e.into());
    }
    for (kind, flag) in [
        (FileKind::Sound, "--audio-vae"),
        (FileKind::Connectors, "--embeddings-connectors"),
    ] {
        if let Some(p) = m.path_of(kind, models_dir) {
            a.push(flag.into());
            a.push(p.into());
        }
    }
    // The noise levels fit one number of steps only.
    if let Some(s) = d.sigmas.as_ref().filter(|_| r.steps == d.steps) {
        a.push("--sigmas".into());
        a.push(s.into());
    }
    for (k, v) in [
        ("-p", r.prompt.clone()),
        ("-W", r.width.to_string()),
        ("-H", r.height.to_string()),
        ("--steps", r.steps.to_string()),
        ("--cfg-scale", format!("{:.2}", r.cfg.unwrap_or(1.0))),
        ("--seed", r.seed.unwrap_or(42).to_string()),
    ] {
        a.push(k.into());
        a.push(v.into());
    }
    if !r.negative.trim().is_empty() {
        a.push("-n".into());
        a.push(r.negative.trim().into());
    }
    if let Some(s) = &d.sampler {
        a.push("--sampling-method".into());
        a.push(s.into());
    }
    a.push("-o".into());
    a.push(out.into());
    if vram_mb > 0 {
        a.push("--diffusion-fa".into());
        // Keep parts that are not in use in system memory unless the whole set fits.
        if !d.self_fit && m.size() / 1024 / 1024 + 3500 > vram_mb {
            a.push("--offload-to-cpu".into());
        }
        if vram_mb < 9000 || r.video {
            a.push("--vae-tiling".into());
        }
    }
    a.extend(d.extra.iter().map(Into::into));
    Ok(a)
}

/// Reads "3/8" out of a progress line, ignoring the bars shown while loading weights.
fn step_of(line: &str, steps: u32) -> Option<u32> {
    let tail = line.rsplit('|').next()?;
    let (a, rest) = tail.trim().split_once('/')?;
    let total: u32 = rest
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()?;
    let n: u32 = a.trim().parse().ok()?;
    let timing = rest.contains("s/it") || rest.contains("it/s");
    (total == steps && n <= total && timing).then_some(n)
}

/// Some versions crash while closing, after the whole file was written. That still counts.
fn finished(clean: bool, out: &Path, log: &str) -> bool {
    let written = out.metadata().is_ok_and(|f| f.len() > 0);
    written && (clean || log.contains("save result video to"))
}

#[allow(clippy::too_many_arguments)]
pub async fn draw(
    paths: &Paths,
    engine: &Installed,
    m: &Model,
    r: &ImageRequest,
    models_dir: &Path,
    vram_mb: u64,
    only: Option<&Only>,
    cancel: &CancellationToken,
    mut on: impl FnMut(u32, u32),
) -> Result<ImageInfo> {
    let name = format!("{}-{}", now(), r.seed.unwrap_or(0));
    let kind = if r.video {
        MediaKind::Video
    } else {
        MediaKind::Image
    };
    let out = paths
        .images()
        .join(format!("{name}.{}", if r.video { "webm" } else { "png" }));
    let mut cmd = Command::new(&engine.exe);
    cmd.args(args(m, r, models_dir, &out, vram_mb)?);
    if let Some(d) = engine.exe.parent() {
        cmd.current_dir(d);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    proc::prepare(&mut cmd);
    if let Some((var, card)) = only {
        cmd.env(var, card);
    }
    let mut child = cmd
        .spawn()
        .context("The picture engine could not be started. Update the engines in Settings.")?;
    let mut so = child.stdout.take().expect("piped");
    let mut se = child.stderr.take().expect("piped");
    let mut log = String::new();
    let (mut b1, mut b2) = ([0u8; 4096], [0u8; 4096]);
    let (mut open1, mut open2) = (true, true);
    let mut line = String::new();
    on(0, r.steps);
    while open1 || open2 {
        let chunk = tokio::select! {
            _ = cancel.cancelled() => {
                proc::kill_tree(&mut child).await;
                let _ = std::fs::remove_file(&out);
                bail!("stopped");
            }
            n = so.read(&mut b1), if open1 => { let n = n.unwrap_or(0); open1 = n > 0; String::from_utf8_lossy(&b1[..n]).into_owned() }
            n = se.read(&mut b2), if open2 => { let n = n.unwrap_or(0); open2 = n > 0; String::from_utf8_lossy(&b2[..n]).into_owned() }
        };
        for c in chunk.chars() {
            if c == '\r' || c == '\n' {
                if let Some(s) = step_of(&line, r.steps) {
                    on(s, r.steps);
                } else if !line.trim().is_empty() {
                    log.push_str(&line);
                    log.push('\n');
                }
                line.clear();
            } else {
                line.push(c);
            }
        }
        // Progress bars often end without a line break until the next update.
        if let Some(s) = step_of(&line, r.steps) {
            on(s, r.steps);
        }
    }
    let st = tokio::time::timeout(Duration::from_secs(30), child.wait())
        .await
        .context("The picture engine did not close")??;
    if !finished(st.success(), &out, &log) {
        let _ = std::fs::remove_file(&out);
        tracing::error!(
            "image engine ended with {st}: {}",
            crate::tools::shorten(&log, 6000)
        );
        let l = log.to_lowercase();
        if l.contains("unknown argument") {
            bail!(
                "{} needs a newer picture engine. Update the engines in Settings, then try again.",
                m.name
            );
        }
        if l.contains("out of memory")
            || l.contains("outofdevicememory")
            || l.contains("alloc") && l.contains("fail")
        {
            bail!(
                "The graphics card ran out of memory. Try a smaller {0} or a smaller {0} model.",
                kind.word()
            );
        }
        bail!(
            "The {} could not be made. The log in Settings has the details.",
            kind.word()
        );
    }
    let fps = m.image.as_ref().map_or(1, |d| d.fps).max(1);
    let info = ImageInfo {
        kind,
        seconds: r.frames as f32 / fps as f32,
        path: out,
        prompt: r.prompt.clone(),
        negative: r.negative.clone(),
        model: m.name.clone(),
        width: r.width,
        height: r.height,
        steps: r.steps,
        seed: r.seed.unwrap_or(0),
        created: now(),
    };
    std::fs::write(
        paths.images().join(format!("{name}.json")),
        serde_json::to_vec(&info)?,
    )?;
    Ok(info)
}

pub fn list(paths: &Paths) -> Vec<ImageInfo> {
    let Ok(rd) = std::fs::read_dir(paths.images()) else {
        return vec![];
    };
    let mut v: Vec<ImageInfo> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice::<ImageInfo>(&std::fs::read(e.path()).ok()?).ok())
        .filter(|i| i.path.is_file())
        .collect();
    v.sort_by_key(|i| std::cmp::Reverse(i.created));
    v
}

/// Only touches files in the app's own image folder, whatever path it is given.
pub fn own(paths: &Paths, p: &Path) -> Result<std::path::PathBuf> {
    let name = p.file_name().context("not a file")?;
    let f = paths.images().join(name);
    if !f.is_file()
        || !f
            .extension()
            .is_some_and(|x| x == "png" || x == "webm" || x == "wav")
    {
        bail!("This file no longer exists");
    }
    Ok(f)
}

pub fn delete(paths: &Paths, p: &Path) -> Result<()> {
    let f = own(paths, p)?;
    let _ = std::fs::remove_file(f.with_extension("json"));
    std::fs::remove_file(f)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_progress() {
        assert_eq!(
            step_of("  |==================>       | 3/8 - 1.52s/it", 8),
            Some(3)
        );
        assert_eq!(step_of("  |====| 20/20 - 3.10it/s", 20), Some(20));
        assert_eq!(step_of("  |=====>   | 312/1095 - 2.10GB/s", 8), None);
        assert_eq!(step_of("[INFO ] loading 1/8", 8), None);
    }

    #[test]
    fn sizes_are_multiples_of_16() {
        assert_eq!(side(0, 1024, 16), 1024);
        assert_eq!(side(1000, 0, 16), 1008);
        assert_eq!(side(9999, 0, 16), 2048);
        assert_eq!(side(1, 0, 16), 256);
    }

    fn builtin(id: &str) -> Model {
        let c: crate::catalog::Catalog =
            serde_json::from_str(include_str!("../../../catalog/catalog.json")).unwrap();
        c.get(id).unwrap().clone()
    }

    fn line(id: &str, seconds: u32, steps: u32) -> (ImageRequest, Vec<String>) {
        let d = tempfile::tempdir().unwrap();
        let m = builtin(id);
        for f in &m.files {
            let p = f.local(d.path());
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        let r = ImageRequest {
            prompt: "rain on a tin roof".into(),
            video: true,
            seconds,
            steps,
            ..Default::default()
        };
        let r = fill(r, &m).unwrap();
        let a = args(&m, &r, d.path(), Path::new("o.webm"), 16_000).unwrap();
        (
            r,
            a.into_iter()
                .map(|x| x.to_string_lossy().into_owned())
                .collect(),
        )
    }

    #[test]
    fn a_video_with_sound_gets_all_its_parts() {
        let after = |a: &[String], k: &str| {
            a.iter()
                .position(|x| x == k)
                .map(|i| a[i + 1].clone())
                .unwrap_or_default()
        };
        let (r, a) = line("ltx-2.3", 0, 0);
        assert_eq!((r.frames, r.width, r.height), (121, 960, 544));
        assert!(after(&a, "--audio-vae").ends_with("audio_vae.safetensors"));
        assert!(after(&a, "--embeddings-connectors").ends_with("connectors.safetensors"));
        assert!(after(&a, "--llm").contains("gemma"));
        assert_eq!(
            after(&a, "--sigmas").split(',').count() as u32,
            r.steps + 1,
            "one level more than steps"
        );
        // The engine shares such a large model out better than a fixed rule.
        assert!(!a.contains(&"--offload-to-cpu".to_string()));
        assert_eq!(line("ltx-2.3", 2, 0).0.frames, 49);
        assert!(!line("ltx-2.3", 0, 12).1.contains(&"--sigmas".to_string()));
        let (r, a) = line("wan2.2-5b-turbo", 0, 0);
        assert_eq!(r.frames, 73);
        assert!(!a.iter().any(|x| x == "--audio-vae" || x == "--sigmas"));
    }

    #[test]
    fn a_crash_while_closing_keeps_the_video() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("v.webm");
        assert!(!finished(true, &f, ""));
        std::fs::write(&f, "x").unwrap();
        assert!(finished(true, &f, ""));
        assert!(finished(false, &f, "[INFO ] save result video to 'v.webm'"));
        assert!(!finished(false, &f, "out of memory"));
    }
}
