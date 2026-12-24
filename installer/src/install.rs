use crate::manifest::{self, Manifest};
use crate::paths::{self, APP_EXE, UNINSTALL_EXE};
use crate::payload::Payload;
use crate::platform::{Registration, Shortcut, System};
use crate::size::human;
use anyhow::{bail, Context, Result};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const SPARE_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShortcutChoice {
    Create,
    Remove,
    Keep,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub dir: PathBuf,
    pub desktop: ShortcutChoice,
    pub start_menu: ShortcutChoice,
    pub version: String,
    /// The running setup program, copied in as the uninstaller.
    pub setup_exe: PathBuf,
}

pub struct Progress {
    pub fraction: f32,
    pub step: String,
    /// False once files are being changed, when closing would leave a mess.
    pub can_cancel: bool,
}

/// Shortcut choices for an update: whatever the person has now.
pub fn existing_shortcuts(dir: &Path) -> (ShortcutChoice, ShortcutChoice) {
    let Some(m) = Manifest::load(dir) else {
        return (ShortcutChoice::Create, ShortcutChoice::Create);
    };
    let choice = |link: &Option<PathBuf>| match link {
        Some(p) if p.exists() => ShortcutChoice::Create,
        _ => ShortcutChoice::Keep,
    };
    (choice(&m.desktop_shortcut), choice(&m.start_menu_shortcut))
}

struct Staged {
    target: PathBuf,
    new: PathBuf,
    old: PathBuf,
    replaced: bool,
}

/// Files are written beside their targets first and swapped in together, so a
/// failure leaves the previous version working.
#[derive(Default)]
struct Stage {
    files: Vec<Staged>,
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    s.into()
}

impl Stage {
    fn write(
        &mut self,
        target: PathBuf,
        from: &mut dyn Read,
        on_bytes: &mut dyn FnMut(u64),
    ) -> Result<()> {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).with_context(|| cannot_write(parent))?;
        }
        let file = Staged {
            new: with_suffix(&target, ".pl-new"),
            old: with_suffix(&target, ".pl-old"),
            target,
            replaced: false,
        };
        let mut out = File::create(&file.new).with_context(|| cannot_write(&file.new))?;
        let new = file.new.clone();
        self.files.push(file);
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            let n = from.read(&mut buf).context("The setup file is damaged.")?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])
                .with_context(|| cannot_write(&new))?;
            on_bytes(n as u64);
        }
        out.sync_all().with_context(|| cannot_write(&new))
    }

    fn commit(&mut self) -> Result<()> {
        for i in 0..self.files.len() {
            let f = &mut self.files[i];
            let step = (|| {
                if f.target.exists() {
                    let _ = fs::remove_file(&f.old);
                    retry(|| fs::rename(&f.target, &f.old))?;
                    f.replaced = true;
                }
                retry(|| fs::rename(&f.new, &f.target))
            })();
            if let Err(e) = step {
                let target = f.target.clone();
                self.roll_back(i);
                return Err(e).with_context(|| cannot_write(&target));
            }
        }
        for f in &self.files {
            let _ = fs::remove_file(&f.old);
        }
        self.files.clear();
        Ok(())
    }

    fn roll_back(&mut self, last: usize) {
        for f in self.files[..=last].iter().rev() {
            if f.replaced {
                let _ = fs::remove_file(&f.target);
                let _ = fs::rename(&f.old, &f.target);
            } else if !f.new.exists() {
                let _ = fs::remove_file(&f.target);
            }
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        for f in &self.files {
            let _ = fs::remove_file(&f.new);
        }
    }
}

fn cannot_write(path: &Path) -> String {
    format!(
        "Could not write to {}. Check that you can save files there.",
        path.display()
    )
}

