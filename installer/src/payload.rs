use crate::paths::{safe_relative, APP_EXE, MANIFEST_FILE, UNINSTALL_EXE};
use anyhow::{bail, Context, Result};
use std::io::Cursor;
use std::path::PathBuf;
use zip::ZipArchive;

pub static EMBEDDED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.zip"));

pub struct Entry {
    index: usize,
    pub path: PathBuf,
    pub size: u64,
}

pub struct Payload<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
    pub entries: Vec<Entry>,
}

impl<'a> Payload<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self> {
        let mut zip = ZipArchive::new(Cursor::new(bytes)).context("The setup file is damaged.")?;
        let mut names = Vec::new();
        for index in 0..zip.len() {
            let file = zip.by_index(index).context("The setup file is damaged.")?;
            if file.is_dir() {
                continue;
            }
            if file.is_symlink() {
                bail!("The setup file holds a link, which is not allowed.");
            }
            let name = file.name().context("The setup file is damaged.")?;
            let Some(path) = safe_relative(&name) else {
                bail!("The setup file holds an unsafe file name: {name}");
            };
            names.push(Entry {
                index,
                path,
                size: file.size(),
            });
        }

        // Archives made by zipping a folder wrap everything in that folder.
        if !names.iter().any(|e| e.path.as_os_str() == APP_EXE) {
            let wrapper = names
                .iter()
                .find(|e| e.path.file_name().is_some_and(|n| n == APP_EXE))
                .and_then(|e| e.path.parent().map(PathBuf::from));
            match wrapper {
                Some(w) if names.iter().all(|e| e.path.starts_with(&w)) => {
                    for e in &mut names {
                        e.path = e.path.strip_prefix(&w)?.to_path_buf();
                    }
                }
                _ => bail!("The setup file does not contain {APP_EXE}."),
            }
        }

        let reserved = |e: &Entry| {
            let p = e.path.to_string_lossy();
            p.eq_ignore_ascii_case(UNINSTALL_EXE) || p.eq_ignore_ascii_case(MANIFEST_FILE)
        };
        if names.iter().any(reserved) {
            bail!("The setup file uses a reserved file name.");
        }
        Ok(Payload {
            zip,
            entries: names,
        })
    }

    pub fn total_size(&self) -> u64 {
        self.entries.iter().map(|e| e.size).sum()
    }

    pub fn reader(&mut self, i: usize) -> Result<impl std::io::Read + use<'_, 'a>> {
        Ok(self.zip.by_index(self.entries[i].index)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::zip_of;

    fn names(p: &Payload) -> Vec<String> {
        p.entries
            .iter()
            .map(|e| e.path.to_string_lossy().replace('\\', "/"))
            .collect()
    }

    #[test]
    fn flat_and_nested() {
        let zip = zip_of(&[("luminaire.exe", "app"), ("data/a.txt", "hello")]);
        let p = Payload::open(&zip).unwrap();
        assert_eq!(names(&p), ["luminaire.exe", "data/a.txt"]);
        assert_eq!(p.total_size(), 8);
    }

    #[test]
    fn strips_wrapper_folder() {
        let zip = zip_of(&[("Luminaire/luminaire.exe", "a"), ("Luminaire/x/y", "b")]);
        assert_eq!(
            names(&Payload::open(&zip).unwrap()),
            ["luminaire.exe", "x/y"]
        );
    }

    #[test]
    fn rejects_zip_slip_and_reserved() {
        for bad in [
            "../evil.dll",
            "a/../../evil",
            "/abs",
            "C:\\evil",
            "uninstall.exe",
            "Install.json",
        ] {
            let zip = zip_of(&[("luminaire.exe", "a"), (bad, "b")]);
            assert!(Payload::open(&zip).is_err(), "{bad}");
        }
        assert!(Payload::open(&zip_of(&[("other.exe", "a")])).is_err());
        assert!(Payload::open(b"not a zip").is_err());
    }

    #[test]
    fn embedded_payload_opens() {
        assert!(Payload::open(EMBEDDED).is_ok());
    }
}
