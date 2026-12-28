//! Turns text into spoken audio with sherpa-onnx.

use crate::catalog::Model;
use crate::engines::{library_dirs, Installed};
use crate::paths::Paths;
use crate::proc;
use crate::store::{now, ImageInfo, MediaKind};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

/// Voices 0 to 4 are women, 5 to 9 are men.
pub const VOICES: u32 = 10;
const FEMALE: u32 = 1;
const MALE: u32 = 6;
const MAX_TEXT: usize = 40_000;

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SpeechRequest {
    pub text: String,
    /// A voice number, or "male" or "female".
    pub voice: String,
}

pub fn voice_number(want: &str, usual: u32) -> u32 {
    match want.trim() {
        "female" if usual >= 5 => FEMALE,
        "male" if usual < 5 => MALE,
        w => w.parse().unwrap_or(usual).min(VOICES - 1),
    }
}

/// Markdown signs, links and emoji make no sense out loud, and the engine on Windows
/// only takes plain letters.
pub fn speakable(s: &str) -> String {
    words(s, fold)
}

/// The same for voices that know every language.
pub(crate) fn readable(s: &str) -> String {
    words(s, |c, out| out.push(c))
}

fn words(s: &str, letter: fn(char, &mut String)) -> String {
    let mut out = String::with_capacity(s.len());
    let mut code = false;
    for line in s.lines() {
        let l = line.trim();
        if l.starts_with("```") {
            code = !code;
            continue;
        }
        if code {
            continue;
        }
        let l = l.trim_start_matches(['#', '>', '-', '*', ' ']);
        if l.is_empty() {
            out.push('\n');
            continue;
        }
        let mut it = l.chars().peekable();
        while let Some(c) = it.next() {
            match c {
                '*' | '_' | '`' | '[' => {}
                ']' if it.peek() == Some(&'(') => while it.next().is_some_and(|c| c != ')') {},
                ']' => {}
                _ => letter(c, &mut out),
            }
        }
        if !out.ends_with(['.', '!', '?', ':', ';', ',', '\n']) {
            out.push('.');
        }
        out.push('\n');
    }
    out.trim().to_string()
}

fn fold(c: char, out: &mut String) {
    let s = match c {
        '\u{2018}' | '\u{2019}' => "'",
        '\u{201c}' | '\u{201d}' => "\"",
        '\u{2013}' | '\u{2014}' => ", ",
        '\u{2026}' => "...",
        '\u{a0}' | '\t' => " ",
        '°' => " degrees ",
        '€' => " euros ",
        '£' => " pounds ",
        '×' => " times ",
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => "a",
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => "A",
        'æ' => "ae",
        'ç' => "c",
        'Ç' => "C",
        'è' | 'é' | 'ê' | 'ë' => "e",
        'È' | 'É' | 'Ê' | 'Ë' => "E",
        'ì' | 'í' | 'î' | 'ï' => "i",
        'ñ' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => "o",
        'Ö' | 'Ø' | 'Ó' => "O",
        'œ' => "oe",
        'ß' => "ss",
        'ù' | 'ú' | 'û' | 'ü' => "u",
        'Ü' | 'Ú' => "U",
        c if c.is_ascii() && !c.is_ascii_control() => return out.push(c),
        _ => "",
    };
    out.push_str(s);
}

/// Pieces of whole sentences, short enough that each is ready quickly and Stop works.
fn pieces(s: &str) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    let mut cur = String::new();
    for w in s.split_whitespace() {
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(w);
        let end = w.ends_with(['.', '!', '?', ':']);
        if (end && cur.len() > 400) || cur.len() > 1200 {
            v.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        v.push(cur);
    }
    v
}

fn flag(name: &str, p: &Path) -> std::ffi::OsString {
    let mut o = std::ffi::OsString::from(format!("--supertonic-{name}="));
    o.push(p);
    o
}

