//! Tokens for connectors. They live in one file that only this Windows user can decrypt,
//! apart from the settings, which people copy and share.

use crate::paths::write_atomic;
use anyhow::{Context, Result};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub struct Vault {
    file: PathBuf,
    all: Mutex<BTreeMap<String, String>>,
}

impl Vault {
    pub fn open(file: PathBuf) -> Self {
        let all = match std::fs::read(&file) {
            Ok(b) => unlock(&b)
                .and_then(|b| Ok(serde_json::from_slice(&b)?))
                .unwrap_or_else(|e| {
                    tracing::warn!("saved sign-ins could not be read: {e:#}");
                    BTreeMap::new()
                }),
            Err(_) => BTreeMap::new(),
        };
        Self {
            file,
            all: Mutex::new(all),
        }
    }

    pub fn get(&self, id: &str) -> Option<String> {
        self.all.lock().get(id).cloned()
    }

    pub fn set(&self, id: &str, value: Option<&str>) -> Result<()> {
        let mut all = self.all.lock();
        match value {
            Some(v) => all.insert(id.into(), v.into()),
            None => all.remove(id),
        };
        let b = lock(&serde_json::to_vec(&*all)?)?;
        write_atomic(&self.file, &b).context("The sign-in could not be saved")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.file, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }
}

#[cfg(windows)]
fn blob<R>(
    data: &[u8],
    f: impl Fn(
        *const windows::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB,
        *mut windows::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB,
    ) -> windows::core::Result<R>,
) -> Result<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB;
    let from = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut to = CRYPT_INTEGER_BLOB::default();
    f(&from, &mut to)?;
    // Windows allocated the result and expects it back.
    unsafe {
        let v = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(to.pbData.cast())));
        Ok(v)
    }
}

#[cfg(windows)]
fn lock(b: &[u8]) -> Result<Vec<u8>> {
    use windows::Win32::Security::Cryptography::{CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN};
    blob(b, |from, to| unsafe {
        CryptProtectData(from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, to)
    })
}

#[cfg(windows)]
fn unlock(b: &[u8]) -> Result<Vec<u8>> {
    use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN};
    blob(b, |from, to| unsafe {
        CryptUnprotectData(from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, to)
    })
}

/// Elsewhere the file is readable by its owner only.
#[cfg(not(windows))]
fn lock(b: &[u8]) -> Result<Vec<u8>> {
    Ok(b.to_vec())
}

#[cfg(not(windows))]
fn unlock(b: &[u8]) -> Result<Vec<u8>> {
    Ok(b.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_and_forgets_secrets() {
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("secrets.bin");
        Vault::open(f.clone())
            .set("github", Some("token-1234"))
            .unwrap();
        if cfg!(windows) {
            let raw = std::fs::read(&f).unwrap();
            assert!(!String::from_utf8_lossy(&raw).contains("token-1234"));
        }
        let v = Vault::open(f.clone());
        assert_eq!(v.get("github").as_deref(), Some("token-1234"));
        v.set("github", None).unwrap();
        assert_eq!(Vault::open(f).get("github"), None);
    }

    #[test]
    fn a_damaged_vault_is_empty_not_fatal() {
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("secrets.bin");
        std::fs::write(&f, [1, 2, 3]).unwrap();
        let v = Vault::open(f);
        assert_eq!(v.get("github"), None);
        v.set("github", Some("x")).unwrap();
        assert_eq!(v.get("github").as_deref(), Some("x"));
    }
}
