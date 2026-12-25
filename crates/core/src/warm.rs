//! Reads the models that are likely next into spare memory. The system keeps what it
//! has read for as long as nothing else needs the room, and the engines read through
//! the same copy, so switching models does not have to wait for the disk.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Reading again what is still in memory is quick but not free.
const FRESH: Duration = Duration::from_secs(15 * 60);
const CHUNK: usize = 8 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub id: String,
    pub files: Vec<(PathBuf, u64)>,
}

/// Memory that may be filled: what is free now, less room for everything else on the PC.
pub fn budget(total: u64, available: u64) -> u64 {
    available.saturating_sub((total / 5).max(6 << 30))
}

/// The models that fit, most important first. One that is too big does not stop smaller ones.
pub fn plan(wanted: Vec<Wanted>, mut room: u64) -> Vec<Wanted> {
    let mut out: Vec<Wanted> = vec![];
    for w in wanted {
        let size: u64 = w.files.iter().map(|f| f.1).sum();
        if size > 0 && size <= room && !out.iter().any(|o| o.id == w.id) {
            room -= size;
            out.push(w);
        }
    }
    out
}

#[derive(Default)]
pub struct Warm {
    done: parking_lot::Mutex<HashMap<String, Instant>>,
}

impl Warm {
    pub fn is_fresh(&self, id: &str) -> bool {
        self.done
            .lock()
            .get(id)
            .is_some_and(|t| t.elapsed() < FRESH)
    }
    pub fn mark(&self, id: &str) {
        self.done.lock().insert(id.into(), Instant::now());
    }
    /// Forgets everything that is no longer kept.
    pub fn retain(&self, keep: &[Wanted]) {
        self.done
            .lock()
            .retain(|id, _| keep.iter().any(|k| &k.id == id));
    }
    pub fn ids(&self) -> Vec<String> {
        self.done.lock().keys().cloned().collect()
    }
}

/// Reads a file to its end. `wait` says to hold off, such as while the disk is needed for a
/// model somebody is waiting for; `stop` gives up. True when all of it was read.
pub fn read(p: &Path, wait: impl Fn() -> bool, stop: impl Fn() -> bool) -> std::io::Result<bool> {
    let mut f = std::fs::File::open(p)?;
    let mut b = vec![0u8; CHUNK];
    loop {
        while wait() && !stop() {
            std::thread::sleep(Duration::from_millis(200));
        }
        if stop() {
            return Ok(false);
        }
        if f.read(&mut b)? == 0 {
            return Ok(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_fits() {
        let w = |id: &str, size| Wanted {
            id: id.into(),
            files: vec![(id.into(), size)],
        };
        let all = vec![w("a", 5), w("b", 9), w("a", 5), w("c", 4)];
        let ids: Vec<_> = plan(all, 10).into_iter().map(|w| w.id).collect();
        assert_eq!(ids, ["a", "c"]);
    }

    #[test]
    fn leaves_room_for_other_programs() {
        let gb = 1u64 << 30;
        assert_eq!(budget(64 * gb, 50 * gb), 50 * gb - 64 * gb / 5);
        assert_eq!(budget(16 * gb, 10 * gb), 4 * gb);
        assert_eq!(budget(8 * gb, 5 * gb), 0);
    }

    #[test]
    fn reads_to_the_end_or_gives_up() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("m");
        std::fs::write(&p, vec![1; CHUNK + 5]).unwrap();
        assert!(read(&p, || false, || false).unwrap());
        assert!(!read(&p, || true, || true).unwrap());
    }
}