/// The files of a voice, in the order the engine lists them.
const PARTS: [(&str, &str); 7] = [
    ("duration-predictor", "duration_predictor"),
    ("text-encoder", "text_encoder"),
    ("vector-estimator", "vector_estimator"),
    ("vocoder", "vocoder"),
    ("tts-json", "tts.json"),
    ("unicode-indexer", "unicode_indexer"),
    ("voice-style", "voice.bin"),
];

fn model_args(m: &Model, models_dir: &Path) -> Result<Vec<std::ffi::OsString>> {
    let files = voice_files(m, models_dir)?;
    Ok(PARTS.iter().zip(&files).map(|((name, _), f)| flag(name, f)).collect())
}

pub(crate) fn voice_files(m: &Model, models_dir: &Path) -> Result<Vec<PathBuf>> {
    PARTS.iter().map(|(_, file)| part_file(m, file, models_dir)).collect()
}

pub(crate) fn dictation_files(m: &Model, models_dir: &Path) -> Result<Vec<PathBuf>> {
    ["encoder", "decoder", "joiner", "tokens"].iter().map(|file| part_file(m, file, models_dir)).collect()
}

fn part_file(m: &Model, start: &str, models_dir: &Path) -> Result<PathBuf> {
    let hit = m.files.iter().find(|f| f.path.rsplit('/').next().is_some_and(|p| p.starts_with(start)));
    let f = hit.with_context(|| format!("{} is missing a file. Remove it and download it again.", m.name))?;
    Ok(f.local(models_dir))
}

#[allow(clippy::too_many_arguments)]
pub async fn speak(
    paths: &Paths,
    engine: &Installed,
    m: &Model,
    text: &str,
    voice: u32,
    models_dir: &Path,
    cancel: &CancellationToken,
    on: impl FnMut(u32, u32),
) -> Result<ImageInfo> {
    let (text, sound) = record(paths, engine, m, text, voice, models_dir, cancel, on).await?;
    put_down(paths, &sound, &text, &m.name, voice)
}

/// A recording that a service made, given as a WAV file.
pub(crate) fn keep(paths: &Paths, wav: &[u8], text: &str, by: &str) -> Result<ImageInfo> {
    let mut sound = Wav::default();
    sound.add(wav)?;
    put_down(paths, &sound, text, by, 0)
}

fn put_down(paths: &Paths, sound: &Wav, text: &str, by: &str, voice: u32) -> Result<ImageInfo> {
    let path = paths.images().join(format!("{}-voice{voice}.wav", now()));
    std::fs::write(&path, sound.bytes())?;
    let info = ImageInfo {
        kind: MediaKind::Audio,
        path: path.clone(),
        prompt: crate::tools::shorten(text, 2000),
        model: by.into(),
        seed: voice as i64,
        created: now(),
        seconds: sound.seconds(),
        ..Default::default()
    };
    std::fs::write(path.with_extension("json"), serde_json::to_vec(&info)?)?;
    Ok(info)
}

/// Reads a text out, without keeping the recording. Also gives back the words that were read.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn record(
    paths: &Paths,
    engine: &Installed,
    m: &Model,
    text: &str,
    voice: u32,
    models_dir: &Path,
    cancel: &CancellationToken,
    mut on: impl FnMut(u32, u32),
) -> Result<(String, Wav)> {
    let text = speakable(text);
    if !text.chars().any(|c| c.is_ascii_alphanumeric()) {
        bail!("There are no words to read out. For now the voice speaks English only.");
    }
    if text.len() > MAX_TEXT {
        bail!("That is too long for one recording. Send up to about 6,000 words at a time.");
    }
    let base = model_args(m, models_dir)?;
    let work = tempfile_dir(paths)?;
    let _clean = Remove(work.clone());
    let list = pieces(&text);
    let mut sound = Wav::default();
    for (n, p) in list.iter().enumerate() {
        on(n as u32 + 1, list.len() as u32);
        let part = work.join(format!("{n}.wav"));
        let mut out = std::ffi::OsString::from("--output-filename=");
        out.push(&part);
        let mut cmd = Command::new(&engine.exe);
        cmd.args(&base)
            .arg("--lang=en")
            .arg("--num-steps=8")
            .arg(format!("--sid={voice}"))
            .arg(format!("--num-threads={}", threads()))
            .arg(out)
            .arg(p.trim_start_matches('-'));
        add_libraries(&mut cmd, engine);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        proc::prepare(&mut cmd);
        let child = cmd
            .spawn()
            .context("The voice engine could not be started. Update the engines in Settings.")?;
        let o = tokio::select! {
            // Dropping the child stops it.
            _ = cancel.cancelled() => bail!("stopped"),
            o = child.wait_with_output() => o?,
        };
        if !o.status.success() || !part.is_file() {
            tracing::error!(
                "voice engine ended with {}: {}",
                o.status,
                crate::tools::shorten(&String::from_utf8_lossy(&o.stderr), 4000)
            );
            bail!("The voice engine could not read this out. The log in Settings has the details.");
        }
        sound.add(&std::fs::read(&part)?)?;
    }
    Ok((text, sound))
}

