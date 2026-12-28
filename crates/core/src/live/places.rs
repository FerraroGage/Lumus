//! Which files may be touched. Used by live mode, and by chats when the whole PC is open to them.

use anyhow::{bail, Context, Result};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Read,
    Change,
}

#[derive(Clone, Debug)]
pub struct Places {
    /// The user opened the whole PC. Otherwise only the projects folder.
    pub whole: bool,
    pub projects: PathBuf,
    /// Where Lumus keeps its settings and keys.
    pub data: PathBuf,
    pub home: PathBuf,
}

/// Folders and files that hold keys, passwords or sign-ins.
const SECRET: &[&str] = &[
    ".ssh", ".gnupg", ".aws", ".azure", ".kube", ".docker", ".password-store", "appdata", "application data", "wallet.dat", "secrets.bin",
    "logins.json", "key4.db", "login data", "id_rsa", "id_ed25519", "id_ecdsa", ".netrc", "_netrc", ".git-credentials", ".npmrc", ".pypirc", "ntuser.dat",
];
const SECRET_ENDS: &[&str] = &["pem", "key", "pfx", "p12", "kdbx", "kdb", "ppk", "jks", "keystore", "ovpn", "rdp"];
const SECRET_NAMES: &[&str] = &["password", "passwort", "passphrase", "recovery code", "recovery-code", "recovery_code", "seed phrase", "credentials", "secrets"];
/// Parts of Windows, wherever they are.
const SYSTEM: &[&str] = &[
    "windows", "program files", "program files (x86)", "programdata", "$recycle.bin", "system volume information", "recovery", "boot", "perflogs", "$windows.~bt",
];
/// Programs run what is in here by themselves.
const RUN_BY_THEMSELVES: &[&str] = &[".git", "windowspowershell", "powershell", "startup", ".vscode", ".husky"];
const SKIP: &[&str] = &["node_modules", "target", "__pycache__", ".venv", "venv", ".cache", ".gradle"];

/// The way Windows shows a path, without the marks for long ones.
fn shown(p: PathBuf) -> Result<PathBuf> {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(r) if r.starts_with("UNC") => bail!("Files on other computers are off limits"),
        Some(r) => Ok(PathBuf::from(r)),
        None => Ok(p),
    }
}

fn names(p: &Path) -> Vec<String> {
    p.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect()
}

fn inside(p: &Path, dir: &Path) -> bool {
    let (a, b) = (names(p), names(dir));
    let top = |p: &Path| p.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase());
    top(p) == top(dir) && a.starts_with(&b)
}

fn is_secret(p: &Path) -> bool {
    let n = names(p);
    let last = n.last().map(String::as_str).unwrap_or("");
    n.iter().any(|n| SECRET.contains(&n.as_str()))
        || last.starts_with(".env")
        || SECRET_NAMES.iter().any(|s| last.contains(s))
        || last.rsplit_once('.').is_some_and(|(_, e)| SECRET_ENDS.contains(&e))
}

