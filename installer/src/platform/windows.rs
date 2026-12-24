use super::{Registration, Shortcut, System};
use crate::paths::{is_inside, APP_EXE, SHORTCUT_NAME, UNINSTALL_EXE};
use anyhow::{anyhow, bail, Context, Result};
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use windows::core::{Interface, BOOL, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::Security::WinTrust::*;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::Urlmon::URLDownloadToFileW;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use winreg::enums::*;
use winreg::RegKey;

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Luminaire";
const WEBVIEW2_CLIENT: &str =
    r"Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
const WEBVIEW2_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Native;

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0 as *const _));
        Some(path)
    }
}

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn image_path(process: HANDLE) -> Option<PathBuf> {
    let mut buf = vec![0u16; 32_768];
    let mut len = buf.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
    }
    Some(PathBuf::from(OsString::from_wide(&buf[..len as usize])))
}

/// Handles to every other process whose program file is inside `dir`.
fn processes_in(dir: &Path) -> Vec<(u32, Owned)> {
    let mut pids = vec![0u32; 8192];
    let mut bytes = 0u32;
    let listed = unsafe {
        windows::Win32::System::ProcessStatus::EnumProcesses(
            pids.as_mut_ptr(),
            (pids.len() * 4) as u32,
            &mut bytes,
        )
    };
    if listed.is_err() {
        return Vec::new();
    }
    pids.truncate(bytes as usize / 4);

    let dir = long_form(dir);
    let me = std::process::id();
    pids.into_iter()
        .filter(|&pid| pid != 0 && pid != me)
        .filter_map(|pid| {
            let access =
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
            let handle = Owned(unsafe { OpenProcess(access, false, pid) }.ok()?);
            let image = long_form(&image_path(handle.0)?);
            // A silent uninstall waits in uninstall.exe while its copy works.
            let ours = image
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(UNINSTALL_EXE));
            (!ours && is_inside(&image, &dir)).then_some((pid, handle))
        })
        .collect()
}

fn long_form(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

unsafe extern "system" fn close_window(window: HWND, param: LPARAM) -> BOOL {
    let pids = &*(param.0 as *const Vec<u32>);
    let mut pid = 0u32;
    GetWindowThreadProcessId(window, Some(&mut pid));
    if pids.contains(&pid) {
        let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    true.into()
}

impl System for Native {
    fn local_app_data(&self) -> PathBuf {
        known_folder(&FOLDERID_LocalAppData)
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
            .unwrap_or_else(std::env::temp_dir)
    }

    fn free_space(&self, dir: &Path) -> Option<u64> {
        let existing = dir.ancestors().find(|p| p.is_dir())?;
        let mut free = 0u64;
        unsafe {
            GetDiskFreeSpaceExW(PCWSTR(wide(existing).as_ptr()), Some(&mut free), None, None)
                .ok()?;
        }
        Some(free)
    }

    fn lock(&self) -> Result<Box<dyn std::any::Any>> {
        let name = wide(r"Local\LuminaireSetup");
        let mutex = Owned(unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }?);
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            bail!("Another copy of Luminaire setup is already working. Wait for it to finish.");
        }
        Ok(Box::new(mutex))
    }

    fn close_app(&self, dir: &Path) -> Result<()> {
        let running = processes_in(dir);
        if running.is_empty() {
            return Ok(());
        }
        let pids: Vec<u32> = running.iter().map(|(pid, _)| *pid).collect();
        crate::log::line(format!("asking {} process(es) to close", pids.len()));
        unsafe {
            let _ = EnumWindows(Some(close_window), LPARAM(&pids as *const _ as isize));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        for (_, process) in &running {
            let left = deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u32;
            unsafe {
                if WaitForSingleObject(process.0, left) != WAIT_OBJECT_0 {
                    let _ = TerminateProcess(process.0, 1);
                    if WaitForSingleObject(process.0, 5000) != WAIT_OBJECT_0 {
                        bail!("Luminaire is still running. Close it and try again.");
                    }
                }
            }
        }
        Ok(())
    }

    fn has_webview2(&self) -> bool {
        let places = [
            (
                HKEY_LOCAL_MACHINE,
                format!(r"SOFTWARE\WOW6432Node\{WEBVIEW2_CLIENT}"),
            ),
            (HKEY_CURRENT_USER, format!(r"Software\{WEBVIEW2_CLIENT}")),
        ];
        places.iter().any(|(hive, key)| {
            RegKey::predef(*hive)
                .open_subkey(key)
                .and_then(|k| k.get_value::<String, _>("pv"))
                .is_ok_and(|v| !v.is_empty() && v != "0.0.0.0")
        })
    }

    fn install_webview2(&self, step: &dyn Fn(&str)) -> Result<()> {
        // A folder of its own, so the installer cannot pick up a planted DLL.
        let folder =
            std::env::temp_dir().join(format!("luminaire-webview2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir(&folder).context("Could not create a temporary folder.")?;
        let result = download_and_run(&folder, step);
        let _ = std::fs::remove_dir_all(&folder);
        result?;
        if !self.has_webview2() {
            bail!("Microsoft WebView2 did not install. Install it from microsoft.com, then try again.");
        }
        Ok(())
    }

    fn shortcut_path(&self, which: Shortcut) -> Option<PathBuf> {
        let folder = match which {
            Shortcut::Desktop => known_folder(&FOLDERID_Desktop),
            Shortcut::StartMenu => known_folder(&FOLDERID_Programs),
        };
        folder.map(|f| f.join(SHORTCUT_NAME))
    }

    fn create_shortcut(&self, link: &Path, target: &Path) -> Result<()> {
        unsafe {
            let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let result = (|| -> windows::core::Result<()> {
                let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                shell.SetPath(PCWSTR(wide(target).as_ptr()))?;
                if let Some(dir) = target.parent() {
                    shell.SetWorkingDirectory(PCWSTR(wide(dir).as_ptr()))?;
                }
                shell.SetDescription(PCWSTR(wide("Luminaire").as_ptr()))?;
                let file: IPersistFile = shell.cast()?;
                file.Save(PCWSTR(wide(link).as_ptr()), true)
            })();
            if started.is_ok() {
                CoUninitialize();
            }
            result.context("Could not create a shortcut.")
        }
    }

    fn registered_dir(&self) -> Option<PathBuf> {
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(UNINSTALL_KEY)
            .ok()?;
        let dir: OsString = key.get_value("InstallLocation").ok()?;
        (!dir.is_empty()).then(|| dir.into())
    }

    fn register(&self, entry: &Registration) -> Result<()> {
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(UNINSTALL_KEY)
            .context("Could not add Luminaire to Windows settings.")?;
        let quoted = |parts: &str| {
            let mut s = OsString::from("\"");
            s.push(entry.dir.join(UNINSTALL_EXE));
            s.push("\" ");
            s.push(parts);
            s
        };
        let mut icon = entry.dir.join(APP_EXE).into_os_string();
        icon.push(",0");

        key.set_value("DisplayName", &"Luminaire")?;
        key.set_value("DisplayVersion", &entry.version)?;
        key.set_value("DisplayIcon", &icon)?;
        key.set_value("Publisher", &"FerraroGage")?;
        key.set_value("InstallLocation", &entry.dir.as_os_str())?;
        key.set_value("UninstallString", &quoted("--uninstall"))?;
        key.set_value("QuietUninstallString", &quoted("--uninstall --silent"))?;
        key.set_value("URLInfoAbout", &"https://github.com/FerraroGage/luminaire")?;
        key.set_value("EstimatedSize", &entry.size_kb)?;
        key.set_value("NoModify", &1u32)?;
        key.set_value("NoRepair", &1u32)?;
        Ok(())
    }

    fn unregister(&self) -> Result<()> {
        match RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(UNINSTALL_KEY) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).context("Could not remove Luminaire from Windows settings.")
            }
            _ => Ok(()),
        }
    }
}