pub(crate) fn threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get() / 2)
        .unwrap_or(2)
        .clamp(1, 6)
}

fn tempfile_dir(paths: &Paths) -> Result<PathBuf> {
    let d = paths
        .images()
        .join(format!(".part-{}", crate::settings::new_id()));
    std::fs::create_dir_all(&d)?;
    Ok(d)
}

struct Remove(PathBuf);
impl Drop for Remove {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn add_libraries(cmd: &mut Command, engine: &Installed) {
    let dirs = library_dirs(engine);
    let key = if cfg!(windows) {
        "PATH"
    } else {
        "LD_LIBRARY_PATH"
    };
    let old = std::env::var_os(key).unwrap_or_default();
    if let Ok(p) = std::env::join_paths(
        dirs.into_iter()
            .chain(std::env::split_paths(&old).filter(|p| !p.as_os_str().is_empty())),
    ) {
        cmd.env(key, p);
    }
}

/// Longer recordings go in parts, or the engine would need several gigabytes of memory.
const PART: usize = 45;

/// Writes down what is said in a recording.
pub async fn hear(
    paths: &Paths,
    engine: &Installed,
    m: &Model,
    wav: &[u8],
    models_dir: &Path,
    cancel: &CancellationToken,
) -> Result<String> {
    let (rate, sound) = Wav::read_mono(wav)?;
    if sound.len() < rate as usize / 5 {
        bail!("The recording is empty.");
    }
    let exe = crate::engines::sibling(engine, "sherpa-onnx-offline")?;
    let work = tempfile_dir(paths)?;
    let _clean = Remove(work.clone());
    let mut said: Vec<String> = vec![];
    for (n, part) in quiet_parts(&sound, rate as usize).into_iter().enumerate() {
        let file = work.join(format!("{n}.wav"));
        std::fs::write(&file, Wav::mono(rate, part).bytes())?;
        let mut cmd = Command::new(&exe);
        for (name, start) in [
            ("encoder", "encoder"),
            ("decoder", "decoder"),
            ("joiner", "joiner"),
            ("tokens", "tokens"),
        ] {
            let f = m
                .files
                .iter()
                .find(|f| f.path.starts_with(start))
                .context("This dictation model is missing a file.")?;
            let mut o = std::ffi::OsString::from(format!("--{name}="));
            o.push(f.local(models_dir));
            cmd.arg(o);
        }
        cmd.arg("--model-type=nemo_transducer")
            .arg(format!("--num-threads={}", threads()))
            .arg(&file);
        add_libraries(&mut cmd, engine);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        proc::prepare(&mut cmd);
        let child = cmd
            .spawn()
            .context("The voice engine could not be started. Update the engines in Settings.")?;
        let o = tokio::select! {
            _ = cancel.cancelled() => bail!("stopped"),
            o = child.wait_with_output() => o?,
        };
        let out = String::from_utf8_lossy(&o.stdout);
        let text = out
            .lines()
            .filter(|l| l.starts_with('{'))
            .find_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .and_then(|v| Some(v["text"].as_str()?.trim().to_string()));
        let Some(text) = text else {
            tracing::error!(
                "dictation ended with {}: {}",
                o.status,
                crate::tools::shorten(&String::from_utf8_lossy(&o.stderr), 4000)
            );
            bail!("The recording could not be written down. The log in Settings has the details.");
        };
        if !text.is_empty() {
            said.push(text);
        }
    }
    Ok(said.join(" "))
}

/// Cuts at the quietest moment of the last ten seconds of each part, which is seldom in a word.
fn quiet_parts(all: &[i16], rate: usize) -> Vec<&[i16]> {
    let mut out = vec![];
    let mut rest = all;
    while rest.len() > PART * rate {
        let step = (rate / 5).max(1);
        let at = ((PART - 10) * rate..PART * rate - step)
            .step_by(step)
            .min_by_key(|i| {
                rest[*i..i + step]
                    .iter()
                    .map(|s| s.unsigned_abs() as u64)
                    .sum::<u64>()
            })
            .unwrap_or(PART * rate);
        let (a, b) = rest.split_at(at + step / 2);
        out.push(a);
        rest = b;
    }
    out.push(rest);
    out
}

/// How long a recording is.
pub fn seconds(wav: &[u8]) -> Result<f32> {
    let (rate, v) = Wav::read_mono(wav)?;
    Ok(v.len() as f32 / rate as f32)
}

/// The same recording with silence before and after it.
pub fn with_silence(wav: &[u8], ms: u32) -> Result<Vec<u8>> {
    let (rate, v) = Wav::read_mono(wav)?;
    let quiet = vec![0; (rate * ms / 1000) as usize];
    Ok(Wav::mono(rate, &[&quiet[..], &v, &quiet].concat()).bytes())
}

/// Joins recordings of the same format, with a short pause between them.
#[derive(Default)]
pub(crate) struct Wav {
    format: Vec<u8>,
    data: Vec<u8>,
}

impl Wav {
    pub(crate) fn mono(rate: u32, samples: &[i16]) -> Self {
        let mut format = vec![1, 0, 1, 0];
        format.extend(rate.to_le_bytes());
        format.extend((rate * 2).to_le_bytes());
        format.extend([2, 0, 16, 0]);
        Self {
            format,
            data: samples.iter().flat_map(|s| s.to_le_bytes()).collect(),
        }
    }

