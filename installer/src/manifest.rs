use crate::paths::{safe_relative, MANIFEST_FILE, SHORTCUT_NAME, UNINSTALL_EXE};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Manifest {
    pub version: String,
    /// Paths relative to the install folder, with forward slashes.
    pub files: Vec<String>,
    pub desktop_shortcut: Option<PathBuf>,
    pub start_menu_shortcut: Option<PathBuf>,
}

impl Manifest {
    pub fn load(dir: &Path) -> Option<Self> {
        let text = fs::read(dir.join(MANIFEST_FILE)).ok()?;
        serde_json::from_slice(&text).ok()
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        let tmp = dir.join(format!("{MANIFEST_FILE}.pl-new"));
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)
            .and_then(|_| fs::rename(&tmp, dir.join(MANIFEST_FILE)))
            .context("Could not write the list of installed files.")
    }

    /// Listed files that resolve to somewhere inside `dir`. A file reached
    /// through a linked folder is left out.
    pub fn removal_list(&self, dir: &Path) -> Vec<PathBuf> {
        self.files
            .iter()
            .filter_map(|f| safe_relative(f))
            .filter(|rel| !crosses_link(dir, rel))
            .map(|rel| dir.join(rel))
            .collect()
    }

    pub fn shortcuts(&self) -> impl Iterator<Item = &PathBuf> {
        [&self.desktop_shortcut, &self.start_menu_shortcut]
            .into_iter()
            .flatten()
            .filter(|p| p.file_name().is_some_and(|n| n == SHORTCUT_NAME))
    }
}

pub fn crosses_link(dir: &Path, rel: &Path) -> bool {
    let mut at = dir.to_path_buf();
    let Some(parent) = rel.parent() else {
        return false;
    };
    parent.components().any(|c| {
        at.push(c);
        fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink())
    })
}

/// Removes listed files, then any folders that became empty. `uninstall.exe`
/// is left to the caller because it may be the running program.
pub fn remove_files(dir: &Path, manifest: &Manifest) -> Vec<PathBuf> {
    let mut failed = Vec::new();
    for path in manifest.removal_list(dir) {
        if path.file_name().is_some_and(|n| n == UNINSTALL_EXE) && path.parent() == Some(dir) {
            continue;
        }
        if let Err(e) = fs::remove_file(&path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                failed.push(path);
            }
        }
    }
    prune_empty_dirs(dir, manifest);
    failed
}

pub fn prune_empty_dirs(dir: &Path, manifest: &Manifest) {
    let mut folders: Vec<PathBuf> = manifest
        .removal_list(dir)
        .iter()
        .flat_map(|p| p.ancestors().skip(1).take_while(|a| *a != dir))
        .map(Path::to_path_buf)
        .collect();
    folders.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    folders.dedup();
    for folder in folders {
        // Fails on purpose when something the user added is still inside.
        let _ = fs::remove_dir(folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn manifest(files: &[&str]) -> Manifest {
        Manifest {
            files: files.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn removes_only_listed_files() {
        let tmp = TempDir::new();
        let dir = tmp.path().join("app");
        fs::create_dir_all(dir.join("res/deep")).unwrap();
        fs::create_dir_all(dir.join("mine")).unwrap();
        for f in [
            "luminaire.exe",
            "res/deep/a",
            "mine/keep.txt",
            "uninstall.exe",
        ] {
            fs::write(dir.join(f), "x").unwrap();
        }
        let m = manifest(&["luminaire.exe", "res/deep/a", "uninstall.exe", "gone"]);
        assert!(remove_files(&dir, &m).is_empty());
        assert!(!dir.join("luminaire.exe").exists());
        assert!(!dir.join("res").exists());
        assert!(dir.join("mine/keep.txt").exists());
        assert!(dir.join("uninstall.exe").exists());
    }

    #[test]
    fn ignores_tampered_entries() {
        let tmp = TempDir::new();
        let dir = tmp.path().join("app");
        fs::create_dir_all(&dir).unwrap();
        fs::write(tmp.path().join("victim"), "x").unwrap();
        let abs = tmp.path().join("victim").to_string_lossy().into_owned();
        let m = manifest(&["../victim", &abs]);
        assert!(m.removal_list(&dir).is_empty());
        remove_files(&dir, &m);
        assert!(tmp.path().join("victim").exists());
    }

    #[cfg(unix)]
    #[test]
    fn does_not_delete_through_links() {
        let tmp = TempDir::new();
        let (dir, other) = (tmp.path().join("app"), tmp.path().join("other"));
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("a"), "x").unwrap();
        std::os::unix::fs::symlink(&other, dir.join("res")).unwrap();
        remove_files(&dir, &manifest(&["res/a"]));
        assert!(other.join("a").exists());
    }

    #[test]
    fn shortcuts_must_have_our_name() {
        let m = Manifest {
            desktop_shortcut: Some("/d/Luminaire.lnk".into()),
            start_menu_shortcut: Some("/d/notes.txt".into()),
            ..Default::default()
        };
        assert_eq!(m.shortcuts().count(), 1);
    }

    #[test]
    fn round_trip() {
        let tmp = TempDir::new();
        let m = manifest(&["a", "b/c"]);
        m.save(tmp.path()).unwrap();
        assert_eq!(Manifest::load(tmp.path()), Some(m));
    }
}
