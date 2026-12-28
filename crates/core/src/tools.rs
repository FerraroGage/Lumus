//! File tools for the coding model. Everything stays inside the project folder.

use crate::paths::{write_atomic, Paths};
use crate::settings::Can;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};
use walkdir::WalkDir;

pub const SKIP: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    ".idea",
    ".vs",
];
const MAX_READ: usize = 48_000;

/// Offers only what the settings allow, so a model does not plan around a tool it cannot use.
pub fn specs(can: &Can) -> Value {
    let mut all = every();
    if let Some(a) = all.as_array_mut() {
        a.retain(|t| allowed(can, t["function"]["name"].as_str().unwrap_or("")));
    }
    all
}

pub fn allowed(can: &Can, tool: &str) -> bool {
    match tool {
        "write_file" | "edit_file" | "delete_file" | "make_sound" => can.edit_files,
        "make_image" => can.edit_files && can.draw,
        "run_command" => can.run_commands,
        _ => true,
    }
}

/// The one tool that the chat model has as well.
pub fn ask_spec() -> Value {
    json!({"type":"function","function":{"name":"ask_user","description":"Ask the user one to three questions and wait for the answers. Give each a few likely answers to pick from; the user can also write their own. Use it when you cannot do the job well without knowing, and when the user wants to be interviewed. Do not use it for things you can decide or find out yourself.","parameters":{"type":"object","properties":{"questions":{"type":"array","items":{"type":"object","properties":{"question":{"type":"string"},"options":{"type":"array","items":{"type":"string"},"description":"Two to four short answers"},"many":{"type":"boolean","description":"Several answers may be picked"}},"required":["question"]}}},"required":["questions"]}}})
}

fn every() -> Value {
    let f = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"type":"function","function":{"name":name,"description":desc,"parameters":{"type":"object","properties":props,"required":req}}});
    let path = json!({"type":"string","description":"Path relative to the project folder"});
    json!([
        f("list_files", "List the files in the project, or in one of its folders.", json!({"path": path}), &[]),
        f("read_file", "Read a text file. Long files come in pages; pass start_line to continue.", json!({"path": path, "start_line": {"type":"integer"}}), &["path"]),
        f("search_files", "Find lines that contain some text, in every file of the project.", json!({"text": {"type":"string"}}), &["text"]),
        f("write_file", "Create a file, or replace all of its contents.", json!({"path": path, "content": {"type":"string"}}), &["path", "content"]),
        f("edit_file", "Replace one exact piece of text in a file. old_text must appear exactly once.", json!({"path": path, "old_text": {"type":"string"}, "new_text": {"type":"string"}}), &["path", "old_text", "new_text"]),
        f("delete_file", "Delete one file.", json!({"path": path}), &["path"]),
        f("run_command", "Run a shell command in the project folder, for example to run tests. The user has to approve it. Do not start servers or programs that keep running.", json!({"command": {"type":"string"}}), &["command"]),
        f("make_image", "Draw a picture with the local image model and save it in the project as a PNG, for example game art.", json!({"path": {"type":"string","description":"Where to save it, ending in .png"}, "prompt": {"type":"string","description":"Detailed description of the picture"}, "width": {"type":"integer"}, "height": {"type":"integer"}}), &["path", "prompt"]),
        f("make_sound", "Make a short retro game sound and save it in the project as a WAV. Instant.", json!({"path": {"type":"string","description":"Where to save it, ending in .wav"}, "kind": {"type":"string","enum": crate::sounds::KINDS}}), &["path", "kind"]),
    ])
}

pub fn root(p: &Path) -> Result<PathBuf> {
    p.canonicalize()
        .with_context(|| format!("The project folder {} is missing", p.display()))
}

/// Turns a path from the model into a real one, or refuses it if it leaves the folder,
/// including through a link.
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf> {
    let outside = || anyhow::anyhow!("{rel} is outside the project folder");
    let rel_clean = rel.trim().replace('\\', "/");
    let p = Path::new(&rel_clean);
    let mut out = root.to_path_buf();
    let mut depth = 0i32;
    for c in p.components() {
        match c {
            Component::Normal(s) => {
                let name = s.to_string_lossy();
                // Colons reach alternate data streams and drives on Windows.
                if name.contains(':') {
                    return Err(outside());
                }
                out.push(s);
                depth += 1;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return Err(outside());
                }
                out.pop();
            }
            _ => return Err(outside()),
        }
    }
    let mut probe = out.as_path();
    while std::fs::symlink_metadata(probe).is_err() {
        probe = probe.parent().ok_or_else(outside)?;
    }
    if !probe
        .canonicalize()
        .map_err(|_| outside())?
        .starts_with(root)
    {
        return Err(outside());
    }
    Ok(out)
}

