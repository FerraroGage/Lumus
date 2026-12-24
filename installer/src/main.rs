#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]
// Some of this is only reached on Windows.
#![cfg_attr(not(windows), allow(dead_code))]

mod args;
mod install;
mod log;
mod manifest;
mod paths;
mod payload;
mod platform;
mod size;
#[cfg(test)]
mod testutil;
mod ui;
mod uninstall;

use args::Args;
use install::{Plan, ShortcutChoice};
use manifest::Manifest;
use platform::{Native, System};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

pub const VERSION: &str = env!("PL_VERSION");
const TEMP_COPY_PREFIX: &str = "lumus-uninstall-";

fn main() -> ExitCode {
    let mut args = match args::parse(std::env::args_os().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            log::line(&e);
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let exe = std::env::current_exe().unwrap_or_default();
    // Double-clicking uninstall.exe should not install anything.
    if exe
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(paths::UNINSTALL_EXE))
        && !args.update
    {
        args.uninstall = true;
    }
    if let Some(dir) = &args.dir {
        args.dir = std::path::absolute(dir).ok().or(args.dir.clone());
    }

    #[cfg(debug_assertions)]
    if let Some(name) = args.screen.clone() {
        return ui::preview(&name);
    }

    if let Some(pid) = args.wait_pid {
        platform::wait_for_pid(pid);
    }

    let system = Native;
    if args.uninstall {
        let dir = uninstall_dir(&system, &args, &exe);
        if !args.from_temp && cfg!(windows) && paths::is_inside(&exe, &dir) {
            if let Some(code) = hand_over(&args, &exe, &dir) {
                return code;
            }
        }
        let plan = uninstall::Plan {
            dir,
            delete_data: args.delete_data,
        };
        let (code, left) = if args.silent {
            silent_uninstall(&system, &plan)
        } else {
            ui::run_uninstall(plan)
        };
        let temporary = exe
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(TEMP_COPY_PREFIX));
        if args.from_temp && temporary {
            let mut files = vec![exe];
            let folder = left.as_deref().and_then(Path::parent);
            files.extend(left.clone());
            platform::cleanup_after_exit(&files, folder);
        }
        return code;
    }

    let plan = install_plan(&system, &args, exe);
    if args.silent {
        silent_install(&system, &args, &plan)
    } else {
        ui::run_install(plan, args.update, args.launch || args.update)
    }
}

fn uninstall_dir(system: &dyn System, args: &Args, exe: &Path) -> PathBuf {
    let beside_exe = exe
        .parent()
        .filter(|d| d.join(paths::MANIFEST_FILE).is_file())
        .map(Path::to_path_buf);
    args.dir
        .clone()
        .or(beside_exe)
        .or_else(|| system.registered_dir())
        .unwrap_or_else(|| system.default_dir())
}

/// The uninstaller cannot delete itself, so a copy in the temp folder does the
/// work. Returns `None` to carry on in this process if that is not possible.
fn hand_over(args: &Args, exe: &Path, dir: &Path) -> Option<ExitCode> {
    let copy = std::env::temp_dir().join(format!("{TEMP_COPY_PREFIX}{}.exe", std::process::id()));
    if let Err(e) = std::fs::copy(exe, &copy) {
        log::line(format!("temporary copy: {e}"));
        return None;
    }
    let mut command = Command::new(&copy);
    command
        .args(["--uninstall", "--from-temp", "--dir"])
        .arg(dir)
        .current_dir(std::env::temp_dir());
    if args.delete_data {
        command.arg("--delete-data");
    }
    let result = if args.silent {
        // Callers of a silent uninstall expect it to be finished on return.
        command
            .arg("--silent")
            .status()
            .map(|s| ExitCode::from(s.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1)))
    } else {
        command
            .args(["--wait-pid", &std::process::id().to_string()])
            .spawn()
            .map(|_| ExitCode::SUCCESS)
    };
    result
        .map_err(|e| log::line(format!("temporary copy: {e}")))
        .ok()
}

fn install_plan(system: &dyn System, args: &Args, setup_exe: PathBuf) -> Plan {
    let dir = args
        .dir
        .clone()
        .or_else(|| system.registered_dir())
        .unwrap_or_else(|| system.default_dir());
    let (desktop, start_menu) = if args.no_shortcuts {
        (ShortcutChoice::Keep, ShortcutChoice::Keep)
    } else if args.update {
        // A new --dir has no list of its own, so read the installed one.
        let current = system
            .registered_dir()
            .filter(|d| Manifest::load(d).is_some())
            .unwrap_or_else(|| dir.clone());
        install::existing_shortcuts(&current)
    } else {
        (ShortcutChoice::Create, ShortcutChoice::Create)
    };
    Plan {
        dir,
        desktop,
        start_menu,
        version: VERSION.into(),
        setup_exe,
    }
}

pub fn launch(dir: &Path) -> std::io::Result<()> {
    Command::new(dir.join(paths::APP_EXE))
        .current_dir(dir)
        .spawn()
        .map(|_| ())
}

fn silent_install(system: &dyn System, args: &Args, plan: &Plan) -> ExitCode {
    let result = install::install(system, payload::EMBEDDED, plan, &|_| {}).and_then(|()| {
        if (args.launch || args.update) && !args.no_launch {
            launch(&plan.dir)?;
        }
        Ok(())
    });
    match result {
        Ok(()) => {
            log::line("installed");
            ExitCode::SUCCESS
        }
        Err(e) => {
            log::line(format!("failed: {e:#}"));
            ExitCode::FAILURE
        }
    }
}

fn silent_uninstall(system: &dyn System, plan: &uninstall::Plan) -> (ExitCode, Option<PathBuf>) {
    match uninstall::uninstall(system, plan, &|_| {}) {
        Ok(out) => {
            if out.files_left {
                log::line("no file list found, program files were left in place");
            }
            (ExitCode::SUCCESS, out.uninstaller_left)
        }
        Err(e) => {
            log::line(format!("failed: {e:#}"));
            (ExitCode::FAILURE, None)
        }
    }
}
