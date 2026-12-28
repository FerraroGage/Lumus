use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    /// Stays the same between starts, so a choice of card can be saved.
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub vram_mb: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub cpu: String,
    pub threads: usize,
    pub ram_mb: u64,
    pub gpus: Vec<Gpu>,
    /// Set when text models may spread over several cards: the memory of all of them.
    #[serde(skip)]
    pub shared_mb: Option<u64>,
    /// Set when pictures may go to whichever card has room: the most memory on one card.
    #[serde(skip)]
    pub picture_mb: Option<u64>,
}

impl Hardware {
    fn file(paths: &crate::paths::Paths) -> std::path::PathBuf {
        paths.root.join("this-pc.json")
    }

    /// What was found the last time Lumus looked.
    pub fn remembered(paths: &crate::paths::Paths) -> Option<Self> {
        let h: Self = serde_json::from_slice(&std::fs::read(Self::file(paths)).ok()?).ok()?;
        (h.ram_mb > 0).then_some(h)
    }

    pub fn remember(&self, paths: &crate::paths::Paths) {
        if let Ok(b) = serde_json::to_vec(self) {
            let _ = crate::paths::write_atomic(&Self::file(paths), &b);
        }
    }

    pub fn detect() -> Self {
        let mut sys = sysinfo::System::new();
        sys.refresh_memory();
        sys.refresh_cpu_all();
        let mut gpus = platform_gpus();
        // nvidia-smi reports the real total, DXGI rounds down a reserved slice.
        let mut named: Vec<usize> = vec![];
        for n in nvidia_smi() {
            let twin = gpus
                .iter()
                .enumerate()
                .position(|(i, g)| !named.contains(&i) && g.vendor == "nvidia" && g.name == n.name);
            match twin {
                Some(i) => {
                    gpus[i].vram_mb = n.vram_mb;
                    named.push(i);
                }
                None => {
                    named.push(gpus.len());
                    gpus.push(n);
                }
            }
        }
        gpus.sort_by_key(|g| std::cmp::Reverse(g.vram_mb));
        name_cards(&mut gpus);
        Self {
            cpu: sys
                .cpus()
                .first()
                .map(|c| c.brand().trim().to_string())
                .unwrap_or_default(),
            threads: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4),
            ram_mb: sys.total_memory() / 1024 / 1024,
            gpus,
            shared_mb: None,
            picture_mb: None,
        }
    }

    /// Cards that are worth giving a model.
    pub fn cards(&self) -> impl Iterator<Item = &Gpu> {
        self.gpus
            .iter()
            .filter(|g| g.vram_mb >= crate::cards::USABLE_MB)
    }

    pub fn shared(mut self) -> Self {
        if self.cards().count() > 1 {
            self.shared_mb = Some(self.cards().map(|g| g.vram_mb).sum());
        }
        self
    }

    /// Puts the card the user chose first. The others keep their order.
    pub fn with_main(mut self, id: Option<&str>) -> Self {
        let at = id.and_then(|id| self.gpus.iter().position(|g| g.id == id));
        if let Some(i) = at.filter(|i| self.gpus[*i].vram_mb >= crate::cards::USABLE_MB) {
            self.gpus[..=i].rotate_right(1);
        }
        self
    }

    /// Every card has its own work, and only a model too big for one spreads.
    pub fn apart(mut self) -> Self {
        self.picture_mb = self.cards().map(|g| g.vram_mb).max();
        self.shared()
    }

    pub fn picture_vram_mb(&self) -> u64 {
        self.picture_mb.unwrap_or_else(|| self.vram_mb())
    }

    pub fn text_vram_mb(&self) -> u64 {
        self.shared_mb.unwrap_or_else(|| self.vram_mb())
    }

    /// Dedicated memory of the main card. Integrated graphics report under 2 GB
    /// and are treated as no card at all.
    pub fn vram_mb(&self) -> u64 {
        self.gpus
            .first()
            .map(|g| g.vram_mb)
            .filter(|v| *v >= 2048)
            .unwrap_or(0)
    }
}

fn name_cards(gpus: &mut [Gpu]) {
    for i in 0..gpus.len() {
        let before = gpus[..i].iter().filter(|g| g.name == gpus[i].name).count();
        gpus[i].id = match before {
            0 => gpus[i].name.clone(),
            n => format!("{}#{}", gpus[i].name, n + 1),
        };
    }
}

fn nvidia_smi() -> Vec<Gpu> {
    let mut cmd = std::process::Command::new("nvidia-smi");
    cmd.args([
        "--query-gpu=name,memory.total",
        "--format=csv,noheader,nounits",
    ]);
    crate::proc::hide_window_std(&mut cmd);
    let Ok(out) = cmd.output() else { return vec![] };
    parse_nvidia_smi(&String::from_utf8_lossy(&out.stdout))
}

