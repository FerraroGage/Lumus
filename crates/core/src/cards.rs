//! Which graphics card runs what, for PCs with more than one.

use crate::engines::Installed;
use crate::proc;
use crate::settings::Backend;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// Smaller ones are integrated graphics.
pub const USABLE_MB: u64 = 2048;

/// The variable that hides all cards but one from an engine, and the value for this card.
pub type Only = (&'static str, String);

fn variable(b: Backend) -> Option<&'static str> {
    match b {
        Backend::Cuda => Some("CUDA_VISIBLE_DEVICES"),
        Backend::Vulkan => Some("GGML_VK_VISIBLE_DEVICES"),
        _ => None,
    }
}

/// Memory of the card in a line like `  Vulkan0: NVIDIA GeForce RTX 4090 (24564 MiB, 23000 MiB free)`.
fn memory(list: &str) -> Option<u64> {
    list.lines().find_map(|l| {
        let (id, rest) = l.trim().split_once(':')?;
        if !(id.starts_with("Vulkan") || id.starts_with("CUDA")) || rest.contains("llvmpipe") {
            return None;
        }
        let (_, m) = rest.rsplit_once('(')?;
        m.split_once("MiB")?.0.trim().parse().ok()
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub only: Only,
    pub mb: u64,
}

/// Kept free for the screen and other programs.
const SPARE_MB: u64 = 1000;

/// The card to run a model on when it does not need several: the fastest that has room.
/// Without speeds, the one with the most memory.
pub fn roomy<'a>(cards: &'a [Card], speeds: &[f32], need_mb: u64) -> Option<&'a Card> {
    let speed = |i: usize| speeds.get(i).copied().unwrap_or(0.0);
    (0..cards.len())
        .filter(|i| need_mb + SPARE_MB <= cards[*i].mb)
        .max_by(|a, b| speed(*a).total_cmp(&speed(*b)).then(b.cmp(a)))
        .map(|i| &cards[i])
}

/// Words per second on each card, measured with a real model. Takes some seconds.
pub async fn speeds(text: &Installed, cards: &[Card], model: &Path) -> Option<Vec<f32>> {
    let exe = text
        .exe
        .with_file_name(format!("llama-bench{}", std::env::consts::EXE_SUFFIX));
    if !exe.is_file() {
        return None;
    }
    let mut all = vec![];
    for c in cards {
        let mut cmd = Command::new(&exe);
        cmd.arg("-m").arg(model).args([
            "-ngl", "99", "-p", "0", "-n", "32", "-r", "2", "-o", "jsonl",
        ]);
        cmd.env(c.only.0, &c.only.1).stdin(Stdio::null());
        if let Some(d) = exe.parent() {
            cmd.current_dir(d);
        }
        proc::prepare(&mut cmd);
        let o = tokio::time::timeout(Duration::from_secs(120), cmd.output()).await;
        all.push(speed(&String::from_utf8_lossy(&o.ok()?.ok()?.stdout))?);
    }
    tracing::info!("words per second on each card: {all:?}");
    Some(all)
}

pub fn better(old: &[f32], new: &[f32]) -> Vec<f32> {
    let was = |i: usize| old.get(i).copied().unwrap_or(0.0);
    new.iter().enumerate().map(|(i, s)| s.max(was(i))).collect()
}

fn speed(out: &str) -> Option<f32> {
    out.lines().find_map(|l| {
        let v: serde_json::Value = serde_json::from_str(l).ok()?;
        v["avg_ts"].as_f64().map(|s| s as f32).filter(|s| *s > 0.0)
    })
}

/// Numbers of the usable cards as the engine counts them, the one with the most memory first.
/// Each number is tried on its own, so the answer holds for the way it is used later.
pub async fn find(text: &Installed, upto: usize) -> Vec<Card> {
    let Some(var) = variable(text.backend) else {
        return vec![];
    };
    let mut tries = tokio::task::JoinSet::new();
    for n in 0..upto {
        let mut cmd = Command::new(&text.exe);
        cmd.arg("--list-devices").env(var, n.to_string());
        if let Some(d) = text.exe.parent() {
            cmd.current_dir(d);
        }
        cmd.stdin(Stdio::null());
        proc::prepare(&mut cmd);
        tries.spawn(async move {
            let o = tokio::time::timeout(Duration::from_secs(20), cmd.output()).await;
            let o = o.ok()?.ok()?;
            let all = [o.stdout, o.stderr].concat();
            Some((n, memory(&String::from_utf8_lossy(&all))?))
        });
    }
    let mut found: Vec<(usize, u64)> = tries.join_all().await.into_iter().flatten().collect();
    found.retain(|c| c.1 >= USABLE_MB);
    found.sort_by_key(|c| (std::cmp::Reverse(c.1), c.0));
    tracing::info!("graphics cards by number and memory: {found:?}");
    let card = |(n, mb): (usize, u64)| Card {
        only: (var, n.to_string()),
        mb,
    };
    found.into_iter().map(card).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_models_go_to_the_faster_card_with_room() {
        let card = |n: &str, mb| Card {
            only: ("X", n.into()),
            mb,
        };
        let cards = [card("1", 16304), card("0", 10267)];
        let pick = |s: &[f32], need| roomy(&cards, s, need).map(|c| c.only.1.as_str());
        assert_eq!(pick(&[34.0, 79.0], 8000), Some("0"));
        assert_eq!(pick(&[34.0, 79.0], 12000), Some("1"));
        assert_eq!(pick(&[34.0, 79.0], 20000), None);
        assert_eq!(pick(&[], 8000), Some("1"));
        assert_eq!(speed("noise\n{\"avg_ts\": 31.5}\n"), Some(31.5));
        assert_eq!(speed(""), None);
        // A game was using the second card the first time.
        assert_eq!(better(&[], &[50.0, 17.0]), [50.0, 17.0]);
        assert_eq!(better(&[50.0, 17.0], &[34.0, 79.0]), [50.0, 79.0]);
    }

    #[test]
    fn reads_the_engine_list() {
        let l = "ggml_vulkan: Found 1\nAvailable devices:\n  Vulkan0: NVIDIA GeForce RTX 3090 (Ti) (24576 MiB, 23800 MiB free)\n";
        assert_eq!(memory(l), Some(24576));
        assert_eq!(memory("  CUDA0: RTX (8188 MiB, 7000 MiB free)"), Some(8188));
        assert_eq!(memory("Available devices:\n  (none)\n"), None);
        assert_eq!(
            memory("  Vulkan0: llvmpipe (LLVM 17) (16000 MiB, 16000 MiB free)"),
            None
        );
    }
}
