//! Child process helpers: no console flashes on Windows, and nothing left running
//! if the app is killed.

use std::process::Command as StdCommand;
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
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Opens a terminal. Some launchers do not let their programs start one that outlives them.
/// It then closes with the app, which is better than not opening.
pub fn open_terminal(cmd: &mut StdCommand) -> std::io::Result<()> {
    let r = spawn_detached(cmd);
    #[cfg(windows)]
    if r.as_ref()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x10);
        let mut child = cmd.spawn()?;
        std::thread::spawn(move || child.wait());
        return Ok(());
    }
    r
}
