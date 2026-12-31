//! Each settings file has a barometer of its own, so that several can run side
//! by side. The usual one keeps the plain names.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;

use crate::store;

/// The class of the hidden window that every widget has. Version 0.2 looks for
/// it when it updates.
pub const CONTROL_CLASS: PCWSTR = w!("BarometerControl");

/// Whether this is the settings file that needs no option.
pub fn is_usual(config: &Path) -> bool {
    config == store::default_path()
}

/// Added to names. Empty for the usual settings file.
fn suffix(config: &Path) -> String {
    if is_usual(config) {
        return String::new();
    }
    // The same file can be written in several ways.
    let path = std::path::absolute(config).unwrap_or_else(|_| config.into());
    let path = path.to_string_lossy().to_lowercase().replace('/', "\\");
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    format!(" {:08x}", hasher.finish() as u32)
}

/// The title of the hidden window, and of the settings window.
pub fn title(config: &Path) -> String {
    format!("barometer{}", suffix(config))
}

pub fn settings_title(config: &Path) -> String {
    format!("barometer settings{}", suffix(config))
}

/// The hidden window of a running widget.
pub fn find(config: &Path) -> Option<HWND> {
    unsafe { FindWindowW(CONTROL_CLASS, &HSTRING::from(title(config))) }.ok()
}

/// Claims the name for this process. Returns false if another widget has it.
pub fn claim(config: &Path) -> bool {
    let name = format!(
        "Local\\barometer-widget{}",
        suffix(config).replace(' ', "-")
    );
    unsafe {
        let Ok(claim) = CreateMutexW(None, false, &HSTRING::from(name)) else {
            return true;
        };
        let taken = GetLastError() == ERROR_ALREADY_EXISTS;
        if taken {
            // Or this settings window would keep the name after the widget ends.
            let _ = CloseHandle(claim);
        }
        // Otherwise kept until Windows closes it with the process.
        !taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_has_a_name() {
        assert_eq!(title(&store::default_path()), "barometer");
        let other = title(Path::new(r"C:\a\config.toml"));
        assert!(other.starts_with("barometer ") && other.len() == 18);
        assert_eq!(other, title(Path::new(r"c:/A/config.toml")));
        assert_ne!(other, title(Path::new(r"C:\b\config.toml")));
        let settings = settings_title(Path::new(r"C:\a\config.toml"));
        assert_eq!(settings.replace("settings ", ""), other);
    }
}
