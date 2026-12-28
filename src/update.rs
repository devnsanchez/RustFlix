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

pub fn command() -> Option<Command> {
    let path = resolve(
        std::env::var_os("LOCALAPPDATA").as_deref().map(Path::new),
        std::env::var_os("USERPROFILE").as_deref().map(Path::new),
        Path::is_file,
    )?;
    let mut cmd = Command::new(path);
    cmd.args(["update", "luma"])
        .env_remove("RUSTPILOT_BATCH_V1")
        .env_remove("RUSTPILOT_UPDATE_STARTUP")
        .env_remove("RUSTPILOT_CLOSED_ONLY")
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null());
    Some(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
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
