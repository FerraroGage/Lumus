//! Which graphics card runs what, for PCs with more than one.

use crate::engines::Installed;
use crate::hardware::Gpu;
use crate::proc;
use crate::settings::Backend;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// Smaller ones are integrated graphics.
pub const USABLE_MB: u64 = 2048;

/// The variable that hides the other cards from an engine, and the numbers it may see.
pub type Only = (&'static str, String);

/// A card as the engine counts it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    var: &'static str,
    pub number: usize,
    pub name: String,
    pub mb: u64,
}

/// Holds an engine to these cards. The first one is its main card.
pub fn only(cards: &[Card]) -> Option<Only> {
    let numbers: Vec<String> = cards.iter().map(|c| c.number.to_string()).collect();
    Some((cards.first()?.var, numbers.join(",")))
}

/// Puts the card the user chose first. `gpus` is what Windows reports, `cards` what the engine
/// does; the two spell names a little differently and count twins in their own order.
pub fn main_first(cards: &mut [Card], gpus: &[Gpu], main: Option<&str>) {
    let Some(want) = main.and_then(|id| gpus.iter().find(|g| g.id == id)) else {
        return;
    };
    let same = |c: &Card| {
        let (a, b) = (c.name.to_lowercase(), want.name.to_lowercase());
        !b.is_empty() && (a.contains(&b) || b.contains(&a))
    };
    let twin = gpus
        .iter()
        .filter(|g| g.name == want.name)
        .position(|g| g.id == want.id)
        .unwrap_or(0);
    let named: Vec<usize> = (0..cards.len()).filter(|i| same(&cards[*i])).collect();
    let hit = named.get(twin).or(named.first()).copied().or_else(|| {
        // Without a matching name, the amount of memory tells them apart.
        (0..cards.len())
            .filter(|i| cards[*i].mb.abs_diff(want.vram_mb) < 1024)
            .min_by_key(|i| cards[*i].mb.abs_diff(want.vram_mb))
    });
    if let Some(i) = hit {
        cards[..=i].rotate_right(1);
    }
}

fn variable(b: Backend) -> Option<&'static str> {
    match b {
        Backend::Cuda => Some("CUDA_VISIBLE_DEVICES"),
        Backend::Vulkan => Some("GGML_VK_VISIBLE_DEVICES"),
        _ => None,
    }
}

/// Name and memory of the card in a line like `  Vulkan0: NVIDIA GeForce RTX 4090 (24564 MiB, 23000 MiB free)`.
fn describe(list: &str) -> Option<(String, u64)> {
    list.lines().find_map(|l| {
        let (id, rest) = l.trim().split_once(':')?;
        if !(id.starts_with("Vulkan") || id.starts_with("CUDA")) || rest.contains("llvmpipe") {
            return None;
        }
        let (name, m) = rest.rsplit_once('(')?;
        let mb = m.split_once("MiB")?.0.trim().parse().ok()?;
        Some((name.trim().to_string(), mb))
    })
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
        cmd.env(c.var, c.number.to_string()).stdin(Stdio::null());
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

/// The usable cards as the engine counts them, the one with the most memory first.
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
            let (name, mb) = describe(&String::from_utf8_lossy(&all))?;
            Some(Card {
                var,
                number: n,
                name,
                mb,
            })
        });
    }
    let mut found: Vec<Card> = tries.join_all().await.into_iter().flatten().collect();
    found.retain(|c| c.mb >= USABLE_MB);
    found.sort_by_key(|c| (std::cmp::Reverse(c.mb), c.number));
    tracing::info!("graphics cards: {found:?}");
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_models_go_to_the_faster_card_with_room() {
        let card = |n, mb| Card {
            var: "X",
            number: n,
            name: String::new(),
            mb,
        };
        let cards = [card(1, 16304), card(0, 10267)];
        let pick = |s: &[f32], need| roomy(&cards, s, need).map(|c| c.number);
        assert_eq!(pick(&[34.0, 79.0], 8000), Some(0));
        assert_eq!(pick(&[34.0, 79.0], 12000), Some(1));
        assert_eq!(pick(&[34.0, 79.0], 20000), None);
        assert_eq!(pick(&[], 8000), Some(1));
        assert_eq!(speed("noise\n{\"avg_ts\": 31.5}\n"), Some(31.5));
        assert_eq!(speed(""), None);
        // A game was using the second card the first time.
        assert_eq!(better(&[], &[50.0, 17.0]), [50.0, 17.0]);
        assert_eq!(better(&[50.0, 17.0], &[34.0, 79.0]), [50.0, 79.0]);
    }

    #[test]
    fn reads_the_engine_list() {
        let l = "ggml_vulkan: Found 1\nAvailable devices:\n  Vulkan0: NVIDIA GeForce RTX 3090 (Ti) (24576 MiB, 23800 MiB free)\n";
        assert_eq!(
            describe(l),
            Some(("NVIDIA GeForce RTX 3090 (Ti)".into(), 24576))
        );
        assert_eq!(
            describe("  CUDA0: RTX (8188 MiB, 7000 MiB free)"),
            Some(("RTX".into(), 8188))
        );
        assert_eq!(describe("Available devices:\n  (none)\n"), None);
        assert_eq!(
            describe("  Vulkan0: llvmpipe (LLVM 17) (16000 MiB, 16000 MiB free)"),
            None
        );
    }

    #[test]
    fn the_chosen_card_comes_first() {
        let card = |number, name: &str, mb| Card {
            var: "V",
            number,
            name: name.into(),
            mb,
        };
        let gpu = |id: &str, name: &str, vram_mb| Gpu {
            id: id.into(),
            name: name.into(),
            vram_mb,
            ..Default::default()
        };
        let order = |cards: &[Card], gpus: &[Gpu], id| {
            let mut c = cards.to_vec();
            main_first(&mut c, gpus, id);
            only(&c).unwrap().1
        };
        let cards = [
            card(0, "NVIDIA GeForce RTX 4090", 24564),
            card(2, "AMD Radeon RX 6800 (RADV NAVI21)", 16368),
        ];
        let gpus = [
            gpu("a", "NVIDIA GeForce RTX 4090", 24564),
            gpu("b", "AMD Radeon RX 6800", 16300),
        ];
        assert_eq!(order(&cards, &gpus, None), "0,2");
        assert_eq!(order(&cards, &gpus, Some("b")), "2,0");
        assert_eq!(order(&cards, &gpus, Some("sold it")), "0,2");
        // The name says nothing, the memory does.
        let odd = [gpu("a", "One", 24564), gpu("b", "Two", 16300)];
        assert_eq!(order(&cards, &odd, Some("b")), "2,0");
        let twins = [card(0, "RTX 3060", 12288), card(1, "RTX 3060", 12288)];
        let both = [gpu("x", "RTX 3060", 12288), gpu("x#2", "RTX 3060", 12288)];
        assert_eq!(order(&twins, &both, Some("x#2")), "1,0");
        assert!(only(&[]).is_none());
    }
}
