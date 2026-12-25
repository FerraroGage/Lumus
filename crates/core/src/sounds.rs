//! Short game sounds, worked out from a few numbers instead of a model, so they are instant.

use crate::paths::Paths;
use crate::speech::Wav;
use crate::store::{now, ImageInfo, MediaKind};
use anyhow::{Context, Result};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::f32::consts::TAU;

const RATE: u32 = 44_100;

pub const KINDS: [&str; 12] = [
    "coin",
    "jump",
    "laser",
    "explosion",
    "hit",
    "powerup",
    "click",
    "step",
    "splash",
    "alarm",
    "win",
    "lose",
];

#[derive(Clone, Copy)]
enum Wave {
    Square,
    Triangle,
    Saw,
    Noise,
}

/// One tone that slides from one pitch to another while it fades.
struct Tone {
    wave: Wave,
    from: f32,
    to: f32,
    at: f32,
    long: f32,
    loud: f32,
    /// Higher fades sooner.
    fade: i32,
}

fn tones(kind: &str, r: &mut StdRng) -> Option<Vec<Tone>> {
    use Wave::*;
    // Every seed is a little higher or lower and longer or shorter than the next.
    let p = r.random_range(0.82..1.2f32);
    let l = r.random_range(0.85..1.2f32);
    let t = |wave, from: f32, to: f32, at: f32, long: f32, loud, fade| Tone {
        wave,
        from: from * p,
        to: to * p,
        at: at * l,
        long: long * l,
        loud,
        fade,
    };
    let tune = |notes: &[f32], gap: f32, last: f32| {
        let end = notes.len() - 1;
        notes
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let long = if i == end { last } else { gap * 1.3 };
                t(Square, *f, *f, i as f32 * gap, long, 0.6, 2)
            })
            .collect()
    };
    Some(match kind {
        "coin" => vec![
            t(Square, 988., 988., 0., 0.07, 0.6, 1),
            t(Square, 1319., 1319., 0.07, 0.32, 0.6, 2),
        ],
        "jump" => vec![t(Square, 240., 680., 0., 0.22, 0.7, 1)],
        "laser" => vec![
            t(Saw, 1500., 170., 0., 0.2, 0.7, 2),
            t(Noise, 6000., 1500., 0., 0.05, 0.3, 2),
        ],
        "explosion" => vec![
            t(Noise, 5000., 180., 0., 0.95, 1.0, 3),
            t(Triangle, 130., 32., 0., 0.6, 0.9, 2),
        ],
        "hit" => vec![
            t(Noise, 4200., 500., 0., 0.12, 0.8, 2),
            t(Square, 260., 70., 0., 0.14, 0.6, 2),
        ],
        "powerup" => tune(&[392., 523., 659., 784., 1047.], 0.065, 0.3),
        "click" => vec![t(Triangle, 1900., 900., 0., 0.035, 0.8, 2)],
        "step" => vec![
            t(Noise, 1100., 300., 0., 0.07, 0.8, 3),
            t(Triangle, 110., 60., 0., 0.06, 0.6, 2),
        ],
        "splash" => vec![
            t(Noise, 7500., 1100., 0., 0.5, 0.9, 2),
            t(Triangle, 320., 720., 0.04, 0.12, 0.35, 2),
        ],
        "alarm" => (0..4)
            .map(|i| {
                let f = if i % 2 == 0 { 880. } else { 622. };
                t(Square, f, f, i as f32 * 0.17, 0.16, 0.6, 0)
            })
            .collect(),
        "win" => tune(&[523., 659., 784., 659., 1047.], 0.12, 0.6),
        "lose" => tune(&[392., 370., 349., 294.], 0.17, 0.6),
        _ => return None,
    })
}

