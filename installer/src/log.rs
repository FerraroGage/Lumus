use std::io::Write;
use std::path::PathBuf;

pub fn path() -> PathBuf {
    std::env::temp_dir().join("luminaire-setup.log")
}

pub fn line(text: impl AsRef<str>) {
    if cfg!(test) {
        return;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path());
    if let Ok(mut file) = file {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(file, "{secs} [{}] {}", std::process::id(), text.as_ref());
    }
}
