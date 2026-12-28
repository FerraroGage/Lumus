//! Reads the first pages of a model file: what kind of model it is and whether it brings the
//! small extra head that some engines use to write several words at once.

use anyhow::{bail, Result};
use std::collections::HashMap;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Facts {
    /// The family, such as "qwen35".
    pub arch: String,
    pub layers: u32,
    /// Extra layers at the end that guess the next words.
    pub ahead: bool,
    /// Experts per layer. Zero for a model without any.
    pub experts: u32,
}

struct Pages<R> {
    from: R,
    left: u64,
}

impl<R: Read> Pages<R> {
    fn take(&mut self, n: u64) -> Result<Vec<u8>> {
        if n > self.left {
            bail!("the start of this file is unusually long");
        }
        self.left -= n;
        let mut b = vec![0; n as usize];
        self.from.read_exact(&mut b)?;
        Ok(b)
    }
    fn skip(&mut self, n: u64) -> Result<()> {
        if n > self.left {
            bail!("the start of this file is unusually long");
        }
        self.left -= n;
        let got = std::io::copy(&mut (&mut self.from).take(n), &mut std::io::sink())?;
        anyhow::ensure!(got == n, "the file ends early");
        Ok(())
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("four bytes")))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("eight bytes")))
    }
    fn text(&mut self) -> Result<String> {
        let n = self.u64()?;
        Ok(String::from_utf8_lossy(&self.take(n)?).into_owned())
    }
    /// A value of this type as a number, if it is a whole one.
    fn value(&mut self, kind: u32) -> Result<Option<Value>> {
        let whole = |b: Vec<u8>| {
            let mut all = [0; 8];
            all[..b.len()].copy_from_slice(&b);
            Some(Value::Number(u64::from_le_bytes(all)))
        };
        Ok(match kind {
            0 | 1 | 7 => whole(self.take(1)?),
            2 | 3 => whole(self.take(2)?),
            4 | 5 => whole(self.take(4)?),
            10 | 11 => whole(self.take(8)?),
            6 => {
                self.skip(4)?;
                None
            }
            12 => {
                self.skip(8)?;
                None
            }
            8 => Some(Value::Text(self.text()?)),
            9 => {
                let (of, n) = (self.u32()?, self.u64()?);
                match of {
                    0 | 1 | 7 => self.skip(n)?,
                    2 | 3 => self.skip(n.saturating_mul(2))?,
                    4..=6 => self.skip(n.saturating_mul(4))?,
                    10..=12 => self.skip(n.saturating_mul(8))?,
                    8 => {
                        for _ in 0..n {
                            let long = self.u64()?;
                            self.skip(long)?;
                        }
                    }
                    _ => bail!("an unknown kind of list"),
                }
                None
            }
            _ => bail!("an unknown kind of value"),
        })
    }
}

enum Value {
    Number(u64),
    Text(String),
}

pub fn parse(from: impl Read) -> Result<Facts> {
    // The longest word lists take some tens of megabytes.
    let mut p = Pages {
        from,
        left: 512 << 20,
    };
    if p.take(4)? != b"GGUF" {
        bail!("not a GGUF file");
    }
    if p.u32()? < 2 {
        bail!("a very old GGUF file");
    }
    let (tensors, keys) = (p.u64()?, p.u64()?);
    let mut f = Facts::default();
    let (mut parts, mut extra) = (1, 0);
    for _ in 0..keys {
        let key = p.text()?;
        let kind = p.u32()?;
        match p.value(kind)? {
            Some(Value::Text(t)) if key == "general.architecture" => f.arch = t,
            Some(Value::Number(n)) => {
                if key.ends_with(".block_count") {
                    f.layers = n as u32;
                } else if key.ends_with(".expert_count") {
                    f.experts = n as u32;
                } else if key.ends_with(".nextn_predict_layers") {
                    extra = n;
                } else if key == "split.count" {
                    parts = n.max(1);
                }
            }
            _ => {}
        }
    }
    if extra > 0 {
        // Some makers leave the extra layers out and forget to say so.
        f.ahead = parts > 1;
        for _ in 0..tensors {
            if f.ahead {
                break;
            }
            let name = p.text()?;
            let dims = p.u32()?;
            p.skip(dims as u64 * 8 + 4 + 8)?;
            f.ahead = name.contains(".nextn.");
        }
    }
    Ok(f)
}

