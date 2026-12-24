use crate::install::Progress;
use crate::manifest::{self, Manifest};
use crate::paths::{self, MANIFEST_FILE, UNINSTALL_EXE};
use crate::platform::System;
use crate::size;
use anyhow::{bail, Result};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Plan {
    pub dir: PathBuf,
    pub delete_data: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// Set when there was no file list, so the program files were left alone.
    pub files_left: bool,
    /// The uninstaller is still on disk and has to be removed after exit.
    pub uninstaller_left: Option<PathBuf>,
}

pub fn uninstall(system: &dyn System, plan: &Plan, report: &dyn Fn(Progress)) -> Result<Outcome> {
    let say = |fraction: f32, step: &str| {
        crate::log::line(step);
        report(Progress {
            fraction,
            step: step.into(),
            can_cancel: false,
        });
    };
    let _lock = system.lock()?;
    let dir = plan.dir.as_path();
    let mut outcome = Outcome::default();
    crate::log::line(format!("removing {}", dir.display()));

    say(0.1, "Closing Luminaire");
    system.close_app(dir)?;

    // Another copy may have been installed elsewhere since. Its shortcuts and
    // settings entry stay.
    let current = system
        .registered_dir()
        .is_none_or(|p| paths::same_path(&p, dir));

    say(0.3, "Removing program files");
    let record = Manifest::load(dir);
    if let Some(record) = &record {
        let failed = manifest::remove_files(dir, record);
        if let Some(first) = failed.first() {
            bail!(
                "Could not delete {}. Close anything that is using it and try again.",
                first.display()
            );
        }
    } else {
        outcome.files_left = dir.exists();
    }

    if plan.delete_data {
        say(0.55, "Deleting chats, images and models");
        let data = system.data_dir();
        if let Err(e) = size::remove_tree(&data) {
            crate::log::line(format!("data: {e}"));
            bail!(
                "Some files in {} could not be deleted. Close anything that is using them and try again.",
                data.display()
            );
        }
    }

    say(0.85, "Removing shortcuts");
    if current {
        if let Some(record) = &record {
            for link in record.shortcuts() {
                let _ = fs::remove_file(link);
            }
        }
        system.unregister()?;
    }

    if record.is_some() {
        let _ = fs::remove_file(dir.join(MANIFEST_FILE));
        let exe = dir.join(UNINSTALL_EXE);
        if exe.exists() && fs::remove_file(&exe).is_err() {
            outcome.uninstaller_left = Some(exe);
        }
        let _ = fs::remove_dir(dir);
    }

    say(1.0, "Done");
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::tests::setup;
    use crate::testutil::{zip_of, TempDir};

    fn installed(tmp: &TempDir) -> (crate::install::tests::Fake, PathBuf) {
        let (fake, plan) = setup(tmp);
        let zip = zip_of(&[("luminaire.exe", "a"), ("res/x", "b")]);
        crate::install::install(&fake, &zip, &plan, &|_| {}).unwrap();
        fs::create_dir_all(fake.data_dir().join("chats")).unwrap();
        fs::write(fake.data_dir().join("chats/1"), "hi").unwrap();
        (fake, plan.dir)
    }

    #[test]
    fn keeps_data_and_user_files_by_default() {
        let tmp = TempDir::new();
        let (fake, dir) = installed(&tmp);
        fs::write(dir.join("notes.txt"), "mine").unwrap();
        let links: Vec<_> = Manifest::load(&dir).unwrap().shortcuts().cloned().collect();
        assert_eq!(links.len(), 2);

        let plan = Plan {
            dir: dir.clone(),
            delete_data: false,
        };
        uninstall(&fake, &plan, &|_| {}).unwrap();

        let left: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left, ["notes.txt"]);
        assert!(links.iter().all(|l| !l.exists()));
        assert!(fake.data_dir().join("chats/1").exists());
        assert_eq!(fake.registered_dir(), None);
    }

    #[test]
    fn deletes_data_when_asked() {
        let tmp = TempDir::new();
        let (fake, dir) = installed(&tmp);
        uninstall(
            &fake,
            &Plan {
                dir: dir.clone(),
                delete_data: true,
            },
            &|_| {},
        )
        .unwrap();
        assert!(!dir.exists());
        assert!(!fake.data_dir().exists());
    }

    #[test]
    fn without_a_file_list_nothing_is_deleted() {
        let tmp = TempDir::new();
        let (fake, dir) = installed(&tmp);
        fs::remove_file(dir.join(MANIFEST_FILE)).unwrap();
        let out = uninstall(
            &fake,
            &Plan {
                dir: dir.clone(),
                delete_data: false,
            },
            &|_| {},
        )
        .unwrap();
        assert!(out.files_left);
        assert!(dir.join("luminaire.exe").exists());
    }
}
