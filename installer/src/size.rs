use std::fs;
use std::path::Path;

/// Total size of the files under `path`. Links are not followed.
pub fn dir_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        0
    } else if meta.is_dir() {
        let Ok(entries) = fs::read_dir(path) else {
            return 0;
        };
        entries.flatten().map(|e| dir_size(&e.path())).sum()
    } else {
        meta.len()
    }
}

pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes == 0 {
        return "0 MB".into();
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 999.5 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} KB", value.ceil())
    } else if value < 9.95 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// Deletes a folder tree. A link or junction is removed itself, and whatever
/// it points to is left alone.
pub fn remove_tree(path: &Path) -> std::io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if meta.file_type().is_symlink() {
        // Directory links on Windows need remove_dir.
        return fs::remove_file(path).or_else(|_| fs::remove_dir(path));
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            remove_tree(&entry?.path())?;
        }
        fs::remove_dir(path)
    } else {
        fs::remove_file(path).or_else(|e| {
            let mut perms = meta.permissions();
            if !perms.readonly() {
                return Err(e);
            }
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            fs::set_permissions(path, perms)?;
            fs::remove_file(path)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(human(0), "0 MB");
        assert_eq!(human(10), "1 KB");
        assert_eq!(human(5 * 1024 * 1024 + 300_000), "5.3 MB");
        assert_eq!(human(45 * 1024 * 1024), "45 MB");
        assert_eq!(human(12_400_000_000), "12 GB");
        assert_eq!(human(1000 * 1024 * 1024), "1.0 GB");
    }

    #[cfg(unix)]
    #[test]
    fn size_and_removal_skip_links() {
        let tmp = crate::testutil::TempDir::new();
        let (data, outside) = (tmp.path().join("data"), tmp.path().join("outside"));
        fs::create_dir_all(data.join("models")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(data.join("models/m"), [0u8; 100]).unwrap();
        fs::write(outside.join("precious"), [0u8; 5000]).unwrap();
        std::os::unix::fs::symlink(&outside, data.join("models/link")).unwrap();

        assert_eq!(dir_size(&data), 100);
        remove_tree(&data).unwrap();
        assert!(!data.exists());
        assert!(outside.join("precious").exists());
        assert_eq!(dir_size(&data), 0);
    }
}
