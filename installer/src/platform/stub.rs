//! Stand-in for other systems, so the windows and file steps can run there.

use super::{Registration, Shortcut, System};
use anyhow::Result;
use std::path::{Path, PathBuf};

pub struct Native;

impl System for Native {
    fn local_app_data(&self) -> PathBuf {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let home = std::env::var_os("HOME").map(PathBuf::from);
                home.unwrap_or_else(std::env::temp_dir).join(".local/share")
            })
    }
    fn free_space(&self, _: &Path) -> Option<u64> {
        None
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
    fn shortcut_path(&self, _: Shortcut) -> Option<PathBuf> {
        None
    }
    fn create_shortcut(&self, _: &Path, _: &Path) -> Result<()> {
        Ok(())
    }
    fn registered_dir(&self) -> Option<PathBuf> {
        None
    }
    fn register(&self, _: &Registration) -> Result<()> {
        Ok(())
    }
    fn unregister(&self) -> Result<()> {
        Ok(())
    }
}

pub fn wait_for_pid(_: u32) {}

pub fn cleanup_after_exit(_: &[PathBuf], _: Option<&Path>) {}
