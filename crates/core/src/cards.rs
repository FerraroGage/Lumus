//! Which graphics card runs what, for PCs with more than one.

use crate::engines::Installed;
use crate::proc;
use crate::settings::Backend;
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

/// Numbers of the usable cards as the engine counts them, the one with the most memory first.
/// Each number is tried on its own, so the answer holds for the way it is used later.
pub async fn find(text: &Installed, upto: usize) -> Vec<Only> {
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
    found.into_iter().map(|c| (var, c.0.to_string())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
