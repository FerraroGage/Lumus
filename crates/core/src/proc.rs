//! Child process helpers: no console flashes on Windows, and nothing left running
//! if the app is killed.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command as StdCommand;
use std::sync::OnceLock;
use tokio::process::{Child, Command};

pub fn hide_window_std(_cmd: &mut StdCommand) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        _cmd.creation_flags(0x0800_0000);
    }
}

pub fn prepare(cmd: &mut Command) {
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    #[cfg(unix)]
    {
        cmd.process_group(0);
        #[cfg(target_os = "linux")]
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
    }
}

/// Kills the child and everything it started.
pub async fn kill_tree(child: &mut Child) {
    if let Some(pid) = child.id() {
        #[cfg(unix)]
        unsafe {
            libc::kill(-(pid as i32), libc::SIGKILL);
        }
        #[cfg(windows)]
        {
            let mut c = Command::new("taskkill");
            c.args(["/PID", &pid.to_string(), "/T", "/F"])
                .creation_flags(0x0800_0000);
            let _ = c.output().await;
        }
    }
    let _ = child.kill().await;
}

/// Puts this process in a job that Windows tears down with it, so engines die
/// even when the app crashes.
#[cfg(windows)]
pub fn bind_children_to_self() {
    use windows::Win32::System::JobObjects::*;
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let Ok(job) = CreateJobObjectW(None, None) else {
            return;
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
        let _ = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of_val(&info) as u32,
        );
        let _ = AssignProcessToJobObject(job, GetCurrentProcess());
        // The handle is kept open on purpose: closing it would end this process.
    }
}

#[cfg(not(windows))]
pub fn bind_children_to_self() {}

/// Starts a program that should outlive the app (terminals, the updater).
pub fn spawn_detached(cmd: &mut StdCommand) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        cmd.creation_flags(CREATE_NEW_CONSOLE | CREATE_BREAKAWAY_FROM_JOB);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let child = cmd.spawn();
    // A program that runs this one may not let anything leave its group.
    #[cfg(windows)]
    let child = child.or_else(|e| {
        use std::os::windows::process::CommandExt;
        match e.kind() {
            std::io::ErrorKind::PermissionDenied => cmd.creation_flags(0x10).spawn(),
            _ => Err(e),
        }
    });
    let mut child = child?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// First argument that makes this program start another one out of sight.
pub const UNSEEN: &str = "--unseen";
static HELPER: OnceLock<PathBuf> = OnceLock::new();

/// Names the program that hands `UNSEEN` on to `unseen_main`. Without one, or on other
/// systems, everything is started the normal way.
pub fn allow_unseen(helper: PathBuf) {
    let _ = HELPER.set(helper);
}

/// The program named above, for other work that needs a second copy of it.
pub fn helper() -> Option<&'static std::path::Path> {
    HELPER.get().map(PathBuf::as_path)
}

/// A command for `program`. When it should stay out of sight, its windows open on a second
/// desktop that Windows keeps in the background. Starting programs there needs more than the
/// standard library offers, so this program starts itself and passes everything on.
pub fn command(program: impl AsRef<OsStr>, unseen: bool) -> Command {
    match HELPER.get().filter(|_| unseen && cfg!(windows)) {
        Some(h) => {
            let mut c = Command::new(h);
            c.arg(UNSEEN).arg(program);
            c
        }
        None => Command::new(program),
    }
}

/// The program that `command` starts. Ends with the exit code of what it ran.
#[cfg(windows)]
pub fn unseen_main() -> ! {
    use windows::core::{w, PWSTR};
    use windows::Win32::Foundation::{GENERIC_ALL, HANDLE};
    use windows::Win32::System::Console::*;
    use windows::Win32::System::Environment::GetCommandLineW;
    use windows::Win32::System::JobObjects::*;
    use windows::Win32::System::StationsAndDesktops::{CreateDesktopW, DESKTOP_CONTROL_FLAGS};
    use windows::Win32::System::Threading::*;
    unsafe {
        let line = String::from_utf16_lossy(GetCommandLineW().as_wide());
        let Some((_, rest)) = line.split_once(UNSEEN) else {
            std::process::exit(2)
        };
        // Handed on as it is, so the quotes stay the way they were.
        let mut rest: Vec<u16> = rest.trim_start().encode_utf16().chain([0]).collect();
        // Opens the one that is there already. It goes away with its last program.
        let desktop = CreateDesktopW(
            w!("LumusUnseen"),
            None,
            None,
            DESKTOP_CONTROL_FLAGS(0),
            GENERIC_ALL.0,
            None,
        );
        let mut name: Vec<u16> = "LumusUnseen\0".encode_utf16().collect();
        let std = |h| GetStdHandle(h).unwrap_or(HANDLE::default());
        let mut info = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            dwFlags: STARTF_USESTDHANDLES,
            hStdInput: std(STD_INPUT_HANDLE),
            hStdOutput: std(STD_OUTPUT_HANDLE),
            hStdError: std(STD_ERROR_HANDLE),
            ..Default::default()
        };
        if desktop.is_ok() {
            info.lpDesktop = PWSTR(name.as_mut_ptr());
        }
        let mut p = PROCESS_INFORMATION::default();
        let r = CreateProcessW(
            None,
            Some(PWSTR(rest.as_mut_ptr())),
            None,
            None,
            true,
            CREATE_NO_WINDOW | CREATE_SUSPENDED,
            None,
            None,
            &info,
            &mut p,
        );
        if let Err(e) = r {
            eprintln!("{e}");
            std::process::exit(1);
        }
        // If this helper is ended, so is what it started.
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        let set = |job, limits: &JOBOBJECT_EXTENDED_LIMIT_INFORMATION| {
            let size = std::mem::size_of_val(limits) as u32;
            let p = limits as *const _ as *const _;
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, p, size)
        };
        let job = CreateJobObjectW(None, None);
        if let Ok(job) = job {
            limits.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
            let _ = set(job, &limits);
            let _ = AssignProcessToJobObject(job, p.hProcess);
        }
        ResumeThread(p.hThread);
        WaitForSingleObject(p.hProcess, INFINITE);
        let mut code = 1;
        let _ = GetExitCodeProcess(p.hProcess, &mut code);
        // It ended by itself, so what it left running, such as a setup, may carry on.
        if let Ok(job) = job {
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_BREAKAWAY_OK;
            let _ = set(job, &limits);
        }
        std::process::exit(code as i32)
    }
}

#[cfg(not(windows))]
pub fn unseen_main() -> ! {
    std::process::exit(2)
}
