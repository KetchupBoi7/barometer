//! Keeps Windows from falling asleep by itself.
//!
//! `powercfg /requests` lists who does that. The request ends with the process,
//! also if it crashes, so nothing has to be put back.

use windows::core::{w, Result, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Power::*;
use windows::Win32::System::Threading::{
    POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
};

use crate::note;

const POWER_REQUEST_CONTEXT_VERSION: u32 = 0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Awake {
    /// Windows sleeps whenever it would.
    #[default]
    No,
    /// The PC goes on working, and its screens may go dark.
    Pc,
    Screens,
}

#[derive(Debug, Default)]
pub struct Holder {
    now: Awake,
    request: Option<Request>,
}

#[derive(Debug)]
struct Request(HANDLE);

impl Drop for Request {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Holder {
    pub fn hold(&mut self, wanted: Awake) {
        if wanted == self.now {
            return;
        }
        self.now = wanted;
        // The new one comes before the old one goes.
        let request = match wanted {
            Awake::No => None,
            _ => ask(wanted)
                .map_err(|error| note!("the PC can't be kept awake: {error}"))
                .ok(),
        };
        self.request = request;
        note!("kept awake: {wanted:?}");
    }
}

fn ask(wanted: Awake) -> Result<Request> {
    let reason = w!("barometer keeps the PC awake, as its settings say");
    let context = REASON_CONTEXT {
        Version: POWER_REQUEST_CONTEXT_VERSION,
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        Reason: REASON_CONTEXT_0 {
            // Windows only reads it.
            SimpleReasonString: PWSTR(reason.0.cast_mut()),
        },
    };
    unsafe {
        let request = Request(PowerCreateRequest(&context)?);
        PowerSetRequest(request.0, PowerRequestSystemRequired)?;
        if wanted == Awake::Screens {
            PowerSetRequest(request.0, PowerRequestDisplayRequired)?;
        }
        Ok(request)
    }
}

/// Whether this PC falls asleep as soon as its screens are off. Windows calls
/// that Modern Standby, and on battery it doesn't let programs prevent it.
pub fn sleeps_with_its_screens() -> bool {
    let mut able = SYSTEM_POWER_CAPABILITIES::default();
    unsafe { GetPwrCapabilities(&mut able) != 0 && able.AoAc != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_and_lets_go() {
        let mut holder = Holder::default();
        for wanted in [Awake::Pc, Awake::Screens, Awake::Pc] {
            holder.hold(wanted);
            assert!(holder.request.is_some(), "{wanted:?}");
        }
        holder.hold(Awake::No);
        assert!(holder.request.is_none());
    }
}