/// Git runs hooks and config from here, so a write would be a way around command approval.
pub fn resolve_write(root: &Path, rel: &str) -> Result<PathBuf> {
    let p = resolve(root, rel)?;
    if p == root {
        bail!("a file name is needed");
    }
    if p.strip_prefix(root)?
        .components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))
    {
        bail!("files inside .git cannot be changed");
    }
    if p.is_dir() {
        bail!("{rel} is a folder");
    }
    Ok(p)
}

pub fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn walk(root: &Path, dir: &Path) -> impl Iterator<Item = walkdir::DirEntry> {
    let root = root.to_path_buf();
    WalkDir::new(dir)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(move |e| {
            e.path() == root
                || !(e.file_type().is_dir()
                    && SKIP.contains(&e.file_name().to_string_lossy().as_ref()))
        })
        .flatten()
}

pub fn list(root: &Path, path: &str) -> Result<String> {
    let dir = resolve(root, path)?;
    if !dir.is_dir() {
        bail!("{path} is not a folder");
    }
    let mut out = String::new();
    let mut n = 0;
    for e in walk(root, &dir).filter(|e| e.file_type().is_file()) {
        n += 1;
        if n > 400 {
            out.push_str("... more files not shown; list a folder to see them\n");
            break;
        }
        let size = e.metadata().map(|m| m.len()).unwrap_or(0);
        out.push_str(&format!("{} ({size} bytes)\n", rel(root, e.path())));
    }
    if out.is_empty() {
        out = "The folder is empty.".into();
    }
    Ok(out)
}

fn read_text(p: &Path) -> Result<String> {
    let len = std::fs::metadata(p)
        .context("The file does not exist")?
        .len();
    if len > 10_000_000 {
        bail!("The file is too big to read ({} MB)", len / 1_000_000);
    }
    let b = std::fs::read(p)?;
    if b.iter().take(8000).any(|c| *c == 0) {
        bail!("This is not a text file");
    }
    Ok(String::from_utf8_lossy(&b).into_owned())
}

pub fn read(root: &Path, path: &str, start: usize) -> Result<String> {
    let t = read_text(&resolve(root, path)?)?;
    let start = start.max(1);
    let mut out = String::new();
    let total = t.lines().count();
    for (i, l) in t.lines().enumerate().skip(start - 1) {
        if out.len() + l.len() > MAX_READ {
            if out.is_empty() {
                out.push_str(&l.chars().take(MAX_READ / 4).collect::<String>());
            }
            out.push_str(&format!(
                "\n[stopped at line {i} of {total}; read again with start_line {}]",
                i + 1
            ));
            break;
        }
        out.push_str(l);
        out.push('\n');
    }
    Ok(if out.is_empty() {
        "(empty)".into()
    } else {
        out
    })
}

pub fn search(root: &Path, text: &str) -> Result<String> {
    if text.trim().is_empty() {
        bail!("nothing to search for");
    }
    let q = text.to_lowercase();
    let mut out = String::new();
    let mut hits = 0;
    for e in walk(root, root)
        .filter(|e| e.file_type().is_file() && e.metadata().is_ok_and(|m| m.len() < 2_000_000))
    {
        let Ok(t) = read_text(e.path()) else { continue };
        for (i, l) in t
            .lines()
            .enumerate()
            .filter(|(_, l)| l.to_lowercase().contains(&q))
        {
            out.push_str(&format!(
                "{}:{}: {}\n",
                rel(root, e.path()),
                i + 1,
                l.trim().chars().take(200).collect::<String>()
            ));
            hits += 1;
            if hits >= 100 {
                out.push_str("... more matches not shown\n");
                return Ok(out);
            }
        }
    }
    Ok(if out.is_empty() {
        "No matches.".into()
    } else {
        out
    })
}

pub struct Change {
    pub path: PathBuf,
    pub rel: String,
    /// None deletes the file.
    pub after: Option<Vec<u8>>,
    pub diff: String,
    pub added: usize,
    pub removed: usize,
}

