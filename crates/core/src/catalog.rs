use crate::hardware::Hardware;
use crate::paths::{write_atomic, Paths};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Chat,
    Code,
    Image,
    Video,
    Speech,
    /// Writes down what someone says.
    Listen,
    /// Turns text into numbers that other programs search with.
    Embed,
}

impl Role {
    pub const ALL: [Role; 7] = [
        Role::Chat,
        Role::Code,
        Role::Image,
        Role::Video,
        Role::Speech,
        Role::Listen,
        Role::Embed,
    ];
    /// What the chat can be asked to do.
    pub const JOBS: [Role; 5] = [
        Role::Chat,
        Role::Code,
        Role::Image,
        Role::Video,
        Role::Speech,
    ];

    /// How the app names this kind of model to the user.
    pub fn word(self) -> &'static str {
        match self {
            Role::Chat => "chat",
            Role::Code => "coding",
            Role::Image => "picture",
            Role::Video => "video",
            Role::Speech => "voice",
            Role::Listen => "dictation",
            Role::Embed => "search",
        }
    }

    /// Runs on the processor and never needs the graphics card.
    pub fn is_small(self) -> bool {
        matches!(self, Role::Speech | Role::Listen | Role::Embed)
    }

    /// Chat and coding models run in the text engine and can stand in for each other.
    pub fn is_text(self) -> bool {
        matches!(self, Role::Chat | Role::Code)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    #[default]
    Model,
    /// Lets a chat model look at pictures.
    Vision,
    Vae,
    /// Text encoder of an image or video model.
    Encoder,
    /// Decodes the sound of a video model.
    Sound,
    /// Joins the text encoder of a video model to its picture and sound halves.
    Connectors,
    /// Another piece the engine finds by its file name.
    Part,
    /// Guesses the next words for a text model, which then only checks them.
    Draft,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelFile {
    pub repo: String,
    pub path: String,
    #[serde(default)]
    pub kind: FileKind,
    pub size: u64,
}

impl ModelFile {
    /// Keyed by repo so two models sharing an encoder share one copy on disk.
    pub fn local(&self, models_dir: &Path) -> PathBuf {
        let mut p = models_dir.join(self.repo.replace('/', "--"));
        for part in self
            .path
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".." && *s != ".")
        {
            p.push(part);
        }
        p
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ImageDefaults {
    pub steps: u32,
    pub cfg: f32,
    pub width: u32,
    pub height: u32,
    pub sampler: Option<String>,
    /// The weights hold only the diffusion part; VAE and encoders are separate files.
    pub split: bool,
    pub encoder_flag: Option<String>,
    pub extra: Vec<String>,
    /// Only for video.
    pub fps: u32,
    pub frames: u32,
    /// Can bring an attached picture to life.
    pub from_picture: bool,
    /// Frames come in groups of this many plus the first. Zero means four.
    pub group: u32,
    /// Noise levels a fast model was trained with, one more than its steps.
    pub sigmas: Option<String>,
    /// So large that the engine should share it out between card and memory itself.
    pub self_fit: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub id: String,
    pub name: String,
    pub maker: String,
    pub summary: String,
    pub roles: Vec<Role>,
    #[serde(default)]
    pub uncensored: bool,
    pub license: String,
    #[serde(default)]
    pub params: String,
    /// Mixture-of-experts models stay usable with part of the weights in system memory.
    #[serde(default)]
    pub moe: bool,
    /// Runs some of its layers several times for each word.
    #[serde(default)]
    pub looped: bool,
    /// A kind of model that the released engine did not know when this list was made.
    #[serde(default)]
    pub needs: Option<String>,
    #[serde(default)]
    pub max_context: u32,
    pub files: Vec<ModelFile>,
    #[serde(default)]
    pub image: Option<ImageDefaults>,
    #[serde(default)]
    pub custom: bool,
    /// Set for a file the user picked from disk: used where it is, never deleted.
    #[serde(default)]
    pub external_path: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    Great,
    Slow,
    No,
}

impl Model {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    fn is_small(&self) -> bool {
        self.roles.iter().any(|r| r.is_small())
    }

    pub fn has(&self, r: Role) -> bool {
        self.roles.contains(&r)
    }

    pub fn is_text(&self) -> bool {
        self.roles.iter().any(|r| r.is_text())
    }

    /// Memory needed to run, in MB: weights plus working room.
    pub fn need_mb(&self) -> u64 {
        let mb = |b: u64| b / 1024 / 1024;
        if self.is_small() {
            return mb(self.size()) + 300;
        }
        if !self.is_text() {
            // The encoder is moved to system memory while the picture is drawn.
            let main = self
                .files
                .iter()
                .filter(|f| f.kind == FileKind::Model)
                .map(|f| f.size)
                .max()
                .unwrap_or(0);
            mb(main) + if self.has(Role::Video) { 3000 } else { 1500 }
        } else {
            let w = mb(self.size());
            w + 1200 + w / 12
        }
    }

    pub fn fit(&self, hw: &Hardware) -> Fit {
        let vram = if self.is_text() {
            hw.text_vram_mb()
        } else {
            hw.picture_vram_mb()
        };
        let ram = hw.ram_mb;
        let need = self.need_mb();
        let total = self.size() / 1024 / 1024;
        if self.is_small() {
            // Voices run on the processor and are quick there.
            return if need + 2000 <= ram {
                Fit::Great
            } else {
                Fit::Slow
            };
        }
        if vram > 0 && need <= vram {
            // An image model also has to park its encoder in system memory.
            // A video model also keeps its own weights there between steps.
            let parked = if self.has(Role::Video) {
                total + 4000 <= ram
            } else {
                total + 3000 <= ram + vram
            };
            return if parked { Fit::Great } else { Fit::Slow };
        }
        if !self.is_text() {
            // Without a graphics card a few seconds of video would take hours.
            if self.has(Role::Video) && vram < 4000 {
                return Fit::No;
            }
            return if (vram >= 4000 && total + 4000 <= ram) || (vram == 0 && need + 6000 <= ram) {
                Fit::Slow
            } else {
                Fit::No
            };
        }
        let room = vram + ram.saturating_sub(4500);
        if need > room {
            // On a small PC the weights can stay on the disk and be read as they are needed.
            let squeezes = ram < 12_000 && total <= room;
            return if squeezes { Fit::Slow } else { Fit::No };
        }
        if self.moe && vram >= 6000 && need <= vram * 5 / 2 {
            return Fit::Great;
        }
        if vram == 0 && need < 3600 {
            return Fit::Great;
        }
        Fit::Slow
    }

    pub fn path_of(&self, kind: FileKind, models_dir: &Path) -> Option<PathBuf> {
        if kind == FileKind::Model {
            if let Some(p) = &self.external_path {
                return Some(p.clone());
            }
        }
        self.files
            .iter()
            .find(|f| f.kind == kind)
            .map(|f| f.local(models_dir))
    }

    pub fn installed(&self, models_dir: &Path) -> bool {
        if let Some(p) = &self.external_path {
            return p.is_file();
        }
        !self.files.is_empty() && self.files.iter().all(|f| f.local(models_dir).is_file())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Catalog {
    pub models: Vec<Model>,
}

impl Catalog {
    pub fn load(paths: &Paths) -> Self {
        let mut c: Catalog = serde_json::from_str(include_str!("../../../catalog/catalog.json"))
            .expect("built-in catalog is valid");
        if let Ok(b) = std::fs::read(paths.library()) {
            match serde_json::from_slice::<Vec<Model>>(&b) {
                Ok(custom) => c.models.extend(custom),
                Err(e) => tracing::warn!("library.json could not be read: {e}"),
            }
        }
        c
    }

    pub fn save_custom(&self, paths: &Paths) -> anyhow::Result<()> {
        let custom: Vec<_> = self.models.iter().filter(|m| m.custom).collect();
        write_atomic(&paths.library(), &serde_json::to_vec_pretty(&custom)?)?;
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&Model> {
        self.models.iter().find(|m| m.id == id)
    }
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Starter {
    pub conductor: Option<String>,
    pub coder: Option<String>,
    pub image: Option<String>,
    pub video: Option<String>,
    pub speech: Option<String>,
    pub listen: Option<String>,
    pub embed: Option<String>,
}

/// What to offer when someone asks for something no installed model can do: the best
/// match first, then up to two others that run on this PC.
pub fn offer<'a>(
    models: &'a [Model],
    hw: &Hardware,
    role: Role,
    uncensored: bool,
    installed: impl Fn(&Model) -> bool,
) -> Vec<&'a Model> {
    let s = recommend(models, hw, uncensored);
    let best = match role {
        Role::Chat => s.conductor,
        Role::Code => s.coder,
        Role::Image => s.image,
        Role::Video => s.video,
        Role::Speech => s.speech,
        Role::Listen => s.listen,
        Role::Embed => s.embed,
    };
    let mut v: Vec<&Model> = models
        .iter()
        .filter(|m| {
            m.has(role)
                && !m.custom
                && m.needs.is_none()
                && !installed(m)
                && m.fit(hw) != Fit::No
                && (m.uncensored || !uncensored)
        })
        .collect();
    v.sort_by_key(|m| {
        (
            Some(&m.id) != best.as_ref(),
            m.fit(hw) != Fit::Great,
            m.uncensored != uncensored,
        )
    });
    v.truncate(3);
    v
}

/// The catalog lists each role best-first, so the first one that runs well wins.
pub fn recommend(models: &[Model], hw: &Hardware, uncensored: bool) -> Starter {
    let pick = |role: Role, ok: &dyn Fn(&Model) -> bool| {
        let c: Vec<&Model> = models
            .iter()
            .filter(|m| !m.custom && m.needs.is_none() && m.has(role) && ok(m))
            .collect();
        c.iter()
            .find(|m| m.fit(hw) == Fit::Great)
            .copied()
            .or_else(|| {
                c.iter()
                    .filter(|m| m.fit(hw) == Fit::Slow)
                    .min_by_key(|m| m.size())
                    .copied()
            })
            .map(|m| m.id.clone())
    };
    // The conductor answers first on every message, so it has to be quick to load:
    // keep it under roughly two thirds of the card.
    let vram = hw.vram_mb();
    let light = |m: &Model| m.need_mb() <= (vram * 2 / 3).clamp(5000, 14000);
    let conductor = pick(Role::Chat, &|m| m.uncensored == uncensored && light(m))
        .or_else(|| pick(Role::Chat, &|m| light(m) && !m.uncensored))
        .or_else(|| pick(Role::Chat, &|m| !m.uncensored));
    Starter {
        conductor,
        coder: pick(Role::Code, &|m| !m.uncensored),
        image: pick(Role::Image, &|_| true),
        video: pick(Role::Video, &|_| true),
        speech: pick(Role::Speech, &|_| true),
        listen: pick(Role::Listen, &|_| true),
        embed: pick(Role::Embed, &|_| true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::Gpu;

    fn hw(vram: u64, ram: u64) -> Hardware {
        Hardware {
            ram_mb: ram * 1024,
            gpus: vec![Gpu {
                vram_mb: vram * 1024,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn builtin() -> Catalog {
        serde_json::from_str(include_str!("../../../catalog/catalog.json")).unwrap()
    }

    #[test]
    fn catalog_is_sane() {
        let c = builtin();
        let mut ids = std::collections::HashSet::new();
        for m in &c.models {
            assert!(ids.insert(&m.id), "duplicate id {}", m.id);
            assert!(
                !m.roles.is_empty() && !m.files.is_empty() && !m.license.is_empty(),
                "{}",
                m.id
            );
            assert!(
                m.files.iter().any(|f| f.kind == FileKind::Model),
                "{}",
                m.id
            );
            assert_eq!(
                m.has(Role::Image) || m.has(Role::Video),
                m.image.is_some(),
                "{}",
                m.id
            );
            for f in &m.files {
                assert!(
                    (f.size > 1_000_000 || f.kind == FileKind::Part)
                        && f.repo.matches('/').count() == 1,
                    "{}",
                    m.id
                );
            }
        }
    }

    #[test]
    fn every_common_pc_gets_a_full_starter_set() {
        let c = builtin();
        for (v, r) in [
            (0, 16),
            (6, 16),
            (8, 16),
            (8, 32),
            (12, 32),
            (16, 32),
            (24, 64),
        ] {
            let s = recommend(&c.models, &hw(v, r), false);
            assert!(
                s.conductor.is_some(),
                "no conductor for {v} GB card, {r} GB memory"
            );
            assert!(s.coder.is_some(), "no coder for {v} GB card, {r} GB memory");
            assert!(s.speech.is_some(), "no voice for {r} GB memory");
            assert_eq!(
                s.video.is_some(),
                v > 0,
                "video for {v} GB card, {r} GB memory"
            );
            assert!(
                s.image.is_some(),
                "no image model for {v} GB card, {r} GB memory"
            );
            let u = recommend(&c.models, &hw(v, r), true);
            let u = c.get(u.conductor.as_deref().unwrap()).unwrap();
            assert!(u.uncensored, "no uncensored conductor for {v}/{r}");
        }
    }

    #[test]
    fn the_big_video_model_goes_to_pcs_that_can_hold_it() {
        let c = builtin();
        let video = |v, r| recommend(&c.models, &hw(v, r), false).video.unwrap();
        assert_eq!(video(16, 32), "ltx-2.3");
        assert_eq!(video(24, 64), "ltx-2.3");
        assert_ne!(video(16, 16), "ltx-2.3", "its weights do not fit in 16 GB");
        assert_eq!(video(10, 32), "wan2.2-5b-turbo");
        assert_eq!(video(8, 16), "wan2.2-5b-turbo");
    }

    #[test]
    fn a_small_pc_still_gets_a_chat() {
        let c = builtin();
        let mut small = hw(0, 8);
        // Windows keeps part of the memory for itself.
        small.ram_mb = 7900;
        let s = recommend(&c.models, &small, false);
        assert!(s.conductor.is_some() && s.coder.is_some() && s.speech.is_some());
        assert!(recommend(&c.models, &small, true).conductor.is_some());
    }

    #[test]
    fn local_paths_cannot_escape() {
        let f = ModelFile {
            repo: "a/b".into(),
            path: "../../x/./y.gguf".into(),
            kind: FileKind::Model,
            size: 1,
        };
        assert_eq!(f.local(Path::new("/m")), PathBuf::from("/m/a--b/x/y.gguf"));
    }
}
