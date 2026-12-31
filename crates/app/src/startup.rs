//! Starting with Windows, through the current user's own list of startup apps.

use std::path::Path;

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::*;

use crate::store;

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// Where Task Manager and Windows' Settings note that the user turned one off.
const APPROVED: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const NAME: PCWSTR = w!("barometer");

fn command(config: &Path) -> Option<String> {
    let program = std::env::current_exe().ok()?;
    Some(command_line(&program, config, &store::default_path()))
}

fn command_line(program: &Path, config: &Path, default_config: &Path) -> String {
    let mut command = format!("\"{}\"", program.display());
    if config != default_config {
        command += &format!(" --config \"{}\"", config.display());
    }
    command
}

fn registered() -> Option<String> {
    let mut size = 0;
    let read = |data: Option<*mut _>, size: &mut u32| unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ,
            None,
            data,
            Some(size),
        )
    };
    read(None, &mut size).ok().ok()?;
    let mut text = vec![0u16; (size as usize).div_ceil(2)];
    read(Some(text.as_mut_ptr().cast()), &mut size).ok().ok()?;
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    Some(String::from_utf16_lossy(&text[..end]))
}

/// Whether Windows starts any copy of barometer.
pub fn is_registered() -> bool {
    registered().is_some()
}

/// An odd first byte means turned off.
fn turned_off(entry: &[u8]) -> bool {
    entry.first().is_some_and(|flags| flags & 1 == 1)
}

fn turned_off_in_windows() -> bool {
    let mut entry = [0u8; 12];
    let mut size = entry.len() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            APPROVED,
            NAME,
            RRF_RT_REG_BINARY,
            None,
            Some(entry.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    status.is_ok() && turned_off(&entry[..size as usize])
}

/// Whether Windows will start this copy of the app.
pub fn enabled(config: &Path) -> bool {
    let same = match (registered(), command(config)) {
        (Some(registered), Some(command)) => registered.eq_ignore_ascii_case(&command),
        _ => false,
    };
    same && !turned_off_in_windows()
}

pub fn set(config: &Path, enable: bool) -> Result<()> {
    if enable {
        let command = HSTRING::from(command(config).unwrap_or_default());
        let size = (command.len() + 1) * 2; // With the closing zero.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                REG_SZ.0,
                Some(command.as_ptr().cast()),
                size as u32,
            )
        }
        .ok()?;
    } else {
        remove(RUN)?;
    }
    // Otherwise an earlier "off" in Task Manager would still win.
    remove(APPROVED)
}

fn remove(key: PCWSTR) -> Result<()> {
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, NAME) } {
        ERROR_FILE_NOT_FOUND | WIN32_ERROR(0) => Ok(()),
        error => error.ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_is_quoted_and_keeps_a_custom_file() {
        let program = Path::new(r"C:\Program Files\barometer\barometer.exe");
        let default = Path::new(r"C:\a\config.toml");
        assert_eq!(
            command_line(program, default, default),
            r#""C:\Program Files\barometer\barometer.exe""#
        );
        assert_eq!(
            command_line(program, Path::new(r"D:\my file.toml"), default),
            r#""C:\Program Files\barometer\barometer.exe" --config "D:\my file.toml""#
        );
    }

    #[test]
    fn understands_task_manager() {
        assert!(!turned_off(&[]));
        assert!(!turned_off(&[2, 0, 0, 0]));
        assert!(turned_off(&[3, 0, 0, 0]));
    }
}
