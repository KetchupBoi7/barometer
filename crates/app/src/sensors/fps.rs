//! Frames per second, which RivaTuner Statistics Server counts.

use windows::core::w;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use barometer_core::explain::Missing;
use barometer_core::programs::{rivatuner, RIVATUNER};
use barometer_core::reading::Value;

use super::shared::{self, decode};

pub fn read() -> Result<Value, Missing> {
    let bytes = shared::copy(w!("RTSSSharedMemoryV2"), None);
    let now = unsafe { GetTickCount() };
    let apps = bytes.and_then(|bytes| rivatuner::parse(&bytes, now, decode));
    let apps = apps.ok_or(Missing::NeedsProgram(RIVATUNER))?;
    // The game in front, or whatever drew something last.
    let mut front = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut front)) };
    let app = apps
        .iter()
        .find(|app| app.process == front)
        .or_else(|| apps.first())
        .ok_or(Missing::Idle("No game is running."))?;
    let name = app.name.strip_suffix(".exe").unwrap_or(&app.name);
    Ok(Value::number(app.frames).named(name))
}
