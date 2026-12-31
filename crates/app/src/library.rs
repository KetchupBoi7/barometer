//! Functions that not every Windows or every PC has.

use windows::core::{s, HSTRING, PCSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

/// A library of Windows or a driver. It stays loaded until the program ends.
#[derive(Clone, Copy)]
pub struct Library(HMODULE);

impl Library {
    /// Only from Windows' own folder, so that nobody can slip in another one.
    pub fn system(name: &str) -> Option<Self> {
        let name = HSTRING::from(name);
        unsafe { LoadLibraryExW(&name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .ok()
            .map(Self)
    }

    /// # Safety
    /// `F` must be the type of a pointer to the function with this name.
    pub unsafe fn function<F: Copy>(self, name: PCSTR) -> Option<F> {
        const { assert!(size_of::<F>() == size_of::<usize>()) };
        let address = unsafe { GetProcAddress(self.0, name) }?;
        Some(unsafe { std::mem::transmute_copy(&address) })
    }

    /// Some functions have a number instead of a name.
    ///
    /// # Safety
    /// As for [`Self::function`].
    pub unsafe fn numbered<F: Copy>(self, number: u16) -> Option<F> {
        unsafe { self.function(PCSTR(number as usize as *const u8)) }
    }
}

/// How much power Windows lets the processor use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerMode {
    Efficiency,
    Balanced,
    Performance,
}

impl PowerMode {
    const ALL: [(Self, u128); 3] = [
        (Self::Efficiency, 0x961cc777_2547_4f9d_8174_7d86181b8a7a),
        (Self::Balanced, 0),
        (Self::Performance, 0xded574b5_45a0_4f42_8737_46345c09c238),
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Efficiency => "Efficiency",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Efficiency => Self::Balanced,
            Self::Balanced => Self::Performance,
            Self::Performance => Self::Efficiency,
        }
    }

    pub fn now() -> Option<Self> {
        type Get = unsafe extern "system" fn(*mut u128) -> u32;
        let library = Library::system("powrprof.dll")?;
        let get: Get = unsafe { library.function(s!("PowerGetEffectiveOverlayScheme")) }?;
        let mut scheme = windows::core::GUID::zeroed();
        if unsafe { get((&raw mut scheme).cast()) } != 0 {
            return None;
        }
        let scheme = scheme.to_u128();
        // Older mobile PCs have one between balanced and performance.
        let known = Self::ALL.iter().find(|(_, id)| *id == scheme);
        Some(known.map_or(Self::Balanced, |(mode, _)| *mode))
    }

    pub fn set(self) -> bool {
        type Set = unsafe extern "system" fn(windows::core::GUID) -> u32;
        let Some(library) = Library::system("powrprof.dll") else {
            return false;
        };
        let set: Option<Set> = unsafe { library.function(s!("PowerSetActiveOverlayScheme")) };
        let id = Self::ALL.iter().find(|(mode, _)| *mode == self);
        match (set, id) {
            (Some(set), Some((_, id))) => {
                (unsafe { set(windows::core::GUID::from_u128(*id)) }) == 0
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_functions_and_the_power_mode() {
        assert!(Library::system("there-is-no-such-library.dll").is_none());
        let library = Library::system("kernel32.dll").unwrap();
        type Plain = unsafe extern "system" fn() -> u32;
        assert!(unsafe { library.function::<Plain>(s!("GetTickCount")) }.is_some());
        assert!(unsafe { library.function::<Plain>(s!("NoSuchFunction")) }.is_none());
        // Only reads it. Some editions have no modes.
        if let Some(mode) = PowerMode::now() {
            assert_ne!(mode.next(), mode);
        }
    }
}