impl Places {
    /// Turns what the model wrote into a real path, or refuses it.
    pub fn find(&self, text: &str, want: Want) -> Result<PathBuf> {
        let t = text.trim().trim_matches(['"', '\'']).trim();
        if t.is_empty() {
            bail!("a path is needed");
        }
        // Checked before Windows sees it: only asking for \\server\x already signs in there.
        let slashes = t.replace('/', "\\");
        if slashes.starts_with("\\\\") || t.contains(['\0', '\n', '\r', '*', '?', '<', '>', '|']) {
            bail!("this kind of path is not allowed");
        }
        let given = self.expand(t);
        let mut out = PathBuf::new();
        for c in given.components() {
            match c {
                Component::ParentDir => {
                    out.pop();
                }
                Component::CurDir => {}
                Component::Normal(s) => {
                    let s = s.to_string_lossy();
                    let stem = s.split('.').next().unwrap_or("").trim().to_lowercase();
                    let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
                        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.ends_with(|c: char| c.is_ascii_digit()));
                    // Colons reach hidden streams, and Windows drops dots and spaces at the end.
                    if s.contains(':') || s.ends_with(['.', ' ']) || device {
                        bail!("{s} is not a normal file name");
                    }
                    out.push(s.as_ref());
                }
                c => out.push(c.as_os_str()),
            }
        }
        if !out.is_absolute() {
            bail!("{t} is not a full path");
        }
        // Links and short names are followed first, so the rules look at the real place.
        let mut there = out.clone();
        let mut rest = vec![];
        while std::fs::symlink_metadata(&there).is_err() {
            rest.push(there.file_name().context("this place does not exist")?.to_os_string());
            if !there.pop() {
                bail!("this place does not exist");
            }
        }
        let mut real = shown(there.canonicalize().context("this place cannot be opened")?)?;
        for r in rest.iter().rev() {
            real.push(r);
        }
        self.check(&real, want)?;
        Ok(real)
    }

    fn expand(&self, t: &str) -> PathBuf {
        let clean = t.replace('\\', "/");
        let (first, rest) = clean.split_once('/').unwrap_or((&clean, ""));
        let known = match first.to_lowercase().as_str() {
            "~" | "%userprofile%" => Some(self.home.clone()),
            "desktop" => dirs::desktop_dir(),
            "documents" => dirs::document_dir(),
            "downloads" => dirs::download_dir(),
            "pictures" => dirs::picture_dir(),
            "music" => dirs::audio_dir(),
            "videos" => dirs::video_dir(),
            _ => None,
        };
        match known {
            Some(k) if self.whole => k.join(rest),
            _ if Path::new(t).is_absolute() => PathBuf::from(t),
            _ => self.projects.join(t),
        }
    }

    /// `p` has to be a real path already.
    pub fn check(&self, p: &Path, want: Want) -> Result<()> {
        let real = |d: &Path| d.canonicalize().map_err(anyhow::Error::from).and_then(shown).unwrap_or_else(|_| d.to_path_buf());
        if inside(p, &real(&self.data)) {
            bail!("the settings of Lumus are off limits");
        }
        if !self.whole && !inside(p, &real(&self.projects)) {
            bail!("only the projects folder is open. The user can open the rest in Settings, under Live, with the switch \"Whole PC\"");
        }
        if is_secret(p) {
            bail!("this may hold passwords, keys or sign-ins, so it is off limits");
        }
        if want == Want::Read {
            return Ok(());
        }
        let n = names(p);
        let home = real(&self.home);
        if n.is_empty() || SYSTEM.contains(&n[0].as_str()) || inside(&home, p) {
            bail!("this part of the PC cannot be changed");
        }
        if n.iter().any(|n| RUN_BY_THEMSELVES.contains(&n.as_str())) {
            bail!("programs run what is in this folder by themselves, so it cannot be changed");
        }
        if p.parent() == Some(home.as_path()) && (n.last().is_some_and(|l| l.starts_with('.')) || p.is_dir()) {
            bail!("the main folders of the user cannot be changed");
        }
        if [&self.projects].into_iter().any(|d| inside(&real(d), p)) {
            bail!("the main folders of the user cannot be changed");
        }
        Ok(())
    }

    fn starts(&self) -> Vec<PathBuf> {
        if !self.whole {
            return vec![self.projects.clone()];
        }
        let mut v = vec![self.home.clone(), self.projects.clone()];
        v.extend([dirs::desktop_dir(), dirs::document_dir(), dirs::download_dir()].into_iter().flatten());
        if cfg!(windows) {
            // Letters of drives that are not there are skipped by the walk.
            v.extend(('C'..='Z').map(|c| PathBuf::from(format!("{c}:\\"))));
        }
        v
    }

    /// Files and folders with all the words in their name, newest first.
    pub fn search(&self, name: &str, limit: Duration, cancel: &CancellationToken) -> Result<Vec<PathBuf>> {
        let want: Vec<String> = name.to_lowercase().split_whitespace().map(str::to_string).collect();
        if want.is_empty() {
            bail!("a name is needed");
        }
        let end = Instant::now() + limit;
        let mut seen = std::collections::HashSet::new();
        let mut hits: Vec<(std::time::SystemTime, PathBuf)> = vec![];
        for start in self.starts() {
            let walk = walkdir::WalkDir::new(&start).max_depth(12).into_iter().filter_entry(|e| {
                let n = e.file_name().to_string_lossy().to_lowercase();
                e.depth() == 0
                    || !(e.file_type().is_dir()
                        && (SKIP.contains(&n.as_str()) || SYSTEM.contains(&n.as_str()) || SECRET.contains(&n.as_str()) || n.starts_with('.')))
            });
            for e in walk.flatten() {
                if cancel.is_cancelled() {
                    bail!("stopped");
                }
                if Instant::now() > end || hits.len() >= 400 {
                    break;
                }
                let n = e.file_name().to_string_lossy().to_lowercase();
                if e.depth() == 0 || !want.iter().all(|w| n.contains(w)) || is_secret(e.path()) || inside(e.path(), &self.data) {
                    continue;
                }
                if seen.insert(e.path().to_path_buf()) {
                    let at = e.metadata().ok().and_then(|m| m.modified().ok()).unwrap_or(std::time::UNIX_EPOCH);
                    hits.push((at, e.path().to_path_buf()));
                }
            }
        }
        hits.sort_by(|a, b| b.0.cmp(&a.0));
        Ok(hits.into_iter().take(25).map(|h| h.1).collect())
    }

    pub fn list(&self, dir: &Path) -> Result<String> {
        let mut v: Vec<(bool, String, u64)> = std::fs::read_dir(dir)
            .with_context(|| format!("{} cannot be opened", dir.display()))?
            .flatten()
            .filter(|e| !is_secret(&e.path()))
            .map(|e| {
                let m = e.metadata().ok();
                (m.as_ref().is_some_and(|m| m.is_dir()), e.file_name().to_string_lossy().into_owned(), m.map_or(0, |m| m.len()))
            })
            .collect();
        v.sort_by_key(|e| (!e.0, e.1.to_lowercase()));
        let more = v.len().saturating_sub(150);
        let mut out = format!("{}\n", dir.display());
        for (folder, name, size) in v.into_iter().take(150) {
            out.push_str(&if folder { format!("{name}\\\n") } else { format!("{name} ({} KB)\n", size.div_ceil(1024)) });
        }
        if more > 0 {
            out.push_str(&format!("and {more} more\n"));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(whole: bool) -> (tempfile::TempDir, Places) {
        let t = tempfile::tempdir().unwrap();
        let top = shown(t.path().canonicalize().unwrap()).unwrap();
        // The real folder for this lies in AppData on Windows, which is off limits.
        let p = Places { whole, projects: top.join("home/work"), data: top.join("home/lumus-data"), home: top.join("home") };
        std::fs::create_dir_all(p.projects.join("notes")).unwrap();
        std::fs::create_dir_all(&p.data).unwrap();
        (t, p)
    }

    #[test]
    fn paths_that_are_tricks_are_refused() {
        let (_t, p) = places(true);
        for s in ["\\\\server\\share\\x", "//server/share", "\\\\?\\C:\\Windows", "\\\\.\\PhysicalDrive0", "", "a\nb", "notes/a.txt:hidden", "notes/a.txt.", "notes/con.txt", "notes/*"] {
            assert!(p.find(s, Want::Read).is_err(), "{s}");
        }
    }

    #[test]
    fn secrets_are_known_by_name() {
        for s in ["/h/.ssh/config", "/h/a/.env", "/h/a/.env.local", "/h/cert.pem", "/h/My Passwords.txt", "/h/AppData/Local/x", "/h/vault.kdbx", "/h/credentials.json"] {
            assert!(is_secret(Path::new(s)), "{s}");
        }
        for s in ["/h/budget.xlsx", "/h/environment.txt", "/h/keys.txt", "/h/passport photo.png"] {
            assert!(!is_secret(Path::new(s)), "{s}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_itself_is_never_changed() {
        let p = Places { whole: true, projects: "C:\\Users\\sam\\Documents\\Lumus".into(), data: "C:\\Users\\sam\\AppData\\Local\\Lumus".into(), home: "C:\\Users\\sam".into() };
        let ok = |s: &str, w| p.check(Path::new(s), w).is_ok();
        for s in ["C:\\Windows\\win.ini", "c:\\PROGRAM FILES\\x\\y", "C:\\ProgramData\\x", "C:\\", "C:\\Users", "C:\\Users\\sam", "C:\\Users\\sam\\.gitconfig", "D:\\$Recycle.Bin\\x",
            "C:\\Users\\sam\\Documents", "C:\\Users\\sam\\Documents\\WindowsPowerShell\\profile.ps1", "C:\\Users\\sam\\code\\.git\\hooks\\x", "C:\\Users\\sam\\Documents\\Lumus"] {
            assert!(!ok(s, Want::Change), "{s}");
        }
        for s in ["C:\\Users\\sam\\Documents\\plan.txt", "D:\\Games\\notes.txt", "C:\\Users\\sam\\todo.txt"] {
            assert!(ok(s, Want::Change), "{s}");
        }
        assert!(ok("C:\\Windows\\win.ini", Want::Read));
        assert!(!ok("C:\\Users\\sam\\AppData\\Roaming\\x", Want::Read));
        let small = Places { whole: false, ..p };
        assert!(small.check(Path::new("C:\\Users\\sam\\Documents\\Lumus\\a.txt"), Want::Change).is_ok());
        assert!(small.check(Path::new("C:\\Users\\sam\\Documents\\Lumus2\\a.txt"), Want::Read).is_err());
        assert!(small.check(Path::new("D:\\a.txt"), Want::Read).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_do_not_lead_out() {
        let (_t, p) = places(false);
        std::os::unix::fs::symlink("/etc", p.projects.join("out")).unwrap();
        assert!(p.find("out/passwd", Want::Read).is_err());
        assert!(p.find("../lumus-data/settings.json", Want::Read).is_err());
        assert!(p.find("notes/new.txt", Want::Change).is_ok());
    }
}