    /// The samples of any plain WAV file, with its channels mixed into one.
    pub(crate) fn read_mono(b: &[u8]) -> Result<(u32, Vec<i16>)> {
        const BAD: &str = "Only WAV recordings with 16 bits can be written down.";
        let mut w = Self::default();
        w.add(b).context(BAD)?;
        let f = |a: usize| u16::from_le_bytes([w.format[a], w.format[a + 1]]);
        let (rate, _) = w.rate();
        let ways = f(2) as usize;
        if !matches!(f(0), 1 | 0xfffe) || f(14) != 16 || ways == 0 || rate < 4000 {
            bail!(BAD);
        }
        let all: Vec<i16> = w
            .data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c))
            .collect();
        let mixed = all
            .chunks_exact(ways)
            .map(|c| (c.iter().map(|s| *s as i32).sum::<i32>() / ways as i32) as i16)
            .collect();
        Ok((rate, mixed))
    }

    fn rate(&self) -> (u32, u16) {
        let g = |a: usize| u16::from_le_bytes([self.format[a], self.format[a + 1]]);
        (
            u32::from_le_bytes([
                self.format[4],
                self.format[5],
                self.format[6],
                self.format[7],
            ]),
            g(12),
        )
    }

    fn add(&mut self, b: &[u8]) -> Result<()> {
        anyhow::ensure!(
            b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WAVE",
            "The voice engine wrote an unreadable file"
        );
        let mut at = 12;
        while at + 8 <= b.len() {
            let n = u32::from_le_bytes([b[at + 4], b[at + 5], b[at + 6], b[at + 7]]) as usize;
            let body = &b[at + 8..(at + 8).saturating_add(n).min(b.len())];
            match &b[at..at + 4] {
                b"fmt " if body.len() >= 16 => {
                    if self.format.is_empty() {
                        self.format = body.to_vec();
                    }
                    anyhow::ensure!(
                        self.format == body,
                        "The voice engine changed its format halfway"
                    );
                }
                b"data" => {
                    anyhow::ensure!(
                        !self.format.is_empty(),
                        "The voice engine wrote an unreadable file"
                    );
                    if !self.data.is_empty() {
                        let (rate, block) = self.rate();
                        self.data
                            .resize(self.data.len() + (rate / 4) as usize * block as usize, 0);
                    }
                    self.data.extend_from_slice(body);
                }
                _ => {}
            }
            at += 8 + n + n % 2;
        }
        anyhow::ensure!(
            !self.data.is_empty(),
            "The voice engine wrote an empty file"
        );
        Ok(())
    }

    pub(crate) fn seconds(&self) -> f32 {
        let (rate, block) = self.rate();
        self.data.len() as f32 / (rate.max(1) as f32 * block.max(1) as f32)
    }

    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(self.data.len() + 64);
        o.extend(b"RIFF");
        o.extend(((20 + self.format.len() + self.data.len()) as u32).to_le_bytes());
        o.extend(b"WAVEfmt ");
        o.extend((self.format.len() as u32).to_le_bytes());
        o.extend(&self.format);
        o.extend(b"data");
        o.extend((self.data.len() as u32).to_le_bytes());
        o.extend(&self.data);
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_like_a_person_would() {
        assert_eq!(speakable("# Title\n\nSome **bold** text, see [the page](https://x.y/z)\n```\ncode()\n```\n- It\u{2019}s caf\u{e9} time \u{1f600}"), "Title.\n\nSome bold text, see the page.\nIt's cafe time .");
        assert_eq!(speakable("日本語"), ".");
    }

    #[test]
    fn long_text_splits_between_sentences() {
        let t = "This is one sentence of the story. ".repeat(60);
        let p = pieces(&t);
        assert!(p.len() > 3 && p.iter().all(|p| p.ends_with('.') && p.len() < 500));
        assert_eq!(p.join(" "), t.trim());
    }

    #[test]
    fn joins_recordings() {
        let one = Wav {
            format: vec![1, 0, 1, 0, 0x10, 0x27, 0, 0, 0x20, 0x4e, 0, 0, 2, 0, 16, 0],
            data: vec![1; 20_000],
        };
        let mut w = Wav::default();
        w.add(&one.bytes()).unwrap();
        w.add(&one.bytes()).unwrap();
        assert_eq!(w.seconds(), 2.25);
        assert!(w.add(b"nonsense").is_err());
    }

    #[test]
    fn reads_recordings_and_cuts_them_where_it_is_quiet() {
        let mut w = Wav::mono(8000, &[100, 300, -100, -300]);
        w.format[2] = 2;
        assert_eq!(Wav::read_mono(&w.bytes()).unwrap(), (8000, vec![200, -200]));
        w.format[14] = 8;
        assert!(Wav::read_mono(&w.bytes()).is_err());
        assert!(Wav::read_mono(b"ID3 not a recording").is_err());

        let mut long = vec![1000i16; 8000 * 100];
        long[8000 * 40..8000 * 41].fill(0);
        let p = quiet_parts(&long, 8000);
        assert_eq!(p.iter().map(|p| p.len()).sum::<usize>(), long.len());
        assert!((8000 * 40..8000 * 41).contains(&p[0].len()));
        assert!(p.iter().all(|p| p.len() <= 8000 * PART));
    }

    #[test]
    fn picks_voices() {
        assert_eq!(voice_number("male", 1), MALE);
        assert_eq!(voice_number("male", 8), 8);
        assert_eq!(voice_number("", 3), 3);
        assert_eq!(voice_number("99", 3), 9);
    }
}
