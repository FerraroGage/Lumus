use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Args {
    pub silent: bool,
    pub dir: Option<PathBuf>,
    pub uninstall: bool,
    pub delete_data: bool,
    pub no_shortcuts: bool,
    pub launch: bool,
    pub update: bool,
    /// An update that happens as the app closes should not open it again.
    pub no_launch: bool,
    /// Set on the temporary copy that does the actual uninstall.
    pub from_temp: bool,
    pub wait_pid: Option<u32>,
    #[cfg(debug_assertions)]
    pub screen: Option<String>,
}

pub fn parse<I: IntoIterator<Item = OsString>>(argv: I) -> Result<Args, String> {
    let mut args = Args::default();
    let mut it = argv.into_iter();
    while let Some(arg) = it.next() {
        let Some(flag) = arg.to_str() else {
            return Err(format!("Unknown option: {}", arg.to_string_lossy()));
        };
        match flag {
            "--silent" => args.silent = true,
            "--uninstall" => args.uninstall = true,
            "--delete-data" => args.delete_data = true,
            "--no-shortcuts" => args.no_shortcuts = true,
            "--no-launch" => args.no_launch = true,
            "--launch" => args.launch = true,
            "--update" => args.update = true,
            "--from-temp" => args.from_temp = true,
            "--dir" => {
                let value = it
                    .next()
                    .filter(|v| !v.is_empty() && !v.to_string_lossy().starts_with("--"))
                    .ok_or("--dir needs a folder")?;
                args.dir = Some(value.into());
            }
            "--wait-pid" => {
                let value = it.next().and_then(|v| v.to_str()?.parse().ok());
                args.wait_pid = Some(value.ok_or("--wait-pid needs a number")?);
            }
            #[cfg(debug_assertions)]
            "--screen" => {
                let value = it.next().and_then(|v| v.into_string().ok());
                args.screen = Some(value.ok_or("--screen needs a name")?);
            }
            other => return Err(format!("Unknown option: {other}")),
        }
    }
    if args.delete_data && !args.uninstall {
        return Err("--delete-data only works with --uninstall".into());
    }
    if args.update && args.uninstall {
        return Err("--update cannot be combined with --uninstall".into());
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(list: &[&str]) -> Result<Args, String> {
        parse(list.iter().map(OsString::from))
    }

    #[test]
    fn reads_flags_and_dir() {
        let a = run(&[
            "--silent",
            "--dir",
            "C:\\My Apps\\RH",
            "--launch",
            "--no-shortcuts",
        ])
        .unwrap();
        assert!(a.silent && a.launch && a.no_shortcuts && !a.uninstall);
        assert_eq!(a.dir, Some(PathBuf::from("C:\\My Apps\\RH")));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(run(&["--dir"]).is_err());
        assert!(run(&["--dir", "--silent"]).is_err());
        assert!(run(&["--delete-data"]).is_err());
        assert!(run(&["--update", "--uninstall"]).is_err());
        assert!(run(&["/S"]).is_err());
    }

    #[test]
    fn delete_data_with_uninstall() {
        let a = run(&["--uninstall", "--delete-data", "--silent"]).unwrap();
        assert!(a.uninstall && a.delete_data);
    }
}
