//! Only local, installed assistants. Never search the current directory or PATH.
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn resolve(
    local: Option<&Path>,
    home: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    [
        local.map(|p| p.join(r"Programs\RustApps\RustPilot\rustpilot.exe")),
        home.map(|p| p.join(r".cargo\bin\rustpilot.exe")),
    ]
    .into_iter()
    .flatten()
    .find(|path| path.is_absolute() && exists(path))
}

fn installed() -> Option<PathBuf> {
    resolve(
        std::env::var_os("LOCALAPPDATA").as_deref().map(Path::new),
        std::env::var_os("USERPROFILE").as_deref().map(Path::new),
        Path::is_file,
    )
}

pub fn command() -> Option<Command> {
    Some(assistant(installed()?, false))
}

fn assistant(path: PathBuf, automatic: bool) -> Command {
    let mut cmd = Command::new(path);
    cmd.args(["update", "luma"])
        .env_remove("RUSTPILOT_BATCH_V1")
        .env_remove("RUSTPILOT_UPDATE_STARTUP")
        .env_remove("RUSTPILOT_CLOSED_ONLY")
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null());
    if automatic {
        cmd.env("RUSTPILOT_UPDATE_STARTUP", "1")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    }
    cmd
}

const INTERVAL: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

fn allow_checks(mut args: impl Iterator<Item = std::ffi::OsString>) -> bool {
    !args.any(|s| s == "--mesure" || s == "--hors-ligne")
}

pub fn start_checks() {
    if !allow_checks(std::env::args_os().skip(1)) {
        return;
    }
    // A hidden window may receive no frames. Serial checks also avoid overlapping
    // assistants if a previous request is still in progress.
    let _ = std::thread::Builder::new()
        .name("rustflix-updates".into())
        .spawn(|| {
            loop {
                if let Some(path) = installed() {
                    let _ = assistant(path, true).status();
                }
                std::thread::sleep(INTERVAL);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_checks_leave_offline_and_benchmark_sessions_alone() {
        use std::ffi::OsStr;
        assert!(allow_checks(std::iter::empty()));
        for switch in ["--hors-ligne", "--mesure"] {
            assert!(!allow_checks(["a".into(), switch.into()].into_iter()));
        }
        assert_eq!(INTERVAL.as_secs(), 21_600);
        for automatic in [false, true] {
            let cmd = assistant(PathBuf::from("rustpilot.exe"), automatic);
            assert!(cmd.get_args().eq(["update", "luma"]));
            let flag = cmd
                .get_envs()
                .find(|(k, _)| *k == "RUSTPILOT_UPDATE_STARTUP");
            assert_eq!(flag.unwrap().1, automatic.then_some(OsStr::new("1")));
        }
    }

    #[test]
    fn prefer_the_installed_suite_even_without_developer_tools() {
        let local = Some(Path::new(r"C:\User Test\AppData\Local"));
        let home = Some(Path::new(r"C:\User Test"));
        assert_eq!(
            resolve(local, home, |_| true).unwrap(),
            Path::new(r"C:\User Test\AppData\Local\Programs\RustApps\RustPilot\rustpilot.exe")
        );
        assert_eq!(
            resolve(local, home, |p| p.starts_with(r"C:\User Test\.cargo")).unwrap(),
            Path::new(r"C:\User Test\.cargo\bin\rustpilot.exe")
        );
        assert!(resolve(local, home, |_| false).is_none());
        assert!(resolve(Some(Path::new("relative")), None, |_| true).is_none());
    }
}