type Seen = HashMap<PathBuf, (u64, Facts)>;
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Where the facts are written down, so the next start does not open every model again.
pub fn keep_in(file: PathBuf) {
    let old: Seen = std::fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    SEEN.lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .extend(old);
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
}

/// Remembered for as long as the file stays the same.
pub fn facts(p: &Path) -> Facts {
    let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let hit = |s: &Option<Seen>| {
        s.as_ref()
            .and_then(|s| s.get(p))
            .filter(|s| s.0 == size)
            .map(|s| s.1.clone())
    };
    if let Some(f) = hit(&SEEN.lock().unwrap_or_else(|e| e.into_inner())) {
        return f;
    }
    let f = std::fs::File::open(p)
        .map_err(anyhow::Error::from)
        .and_then(|f| parse(BufReader::with_capacity(1 << 20, f)))
        .unwrap_or_default();
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_with(HashMap::new);
    seen.insert(p.into(), (size, f.clone()));
    if let Some(to) = FILE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        seen.retain(|p, _| p.is_file());
        if let Ok(b) = serde_json::to_vec(seen) {
            let _ = crate::paths::write_atomic(to, &b);
        }
    }
    f
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The start of a model file with these numbers and tensors in it.
    pub(crate) fn file(arch: &str, numbers: &[(&str, u32)], tensors: &[&str]) -> Vec<u8> {
        let text = |b: &mut Vec<u8>, s: &str| {
            b.extend((s.len() as u64).to_le_bytes());
            b.extend(s.as_bytes());
        };
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend((tensors.len() as u64).to_le_bytes());
        b.extend((numbers.len() as u64 + 2).to_le_bytes());
        text(&mut b, "general.architecture");
        b.extend(8u32.to_le_bytes());
        text(&mut b, arch);
        text(&mut b, "tokenizer.ggml.tokens");
        b.extend(9u32.to_le_bytes());
        b.extend(8u32.to_le_bytes());
        b.extend(2u64.to_le_bytes());
        text(&mut b, "hello");
        text(&mut b, "é");
        for (k, n) in numbers {
            text(&mut b, k);
            b.extend(4u32.to_le_bytes());
            b.extend(n.to_le_bytes());
        }
        for t in tensors {
            text(&mut b, t);
            b.extend(2u32.to_le_bytes());
            b.extend([0; 16 + 4 + 8]);
        }
        b
    }

    #[test]
    fn finds_the_extra_head() {
        let numbers = [
            ("qwen35.block_count", 33),
            ("qwen35.nextn_predict_layers", 1),
        ];
        let with = file(
            "qwen35",
            &numbers,
            &["blk.0.attn_k.weight", "blk.32.nextn.eh_proj.weight"],
        );
        let f = parse(&with[..]).unwrap();
        assert_eq!((f.arch.as_str(), f.layers, f.ahead), ("qwen35", 33, true));
        let without = file("qwen35", &numbers, &["blk.0.attn_k.weight"]);
        assert!(!parse(&without[..]).unwrap().ahead, "the head was left out");
        let split = file(
            "a",
            &[
                ("a.nextn_predict_layers", 1),
                ("split.count", 3),
                ("a.expert_count", 64),
            ],
            &[],
        );
        let f = parse(&split[..]).unwrap();
        assert!(f.ahead && f.experts == 64);
    }

    #[test]
    fn survives_nonsense() {
        assert!(parse(&b"weights"[..]).is_err());
        let mut b = file("a", &[("a.block_count", 1)], &[]);
        b.truncate(b.len() - 2);
        assert!(parse(&b[..]).is_err());
        let mut b = b"GGUF\x03\0\0\0".to_vec();
        b.extend([255; 40]);
        assert!(parse(&b[..]).is_err());
        assert_eq!(facts(Path::new("/nowhere")), Facts::default());
    }
}
