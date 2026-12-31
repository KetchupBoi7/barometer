//! The blur behind a window. Windows offers no documented way for a window
//! that draws itself like this one, so it does nothing where that is missing.

use std::ffi::c_void;

use windows::core::s;
use windows::Win32::Foundation::HWND;

use crate::library::Library;

#[repr(C)]
struct Accent {
    state: u32,
    flags: u32,
    /// Alpha, blue, green and red.
    color: u32,
    animation: u32,
}

#[repr(C)]
struct Attribute {
    kind: u32,
    data: *const c_void,
    size: usize,
}

const ACCENT_POLICY: u32 = 19;
const ACRYLIC: u32 = 4;
const TINTS: [u32; 2] = [0x99_20_20_20, 0x99_F3_F3_F3];

/// `light` picks the tint; `None` takes the blur away.
pub fn set(window: HWND, light: Option<bool>) -> bool {
    type Set = unsafe extern "system" fn(HWND, *const Attribute) -> i32;
    let set: Option<Set> = Library::system("user32.dll")
        .and_then(|library| unsafe { library.function(s!("SetWindowCompositionAttribute")) });
    let Some(set) = set else { return false };
    let accent = Accent {
        state: if light.is_some() { ACRYLIC } else { 0 },
        flags: 0,
        color: light.map_or(0, |light| TINTS[usize::from(light)]),
        animation: 0,
    };
    let attribute = Attribute {
        kind: ACCENT_POLICY,
        data: (&raw const accent).cast(),
        size: size_of::<Accent>(),
    };
    (unsafe { set(window, &attribute) }) != 0
}
