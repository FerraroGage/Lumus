use std::path::{Component, Path, PathBuf};

pub const APP_EXE: &str = "lumus.exe";
pub const UNINSTALL_EXE: &str = "uninstall.exe";
pub const MANIFEST_FILE: &str = "install.json";
pub const SHORTCUT_NAME: &str = "Lumus.lnk";

/// Turns an archive or manifest entry into a relative path that cannot leave
/// the folder it is joined to, or `None` if it is not safe on Windows.
pub fn safe_relative(name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    if name.is_empty() || name.starts_with('/') {
        return None;
    }
    let mut out = PathBuf::new();
    for part in name.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.ends_with('.') || part.ends_with(' ') {
            return None;
        }
        if part
            .chars()
            .any(|c| c.is_control() || "<>:\"|?*".contains(c))
        {
            return None;
        }
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.ends_with(|c: char| c.is_ascii_digit()));
        if device {
            return None;
        }
        out.push(part);
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn key(path: &Path) -> Vec<String> {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.split(['/', '\\'])
        .filter(|p| !p.is_empty() && *p != ".")
        .map(str::to_lowercase)
        .collect()
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    key(a) == key(b)
}

/// True when `path` is strictly below `dir`. Compares case-insensitively.
pub fn is_inside(path: &Path, dir: &Path) -> bool {
    let (p, d) = (key(path), key(dir));
    !d.is_empty() && p.len() > d.len() && p.starts_with(&d) && !p.iter().any(|c| c == "..")
}

pub fn check_install_dir(dir: &Path, data_dir: &Path) -> Result<(), &'static str> {
    if !dir.is_absolute() {
        return Err("Enter a full folder path.");
    }
    if dir.components().any(|c| c == Component::ParentDir) {
        return Err("The folder path cannot contain \"..\".");
    }
    if !dir.components().any(|c| matches!(c, Component::Normal(_))) {
        return Err("Choose a folder, not a whole drive.");
    }
    if same_path(dir, data_dir) || is_inside(dir, data_dir) || is_inside(data_dir, dir) {
        return Err("That folder holds your Lumus data. Choose a different one.");
    }
    Ok(())
}

/// A folder picked in the browse dialog gets its own subfolder unless it is
/// empty or already holds Lumus.
pub fn folder_for_pick(picked: &Path) -> PathBuf {
    let named = picked
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("Lumus"));
    let empty = std::fs::read_dir(picked)
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(true);
    if picked.join(MANIFEST_FILE).is_file() || (empty && picked.parent().is_some()) || named {
        picked.to_path_buf()
    } else {
        picked.join("Lumus")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_names() {
        assert_eq!(
            safe_relative("a/b.txt"),
            Some(PathBuf::from("a").join("b.txt"))
        );
        assert_eq!(safe_relative("a\\b"), Some(PathBuf::from("a").join("b")));
        for bad in [
            "",
            "..",
            "../x",
            "a/../../x",
            "a\\..\\x",
            "/etc/passwd",
            "\\\\srv\\share",
            "C:/x",
            "file:stream",
            "con",
            "a/NUL.txt",
            "COM1",
            "trail.",
            "trail ",
        ] {
            assert_eq!(safe_relative(bad), None, "{bad:?}");
        }
        assert!(safe_relative("console.dll").is_some());
    }

    #[test]
    fn inside() {
        let dir = Path::new(r"C:\Users\A\Programs\Lumus");
        assert!(is_inside(
            Path::new(r"c:\users\a\programs\lumus\lumus.exe"),
            dir
        ));
        assert!(is_inside(
            Path::new(r"\\?\C:\Users\A\Programs\Lumus\x\y.exe"),
            dir
        ));
        assert!(!is_inside(
            Path::new(r"C:\Users\A\Programs\Lumus2\lumus.exe"),
            dir
        ));
        assert!(!is_inside(dir, dir));
        assert!(!is_inside(
            Path::new(r"C:\Users\A\Programs\Lumus\..\evil.exe"),
            dir
        ));
    }

    #[test]
    fn install_dir_rules() {
        let root = Path::new(if cfg!(windows) { r"C:\" } else { "/" });
        let local = root.join("home/u/local");
        let data = &local.join("Lumus");
        assert!(check_install_dir(&local.join("Programs/Lumus"), data).is_ok());
        assert!(check_install_dir(data, data).is_err());
        assert!(check_install_dir(&data.join("app"), data).is_err());
        assert!(check_install_dir(&local, data).is_err());
        assert!(check_install_dir(Path::new("relative"), data).is_err());
        assert!(check_install_dir(root, data).is_err());
    }

    #[test]
    fn picked_folder() {
        let tmp = crate::testutil::TempDir::new();
        assert_eq!(folder_for_pick(tmp.path()), tmp.path());
        std::fs::write(tmp.path().join("notes.txt"), "x").unwrap();
        assert_eq!(folder_for_pick(tmp.path()), tmp.path().join("Lumus"));
    }
}
