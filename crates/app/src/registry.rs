//! Reading and writing the registry.

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{ERROR_MORE_DATA, FILETIME};
use windows::Win32::System::Registry::*;

/// An open key, closed when dropped.
pub struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

pub fn filetime(value: FILETIME) -> i64 {
    (i64::from(value.dwHighDateTime) << 32) | i64::from(value.dwLowDateTime)
}

impl Key {
    pub fn user(path: &str) -> Option<Self> {
        Self::open(HKEY_CURRENT_USER, path)
    }

    pub fn machine(path: &str) -> Option<Self> {
        Self::open(HKEY_LOCAL_MACHINE, path)
    }

    pub fn open(root: HKEY, path: &str) -> Option<Self> {
        let mut key = HKEY::default();
        let status = unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key) };
        status.is_ok().then_some(Self(key))
    }

    pub fn inside(&self, name: &str) -> Option<Self> {
        Self::open(self.0, name)
    }

    /// Makes the key if there is none, to write to it.
    pub fn create(path: &str) -> windows::core::Result<Self> {
        let mut key = HKEY::default();
        unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(path),
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WRITE,
                None,
                &mut key,
                None,
            )
            .ok()?;
        }
        Ok(Self(key))
    }

    pub fn set_text(&self, name: &str, text: &str) -> windows::core::Result<()> {
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr().cast(), wide.len() * 2) };
        unsafe { RegSetValueExW(self.0, &HSTRING::from(name), None, REG_SZ, Some(bytes)) }.ok()
    }

    pub fn set_number(&self, name: &str, number: u32) -> windows::core::Result<()> {
        let bytes = number.to_le_bytes();
        unsafe { RegSetValueExW(self.0, &HSTRING::from(name), None, REG_DWORD, Some(&bytes)) }.ok()
    }

    /// Removes the key and everything in it.
    pub fn remove(path: &str) -> windows::core::Result<()> {
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(path)) }.ok()
    }

    pub fn last_write(&self) -> i64 {
        let mut time = FILETIME::default();
        let status = unsafe {
            RegQueryInfoKeyW(
                self.0,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(&mut time),
            )
        };
        if status.is_ok() {
            filetime(time)
        } else {
            0
        }
    }

    pub fn subkeys(&self) -> Vec<String> {
        self.names(|index, name, length| unsafe {
            RegEnumKeyExW(self.0, index, Some(name), length, None, None, None, None)
        })
    }

    pub fn values(&self) -> Vec<String> {
        self.names(|index, name, length| unsafe {
            RegEnumValueW(self.0, index, Some(name), length, None, None, None, None)
        })
    }

    fn names(
        &self,
        next: impl Fn(u32, PWSTR, *mut u32) -> windows::Win32::Foundation::WIN32_ERROR,
    ) -> Vec<String> {
        let mut names = Vec::new();
        for index in 0.. {
            let mut name = [0u16; 512];
            let mut length = name.len() as u32;
            let status = next(index, PWSTR(name.as_mut_ptr()), &mut length);
            if status == ERROR_MORE_DATA {
                continue; // Too long for anything we look for.
            }
            if status.is_err() {
                break;
            }
            names.push(String::from_utf16_lossy(&name[..length as usize]));
        }
        names
    }

    pub fn text(&self, name: &str) -> Option<String> {
        let mut buffer = [0u16; 1024];
        let mut size = std::mem::size_of_val(&buffer) as u32;
        let status = unsafe {
            RegGetValueW(
                self.0,
                None,
                &HSTRING::from(name),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        // The size includes the terminating zero.
        let length = (size as usize / 2).saturating_sub(1);
        status
            .is_ok()
            .then(|| String::from_utf16_lossy(&buffer[..length]))
    }

    /// A number of 32 or 64 bits.
    pub fn number(&self, name: &str) -> Option<u64> {
        let mut number = 0u64;
        let mut size = std::mem::size_of_val(&number) as u32;
        let status = unsafe {
            RegGetValueW(
                self.0,
                None,
                &HSTRING::from(name),
                RRF_RT_REG_DWORD | RRF_RT_REG_QWORD,
                None,
                Some((&raw mut number).cast()),
                Some(&mut size),
            )
        };
        status.is_ok().then_some(number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_every_windows_has() {
        let key = Key::machine(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").unwrap();
        assert!(key
            .text("ProductName")
            .is_some_and(|n| n.contains("Windows")));
        assert!(key.number("CurrentMajorVersionNumber").unwrap() >= 10);
        assert!(key.values().iter().any(|name| name == "ProductName"));
        assert!(key.subkeys().len() > 5 && key.last_write() > 0);
        assert!(key.text("There is no such value").is_none());
        assert!(key.inside("Winlogon").is_some());
        assert!(Key::user("There is no such key").is_none());
    }
}
