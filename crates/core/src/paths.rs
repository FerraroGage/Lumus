use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    pub fn new(root: PathBuf) -> std::io::Result<Self> {
        let p = Self { root };
        for d in [
            p.root.clone(),
            p.engines(),
            p.images(),
            p.chats(),
            p.backups(),
            p.logs(),
            p.models_default(),
            p.attachments(),
        ] {
            std::fs::create_dir_all(d)?;
        }
        Ok(p)
    }

    /// `LUMUS_DATA` overrides the location, for portable setups and tests.
    pub fn default_root() -> PathBuf {
        if let Some(p) = std::env::var_os("LUMUS_DATA") {
            return PathBuf::from(p);
        }
        dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Lumus")
    }

    pub fn projects_default() -> PathBuf {
        dirs::document_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(std::env::temp_dir)
            .join("Lumus")
    }

    pub fn engines(&self) -> PathBuf {
        self.root.join("engines")
    }
    pub fn images(&self) -> PathBuf {
        self.root.join("images")
    }
    pub fn chats(&self) -> PathBuf {
        self.root.join("chats")
    }
    pub fn backups(&self) -> PathBuf {
        self.root.join("backups")
    }
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
    /// Pictures from the clipboard, until they are sent.
    pub fn pasted(&self) -> PathBuf {
        self.root.join("pasted")
    }
    pub fn attachments(&self) -> PathBuf {
        self.root.join("attachments")
    }
    pub fn models_default(&self) -> PathBuf {
        self.root.join("models")
    }
    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    pub fn secrets(&self) -> PathBuf {
        self.root.join("secrets.bin")
    }
    pub fn library(&self) -> PathBuf {
        self.root.join("library.json")
    }
}

/// Write through a temp file so a crash never leaves half a JSON file behind.
pub fn write_atomic(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}