fn parse_nvidia_smi(s: &str) -> Vec<Gpu> {
    s.lines()
        .filter_map(|l| {
            let (name, mem) = l.rsplit_once(',')?;
            Some(Gpu {
                name: name.trim().into(),
                vendor: "nvidia".into(),
                vram_mb: mem.trim().parse().ok()?,
                ..Default::default()
            })
        })
        .collect()
}

#[cfg(windows)]
fn platform_gpus() -> Vec<Gpu> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    let mut out: Vec<Gpu> = vec![];
    let mut seen = vec![];
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return out;
        };
        let mut i = 0;
        while let Ok(a) = factory.EnumAdapters1(i) {
            i += 1;
            let Ok(d) = a.GetDesc1() else { continue };
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let len = d
                .Description
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(d.Description.len());
            let gpu = Gpu {
                name: String::from_utf16_lossy(&d.Description[..len]),
                vendor: vendor(d.VendorId),
                vram_mb: (d.DedicatedVideoMemory / 1024 / 1024) as u64,
                ..Default::default()
            };
            // Two cards of the same kind differ only in this number.
            let id = (d.AdapterLuid.HighPart, d.AdapterLuid.LowPart);
            if !seen.contains(&id) {
                seen.push(id);
                out.push(gpu);
            }
        }
    }
    out
}

#[cfg(not(windows))]
fn platform_gpus() -> Vec<Gpu> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir("/sys/class/drm") else {
        return out;
    };
    for e in rd.flatten() {
        let dev = e.path().join("device");
        let Ok(v) = std::fs::read_to_string(dev.join("mem_info_vram_total")) else {
            continue;
        };
        if e.file_name().to_string_lossy().contains('-') {
            continue;
        }
        out.push(Gpu {
            name: "AMD Radeon".into(),
            vendor: "amd".into(),
            vram_mb: v.trim().parse::<u64>().unwrap_or(0) / 1024 / 1024,
            ..Default::default()
        });
    }
    out
}

#[allow(dead_code)]
fn vendor(id: u32) -> String {
    match id {
        0x10de => "nvidia",
        0x1002 | 0x1022 => "amd",
        0x8086 => "intel",
        _ => "other",
    }
    .into()
}

/// Free space on the disk that holds `path`, walking up to the nearest folder that exists.
pub fn free_space(path: &Path) -> Option<u64> {
    let mut p = path;
    while !p.exists() {
        p = p.parent()?;
    }
    let p = p.canonicalize().ok()?;
    let p = std::path::PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\").to_string());
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .iter()
        .filter(|d| p.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| d.available_space())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nvidia_smi() {
        let g =
            parse_nvidia_smi("NVIDIA GeForce RTX 4070, 12282\nNVIDIA GeForce GTX 1060 6GB, 6144\n");
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].name, "NVIDIA GeForce RTX 4070");
        assert_eq!(g[1].vram_mb, 6144);
        assert!(parse_nvidia_smi("NVIDIA-SMI has failed").is_empty());
    }

    #[test]
    fn ignores_integrated_graphics() {
        let hw = Hardware {
            gpus: vec![Gpu {
                vram_mb: 512,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(hw.vram_mb(), 0);
    }

    #[test]
    fn two_cards_share_a_model() {
        let gpu = |vram_mb| Gpu {
            vram_mb,
            ..Default::default()
        };
        let two = Hardware {
            gpus: vec![gpu(24576), gpu(12288), gpu(512)],
            ..Default::default()
        };
        assert_eq!((two.vram_mb(), two.text_vram_mb()), (24576, 24576));
        let two = two.shared();
        assert_eq!((two.vram_mb(), two.text_vram_mb()), (24576, 36864));
        let one = Hardware {
            gpus: vec![gpu(8192), gpu(512)],
            ..Default::default()
        };
        assert_eq!(one.shared().text_vram_mb(), 8192);
    }

    #[test]
    fn the_main_card_is_the_users_choice() {
        let gpu = |name: &str, vram_mb| Gpu {
            name: name.into(),
            vram_mb,
            ..Default::default()
        };
        let mut gpus = vec![gpu("Big", 24576), gpu("Small", 8192), gpu("Small", 8192)];
        name_cards(&mut gpus);
        let hw = Hardware {
            gpus,
            ..Default::default()
        };
        let small = hw.clone().with_main(Some("Small#2")).apart();
        assert_eq!(small.gpus[0].id, "Small#2");
        assert_eq!((small.vram_mb(), small.picture_vram_mb()), (8192, 24576));
        assert_eq!(hw.with_main(Some("gone")).vram_mb(), 24576);
    }
}