pub fn diff(before: &str, after: &str) -> String {
    similar::TextDiff::from_lines(before, after)
        .unified_diff()
        .context_radius(3)
        .to_string()
}

fn change(root: &Path, path: PathBuf, before: &str, after: Option<String>) -> Change {
    let r = rel(root, &path);
    let new = after.as_deref().unwrap_or("");
    let d = similar::TextDiff::from_lines(before, new);
    let (mut added, mut removed) = (0, 0);
    for c in d.iter_all_changes() {
        match c.tag() {
            similar::ChangeTag::Insert => added += 1,
            similar::ChangeTag::Delete => removed += 1,
            _ => {}
        }
    }
    let diff = d.unified_diff().context_radius(3).to_string();
    Change {
        path,
        rel: r,
        after: after.map(String::into_bytes),
        diff,
        added,
        removed,
    }
}

pub fn plan_write(root: &Path, path: &str, content: &str) -> Result<Change> {
    let p = resolve_write(root, path)?;
    let before = if p.is_file() {
        read_text(&p).unwrap_or_default()
    } else {
        String::new()
    };
    let content = if before.contains("\r\n") && !content.contains("\r\n") {
        content.replace('\n', "\r\n")
    } else {
        content.to_string()
    };
    Ok(change(root, p, &before, Some(content)))
}

pub fn plan_edit(root: &Path, path: &str, old: &str, new: &str) -> Result<Change> {
    let p = resolve_write(root, path)?;
    let before = read_text(&p)?;
    let crlf = before.contains("\r\n");
    let (b, o, n) = (
        before.replace("\r\n", "\n"),
        old.replace("\r\n", "\n"),
        new.replace("\r\n", "\n"),
    );
    if o.is_empty() {
        bail!("old_text is empty. Use write_file to create a file.");
    }
    match b.matches(&o).count() {
        1 => {}
        0 => bail!(
            "old_text was not found in {path}. Read the file again and copy the text exactly."
        ),
        n => bail!("old_text appears {n} times in {path}. Include more of the lines around it."),
    }
    let mut a = b.replacen(&o, &n, 1);
    if crlf {
        a = a.replace('\n', "\r\n");
    }
    Ok(change(root, p, &before, Some(a)))
}

pub fn plan_delete(root: &Path, path: &str) -> Result<Change> {
    let p = resolve_write(root, path)?;
    if !p.is_file() {
        bail!("{path} does not exist");
    }
    let before = read_text(&p).unwrap_or_default();
    Ok(change(root, p, &before, None))
}

#[derive(Serialize, Deserialize, Default)]
struct Manifest {
    root: PathBuf,
    files: Vec<Saved>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    rel: String,
    /// Name of the copy, or None when the file did not exist before.
    copy: Option<String>,
}

/// Keeps the original of each file the first time a turn touches it.
pub fn backup(paths: &Paths, turn: &str, root: &Path, path: &Path) -> Result<()> {
    crate::store::valid_id(turn)?;
    let dir = paths.backups().join(turn);
    std::fs::create_dir_all(&dir)?;
    let mf = dir.join("manifest.json");
    let mut m: Manifest = std::fs::read(&mf)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    m.root = root.to_path_buf();
    let r = rel(root, path);
    if m.files.iter().any(|f| f.rel == r) {
        return Ok(());
    }
    let copy = if path.is_file() {
        let name = format!("{}.bak", m.files.len());
        std::fs::copy(path, dir.join(&name))?;
        Some(name)
    } else {
        None
    };
    m.files.push(Saved { rel: r, copy });
    write_atomic(&mf, &serde_json::to_vec(&m)?)?;
    Ok(())
}

pub fn apply(paths: &Paths, turn: &str, root: &Path, c: &Change) -> Result<()> {
    // Checked again here because the user may have taken minutes to approve.
    let p = resolve_write(root, &c.rel)?;
    backup(paths, turn, root, &p)?;
    match &c.after {
        Some(b) => {
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d)?;
            }
            std::fs::write(&p, b).with_context(|| format!("Could not write {}", c.rel))?;
        }
        None => std::fs::remove_file(&p)?,
    }
    Ok(())
}