/// Antivirus scanners briefly hold new files open.
fn retry(mut op: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    for _ in 0..20 {
        if op().is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    op()
}

pub fn install(
    system: &dyn System,
    payload: &[u8],
    plan: &Plan,
    report: &dyn Fn(Progress),
) -> Result<()> {
    let say = |fraction: f32, step: &str, can_cancel: bool| {
        if can_cancel {
            crate::log::line(step);
        }
        report(Progress {
            fraction,
            step: step.into(),
            can_cancel,
        });
    };
    let _lock = system.lock()?;
    let dir = plan.dir.as_path();
    paths::check_install_dir(dir, &system.data_dir()).map_err(anyhow::Error::msg)?;
    crate::log::line(format!("installing {} to {}", plan.version, dir.display()));

    say(0.02, "Checking disk space", true);
    let mut payload = Payload::open(payload)?;
    let setup_size = fs::metadata(&plan.setup_exe)
        .context("Could not read the setup file.")?
        .len();
    let total = payload.total_size() + setup_size;
    if let Some(free) = system.free_space(dir) {
        let need = total + SPARE_BYTES;
        if free < need {
            bail!(
                "Not enough disk space. Luminaire needs {} and this drive has {} free.",
                // Keeps the number and unit on one line.
                human(need).replace(' ', "\u{a0}"),
                human(free).replace(' ', "\u{a0}")
            );
        }
    }

    if !system.has_webview2() {
        system.install_webview2(&|step| say(0.1, step, true))?;
    }

    say(0.25, "Closing Luminaire", false);
    system.close_app(dir)?;

    let previous_dir = system
        .registered_dir()
        .filter(|p| !paths::same_path(p, dir));
    let previous = Manifest::load(dir).unwrap_or_default();

    fs::create_dir_all(dir).with_context(|| cannot_write(dir))?;
    let mut new_files: Vec<String> = payload
        .entries
        .iter()
        .map(|e| e.path.to_string_lossy().replace('\\', "/"))
        .collect();
    new_files.push(UNINSTALL_EXE.into());

    let mut stage = Stage::default();
    let mut done = 0u64;
    let mut advance = |n: u64, step: &str| {
        done += n;
        let part = done as f32 / total.max(1) as f32;
        report(Progress {
            fraction: 0.3 + 0.6 * part,
            step: step.into(),
            can_cancel: false,
        });
    };
    for i in 0..payload.entries.len() {
        let rel = payload.entries[i].path.clone();
        if manifest::crosses_link(dir, &rel) {
            bail!(
                "A folder inside {} is a link. Remove it and try again.",
                dir.display()
            );
        }
        let mut from = payload.reader(i)?;
        stage.write(dir.join(&rel), &mut from, &mut |n| {
            advance(n, "Copying files")
        })?;
    }
    let uninstaller = dir.join(UNINSTALL_EXE);
    if !paths::same_path(&plan.setup_exe, &uninstaller) {
        let mut from = File::open(&plan.setup_exe).context("Could not read the setup file.")?;
        stage.write(uninstaller, &mut from, &mut |n| {
            advance(n, "Adding the uninstaller")
        })?;
    }

    // Listed before the swap, so an interrupted install can still be removed.
    let mut record = Manifest {
        version: previous.version.clone(),
        files: new_files.clone(),
        ..previous.clone()
    };
    for old in &previous.files {
        if !record.files.iter().any(|f| f.eq_ignore_ascii_case(old)) {
            record.files.push(old.clone());
        }
    }
    record.save(dir)?;
    stage.commit()?;

    let stale = Manifest {
        files: previous
            .files
            .iter()
            .filter(|old| !new_files.iter().any(|f| f.eq_ignore_ascii_case(old)))
            .cloned()
            .collect(),
        ..Default::default()
    };
    manifest::remove_files(dir, &stale);
    record.version = plan.version.clone();
    record.files = new_files;
    record.save(dir)?;

    say(0.92, "Creating shortcuts", false);
    let target = dir.join(APP_EXE);
    for (which, choice) in [
        (Shortcut::Desktop, plan.desktop),
        (Shortcut::StartMenu, plan.start_menu),
    ] {
        let slot = match which {
            Shortcut::Desktop => &mut record.desktop_shortcut,
            Shortcut::StartMenu => &mut record.start_menu_shortcut,
        };
        match choice {
            ShortcutChoice::Keep => {}
            ShortcutChoice::Remove => {
                if let Some(link) = slot.take().filter(|p| p.ends_with(paths::SHORTCUT_NAME)) {
                    let _ = fs::remove_file(link);
                }
            }
            ShortcutChoice::Create => {
                if let Some(link) = system.shortcut_path(which) {
                    system.create_shortcut(&link, &target)?;
                    *slot = Some(link);
                }
            }
        }
    }
    record.save(dir)?;

    say(0.96, "Finishing up", false);
    system.register(&Registration {
        dir,
        version: &plan.version,
        size_kb: (total / 1024).min(u32::MAX as u64) as u32,
    })?;

    // Installing to a new folder moves the app, so take the old copy away.
    if let Some(old_dir) = previous_dir {
        if !paths::is_inside(dir, &old_dir) && !paths::is_inside(&old_dir, dir) {
            remove_old_copy(system, &old_dir, &record);
        }
    }

    say(1.0, "Done", false);
    Ok(())
}

fn remove_old_copy(system: &dyn System, dir: &Path, new: &Manifest) {
    let Some(old) = Manifest::load(dir) else {
        return;
    };
    if system.close_app(dir).is_err() || !manifest::remove_files(dir, &old).is_empty() {
        return;
    }
    // Shortcuts that were not rewritten would point at nothing.
    for link in old.shortcuts() {
        if !new.shortcuts().any(|kept| kept == link) {
            let _ = fs::remove_file(link);
        }
    }
    let _ = fs::remove_file(dir.join(UNINSTALL_EXE));
    let _ = fs::remove_file(dir.join(paths::MANIFEST_FILE));
    let _ = fs::remove_dir(dir);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testutil::{zip_of, TempDir};
    use std::cell::RefCell;

    #[derive(Default)]
    pub struct Fake {
        pub root: PathBuf,
        pub registered: RefCell<Option<PathBuf>>,
        pub free: Option<u64>,
    }

    impl System for Fake {
        fn local_app_data(&self) -> PathBuf {
            self.root.join("local")
        }
        fn free_space(&self, _: &Path) -> Option<u64> {
            self.free
        }
        fn lock(&self) -> Result<Box<dyn std::any::Any>> {
            Ok(Box::new(()))
        }
        fn close_app(&self, _: &Path) -> Result<()> {
            Ok(())
        }
        fn has_webview2(&self) -> bool {
            true
        }
        fn install_webview2(&self, _: &dyn Fn(&str)) -> Result<()> {
            Ok(())
        }
        fn shortcut_path(&self, which: Shortcut) -> Option<PathBuf> {
            let folder = self.root.join(format!("{which:?}"));
            fs::create_dir_all(&folder).unwrap();
            Some(folder.join(paths::SHORTCUT_NAME))
        }
        fn create_shortcut(&self, link: &Path, _: &Path) -> Result<()> {
            Ok(fs::write(link, "lnk")?)
        }
        fn registered_dir(&self) -> Option<PathBuf> {
            self.registered.borrow().clone()
        }
        fn register(&self, entry: &Registration) -> Result<()> {
            *self.registered.borrow_mut() = Some(entry.dir.to_path_buf());
            Ok(())
        }
        fn unregister(&self) -> Result<()> {
            *self.registered.borrow_mut() = None;
            Ok(())
        }
    }

    pub fn setup(tmp: &TempDir) -> (Fake, Plan) {
        let fake = Fake {
            root: tmp.path().to_path_buf(),
            ..Default::default()
        };
        let setup_exe = tmp.path().join("setup.exe");
        fs::write(&setup_exe, "setup").unwrap();
        let plan = Plan {
            dir: fake.default_dir(),
            desktop: ShortcutChoice::Create,
            start_menu: ShortcutChoice::Create,
            version: "1.0.0".into(),
            setup_exe,
        };
        (fake, plan)
    }

    #[test]
    fn installs_then_updates() {
        let tmp = TempDir::new();
        let (fake, mut plan) = setup(&tmp);
        let v1 = zip_of(&[("luminaire.exe", "one"), ("old/lib.dll", "x")]);
        install(&fake, &v1, &plan, &|_| {}).unwrap();
        let dir = plan.dir.clone();
        assert_eq!(
            fs::read_to_string(dir.join("luminaire.exe")).unwrap(),
            "one"
        );
        assert_eq!(
            fs::read_to_string(dir.join("uninstall.exe")).unwrap(),
            "setup"
        );
        assert_eq!(fake.registered_dir(), Some(dir.clone()));
        fs::write(dir.join("mine.txt"), "keep").unwrap();

        // The person deleted the desktop shortcut, so an update leaves it gone.
        let desktop = Manifest::load(&dir).unwrap().desktop_shortcut.unwrap();
        fs::remove_file(&desktop).unwrap();
        (plan.desktop, plan.start_menu) = existing_shortcuts(&dir);
        assert_eq!(plan.desktop, ShortcutChoice::Keep);
        plan.version = "1.1.0".into();
        install(&fake, &zip_of(&[("luminaire.exe", "two")]), &plan, &|_| {}).unwrap();

        assert_eq!(
            fs::read_to_string(dir.join("luminaire.exe")).unwrap(),
            "two"
        );
        assert!(!dir.join("old").exists());
        assert!(!desktop.exists());
        assert!(dir.join("mine.txt").exists());
        let m = Manifest::load(&dir).unwrap();
        assert_eq!(m.version, "1.1.0");
        assert_eq!(m.files, ["luminaire.exe", "uninstall.exe"]);
        let leftovers = fs::read_dir(&dir).unwrap().flatten();
        assert!(leftovers
            .into_iter()
            .all(|e| !e.file_name().to_string_lossy().contains(".pl-")));
    }

    #[test]
    fn moving_removes_the_old_copy() {
        let tmp = TempDir::new();
        let (fake, mut plan) = setup(&tmp);
        let zip = zip_of(&[("luminaire.exe", "one")]);
        install(&fake, &zip, &plan, &|_| {}).unwrap();
        let first = plan.dir.clone();
        plan.dir = tmp.path().join("elsewhere");
        install(&fake, &zip, &plan, &|_| {}).unwrap();
        assert!(!first.exists());
        assert!(plan.dir.join("luminaire.exe").exists());
    }

    #[test]
    fn stops_when_the_disk_is_full() {
        let tmp = TempDir::new();
        let (mut fake, plan) = setup(&tmp);
        fake.free = Some(1024);
        let err = install(&fake, &zip_of(&[("luminaire.exe", "a")]), &plan, &|_| {}).unwrap_err();
        assert!(err.to_string().contains("disk space"));
        assert!(!plan.dir.exists());
    }

    #[test]
    fn failed_swap_keeps_the_old_version() {
        let tmp = TempDir::new();
        let mut stage = Stage::default();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        fs::write(&a, "old").unwrap();
        stage
            .write(a.clone(), &mut "new".as_bytes(), &mut |_| {})
            .unwrap();
        stage
            .write(b.clone(), &mut "new".as_bytes(), &mut |_| {})
            .unwrap();
        fs::remove_file(with_suffix(&b, ".pl-new")).unwrap();
        assert!(stage.commit().is_err());
        assert_eq!(fs::read_to_string(&a).unwrap(), "old");
        assert!(!b.exists());
    }
}
