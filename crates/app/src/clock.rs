//! The local date and time.

use barometer_core::clock::Stamp;
use windows::Win32::System::SystemInformation::GetLocalTime;

pub fn now() -> Stamp {
    let time = unsafe { GetLocalTime() };
    Stamp {
        year: time.wYear.into(),
        month: time.wMonth.into(),
        day: time.wDay.into(),
        hour: time.wHour.into(),
        minute: time.wMinute.into(),
    }
}