fn samples(kind: &str, seed: u64) -> Option<Vec<i16>> {
    let mut r = StdRng::seed_from_u64(seed);
    let list = tones(kind, &mut r)?;
    let rate = RATE as f32;
    let len = list.iter().map(|t| t.at + t.long).fold(0., f32::max);
    let mut mix = vec![0f32; (len * rate) as usize + 1];
    for t in &list {
        let (start, n) = ((t.at * rate) as usize, (t.long * rate) as usize);
        let (mut phase, mut held) = (0f32, 0f32);
        for i in 0..n {
            let x = i as f32 / n as f32;
            phase += t.from * (t.to / t.from).powf(x) / rate;
            if phase >= 1. {
                phase -= 1.;
                held = r.random_range(-1.0..1.0);
            }
            let v = match t.wave {
                Wave::Square => {
                    if phase < 0.5 {
                        0.7
                    } else {
                        -0.7
                    }
                }
                Wave::Triangle => (phase * TAU).sin(),
                Wave::Saw => 1. - 2. * phase,
                Wave::Noise => held,
            };
            // Short ramps at both ends, or the speaker clicks.
            let edge = (i as f32 / (0.002 * rate)).min((n - i) as f32 / (0.008 * rate));
            if let Some(m) = mix.get_mut(start + i) {
                *m += v * t.loud * (1. - x).powi(t.fade) * edge.min(1.);
            }
        }
    }
    let peak = mix.iter().fold(0.01f32, |a, v| a.max(v.abs()));
    let scale = 0.8 * i16::MAX as f32 / peak;
    Some(mix.iter().map(|v| (v * scale) as i16).collect())
}

pub fn make(paths: &Paths, kind: &str, seed: Option<i64>) -> Result<ImageInfo> {
    let kind = kind.trim().to_lowercase();
    let seed = seed
        .filter(|s| *s >= 0)
        .unwrap_or_else(|| rand::random_range(0..i32::MAX as i64));
    let s = samples(&kind, seed as u64).with_context(|| {
        format!(
            "There is no sound called {kind:?}. Choose one of: {}.",
            KINDS.join(", ")
        )
    })?;
    let wav = Wav::mono(RATE, &s);
    let path = paths.images().join(format!("{}-{kind}{seed}.wav", now()));
    std::fs::write(&path, wav.bytes())?;
    let info = ImageInfo {
        kind: MediaKind::Audio,
        path: path.clone(),
        prompt: format!("{}{} sound", kind[..1].to_uppercase(), &kind[1..]),
        model: "Lumus game sounds".into(),
        seed,
        created: now(),
        seconds: wav.seconds(),
        ..Default::default()
    };
    std::fs::write(path.with_extension("json"), serde_json::to_vec(&info)?)?;
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_is_short_and_audible() {
        for k in KINDS {
            let a = samples(k, 7).unwrap();
            let secs = a.len() as f32 / RATE as f32;
            assert!((0.02..2.0).contains(&secs), "{k} lasts {secs}");
            let peak = a.iter().map(|v| v.unsigned_abs()).max().unwrap();
            assert!((20_000..30_000).contains(&peak), "{k} peaks at {peak}");
            assert!(
                a[0].abs() < 3000 && a[a.len() - 1].abs() < 3000,
                "{k} clicks"
            );
            assert_eq!(a, samples(k, 7).unwrap());
            assert_ne!(a, samples(k, 8).unwrap());
        }
        assert!(samples("banjo", 1).is_none());
    }

    #[test]
    fn saves_a_readable_file() {
        let t = tempfile::tempdir().unwrap();
        let p = Paths::new(t.path().into()).unwrap();
        let i = make(&p, " Coin ", Some(3)).unwrap();
        let b = std::fs::read(&i.path).unwrap();
        assert_eq!(&b[..4], b"RIFF");
        assert_eq!(b.len(), 44 + (i.seconds * RATE as f32).round() as usize * 2);
        assert_eq!(i.prompt, "Coin sound");
        assert!(make(&p, "", None).is_err());
    }
}