pub fn undo(paths: &Paths, turn: &str) -> Result<usize> {
    crate::store::valid_id(turn)?;
    let dir = paths.backups().join(turn);
    let m: Manifest = serde_json::from_slice(
        &std::fs::read(dir.join("manifest.json"))
            .context("There is nothing to undo for this message")?,
    )?;
    let root = root(&m.root)?;
    for f in m.files.iter().rev() {
        let p = resolve_write(&root, &f.rel)?;
        match &f.copy {
            Some(c) => {
                if let Some(d) = p.parent() {
                    std::fs::create_dir_all(d)?;
                }
                std::fs::copy(dir.join(c), &p)?;
            }
            None if p.is_file() => std::fs::remove_file(&p)?,
            None => {}
        }
    }
    Ok(m.files.len())
}

/// Cuts the middle out: the start says what ran, the end says how it went.
pub fn shorten(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let (mut a, mut b) = (max / 3, s.len() - max * 2 / 3);
    while !s.is_char_boundary(a) {
        a -= 1;
    }
    while !s.is_char_boundary(b) {
        b += 1;
    }
    format!(
        "{}\n[... {} characters left out ...]\n{}",
        &s[..a],
        b - a,
        &s[b..]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, PathBuf, Paths) {
        let t = tempfile::tempdir().unwrap();
        let r = t.path().join("proj");
        std::fs::create_dir(&r).unwrap();
        let p = Paths::new(t.path().join("data")).unwrap();
        (t, r.canonicalize().unwrap(), p)
    }

    #[test]
    fn stays_inside_the_folder() {
        let (t, r, _) = setup();
        std::fs::write(t.path().join("secret.txt"), "x").unwrap();
        for bad in [
            "../secret.txt",
            "a/../../secret.txt",
            "/etc/passwd",
            "..\\secret.txt",
            "C:\\Windows\\x",
            "a.txt:hidden",
        ] {
            assert!(resolve(&r, bad).is_err(), "{bad}");
        }
        assert!(resolve(&r, "a/../b/c.txt").is_ok());
        assert!(resolve_write(&r, ".git/hooks/pre-commit").is_err());
        assert!(resolve_write(&r, "sub/.GIT/config").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(t.path(), r.join("link")).unwrap();
            assert!(resolve(&r, "link/secret.txt").is_err());
            assert!(resolve(&r, "link/new.txt").is_err());
            std::os::unix::fs::symlink(t.path().join("gone"), r.join("dangling")).unwrap();
            assert!(resolve(&r, "dangling").is_err());
        }
    }

    #[test]
    fn edit_needs_one_match_and_keeps_line_endings() {
        let (_t, r, _) = setup();
        std::fs::write(r.join("a.txt"), "one\r\ntwo\r\none\r\n").unwrap();
        assert!(plan_edit(&r, "a.txt", "one", "1").is_err());
        assert!(plan_edit(&r, "a.txt", "three", "3").is_err());
        let c = plan_edit(&r, "a.txt", "two\none", "2\n1").unwrap();
        assert_eq!(c.after.unwrap(), b"one\r\n2\r\n1\r\n");
        assert_eq!((c.added, c.removed), (2, 2));
    }

    #[test]
    fn undo_puts_everything_back() {
        let (_t, r, p) = setup();
        std::fs::write(r.join("keep.txt"), "original").unwrap();
        std::fs::write(r.join("gone.txt"), "bye").unwrap();
        for c in [
            plan_write(&r, "keep.txt", "first").unwrap(),
            plan_write(&r, "new/file.txt", "hi").unwrap(),
            plan_delete(&r, "gone.txt").unwrap(),
        ] {
            apply(&p, "turn1", &r, &c).unwrap();
        }
        apply(
            &p,
            "turn1",
            &r,
            &plan_write(&r, "keep.txt", "second").unwrap(),
        )
        .unwrap();
        assert_eq!(undo(&p, "turn1").unwrap(), 3);
        assert_eq!(
            std::fs::read_to_string(r.join("keep.txt")).unwrap(),
            "original"
        );
        assert_eq!(std::fs::read_to_string(r.join("gone.txt")).unwrap(), "bye");
        assert!(!r.join("new/file.txt").exists());
    }

    #[test]
    fn shorten_respects_characters() {
        let s = "é".repeat(5000);
        assert!(shorten(&s, 1000).len() < 1200);
    }
}
