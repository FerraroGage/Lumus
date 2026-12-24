use anyhow::Result;
use std::path::{Path, PathBuf};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::{cleanup_after_exit, wait_for_pid, Native};

#[cfg(not(windows))]
mod stub;
#[cfg(not(windows))]
pub use stub::{cleanup_after_exit, wait_for_pid, Native};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shortcut {
    Desktop,
    StartMenu,
}

pub struct Registration<'a> {
    pub dir: &'a Path,
    pub version: &'a str,
    pub size_kb: u32,
}

/// Everything setup asks of the operating system, so the install and uninstall
/// steps can be tested without it.
pub trait System {
    fn local_app_data(&self) -> PathBuf;
    fn free_space(&self, dir: &Path) -> Option<u64>;
    /// Held for as long as files are being changed.
    fn lock(&self) -> Result<Box<dyn std::any::Any>>;
    fn close_app(&self, dir: &Path) -> Result<()>;
    fn has_webview2(&self) -> bool;
    fn install_webview2(&self, step: &dyn Fn(&str)) -> Result<()>;
    fn shortcut_path(&self, which: Shortcut) -> Option<PathBuf>;
    fn create_shortcut(&self, link: &Path, target: &Path) -> Result<()>;
    fn registered_dir(&self) -> Option<PathBuf>;
    fn register(&self, entry: &Registration) -> Result<()>;
    fn unregister(&self) -> Result<()>;

    fn data_dir(&self) -> PathBuf {
        self.local_app_data().join("Luminaire")
    }

    fn default_dir(&self) -> PathBuf {
        self.local_app_data().join("Programs").join("Luminaire")
    }
}
