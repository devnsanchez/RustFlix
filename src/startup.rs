//! Per-user sign-in. Only an explicit change from Settings writes to Run.
use std::{os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::*,
    },
    core::{PCWSTR, w},
};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
// Windows Installer transfers the previous entry only for the matching installation.
const NAME: PCWSTR = w!("RustFlix");
const READ_ERROR: &str = "Impossible de vérifier le démarrage de RustFlix avec Windows.";
const WRITE_ERROR: &str = "Impossible de modifier le démarrage de RustFlix avec Windows.";
const FOREIGN: &str =
    "Une autre installation utilise déjà cette entrée de démarrage. Elle a été conservée.";

fn command(exe: &Path) -> Result<Vec<u16>, &'static str> {
    let quote = b'"' as u16;
    let mut value = vec![quote];
    value.extend(exe.as_os_str().encode_wide());
    value.extend([quote, 0]);
    if value.len() > 260 {
        return Err("Le chemin de RustFlix est trop long pour le démarrage Windows.");
    }
    Ok(value)
}

fn check(value: Option<&[u16]>, expected: &[u16]) -> Result<bool, &'static str> {
    match value {
        None => Ok(false),
        Some(entry) if entry == expected => Ok(true),
        Some(_) => Err(FOREIGN),
    }
}

fn read(expected: &[u16]) -> Result<bool, &'static str> {
    let mut data = [0u16; 260];
    let mut bytes = size_of_val(&data) as u32;
    // SAFETY: Run and NAME are terminated. The buffer length is in bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            data.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match status {
        ERROR_FILE_NOT_FOUND => check(None, expected),
        ERROR_SUCCESS if bytes.is_multiple_of(2) => {
            check(Some(&data[..bytes as usize / 2]), expected)
        }
        _ => Err(READ_ERROR),
    }
}

pub(super) fn registration(change: Option<bool>) -> Result<bool, &'static str> {
    let command = command(&std::env::current_exe().map_err(|_| READ_ERROR)?)?;
    let enabled = read(&command)?;
    let Some(want) = change.filter(|&value| value != enabled) else {
        return Ok(enabled);
    };
    // SAFETY: only the current user's checked entry is touched. The quoted
    // command lives through the call and includes its UTF-16 terminator.
    let result = unsafe {
        if want {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                REG_SZ,
                command.as_ptr().cast(),
                size_of_val(command.as_slice()) as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME)
        }
    };
    if result != ERROR_SUCCESS || read(&command)? != want {
        return Err(WRITE_ERROR);
    }
    Ok(want)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_executable_only_and_other_installations_preserved() {
        let exe = Path::new(r"C:\Mes applis\Cinéma\RustFlix.exe");
        let value = command(exe).unwrap();
        assert_eq!(
            String::from_utf16(&value).unwrap(),
            format!("\"{}\"\0", exe.display())
        );
        assert_eq!(check(None, &value), Ok(false));
        assert_eq!(check(Some(&value), &value), Ok(true));
        let other = command(Path::new(r"C:\Temp\Luma.exe")).unwrap();
        assert_eq!(check(Some(&other), &value), Err(FOREIGN));
        assert!(command(Path::new(&"a".repeat(259))).is_err());
    }
}