fn download_and_run(folder: &Path, step: &dyn Fn(&str)) -> Result<()> {
    let file = folder.join("MicrosoftEdgeWebview2Setup.exe");
    step("Downloading Microsoft WebView2");
    unsafe {
        URLDownloadToFileW(None, PCWSTR(wide(WEBVIEW2_URL).as_ptr()), PCWSTR(wide(&file).as_ptr()), 0, None)
    }
    .map_err(|e| {
        crate::log::line(format!("WebView2 download: {e}"));
        anyhow!("Luminaire needs Microsoft WebView2, and it could not be downloaded. Check your internet connection and try again.")
    })?;

    // Kept open without write sharing so the file cannot change between the
    // signature check and the launch.
    const FILE_SHARE_READ: u32 = 1;
    let _hold = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&file)
        .context("Could not open the WebView2 installer.")?;
    verify_microsoft_signature(&file)?;

    step("Installing Microsoft WebView2");
    let status = Command::new(&file)
        .args(["/silent", "/install"])
        .current_dir(folder)
        .status()
        .context("Could not start the Microsoft WebView2 installer.")?;
    crate::log::line(format!("WebView2 installer: {status}"));
    Ok(())
}

fn verify_microsoft_signature(file: &Path) -> Result<()> {
    let path = wide(file);
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(path.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        dwStateAction: WTD_STATEACTION_VERIFY,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let mut check = |data: &mut WINTRUST_DATA| unsafe {
        WinVerifyTrust(
            HWND::default(),
            &mut action,
            std::ptr::from_mut(data).cast(),
        )
    };
    let trusted = check(&mut data) == 0;
    let organization = trusted
        .then(|| signer_organization(data.hWVTStateData))
        .flatten();
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    check(&mut data);

    if organization.as_deref() != Some("Microsoft Corporation") {
        bail!("The downloaded WebView2 installer is not signed by Microsoft, so it was not run.");
    }
    Ok(())
}

fn signer_organization(state: HANDLE) -> Option<String> {
    unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() {
            return None;
        }
        let cert = WTHelperGetProvCertFromChain(signer, 0);
        if cert.is_null() || (*cert).pCert.is_null() {
            return None;
        }
        let mut name = [0u16; 256];
        let len = CertGetNameStringW(
            (*cert).pCert,
            CERT_NAME_ATTR_TYPE,
            0,
            Some(szOID_ORGANIZATION_NAME.0 as *const core::ffi::c_void),
            Some(&mut name),
        );
        (len > 1).then(|| String::from_utf16_lossy(&name[..len as usize - 1]))
    }
}

pub fn wait_for_pid(pid: u32) {
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let handle = Owned(handle);
            WaitForSingleObject(handle.0, 10_000);
        }
    }
}

/// Deletes files that are still in use now, a moment after this process exits.
/// `folder` is removed only if that leaves it empty.
pub fn cleanup_after_exit(files: &[PathBuf], folder: Option<&Path>) {
    let mut script = String::from("ping -n 4 127.0.0.1 >nul");
    for file in files {
        script.push_str(&format!(" & del /f /q \"{}\"", file.display()));
    }
    if let Some(folder) = folder {
        script.push_str(&format!(" & rmdir \"{}\"", folder.display()));
    }
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let spawned = Command::new(Path::new(&system).join(r"System32\cmd.exe"))
        .raw_arg(format!("/d /v:off /s /c \"{script}\""))
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    if let Err(e) = spawned {
        crate::log::line(format!("cleanup: {e}"));
    }
}
