//! Reads what HWiNFO shares, if it is running.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

use barometer_core::hwinfo::{parse_number, Heartbeat, SharedMemory};
use barometer_core::programs::{Found, HWINFO};

use super::shared::{self, decode, unix_time};
use crate::registry::{filetime, Key};

#[derive(Default)]
pub struct HwInfo {
    memory: Heartbeat,
    registry: Heartbeat,
}

impl HwInfo {
    /// Nothing if it isn't there or stopped updating.
    pub fn read_memory(&mut self, now: Instant) -> Vec<Found> {
        let names = (
            w!("Global\\HWiNFO_SENS_SM2"),
            w!("Global\\HWiNFO_SM2_MUTEX"),
        );
        let Some(bytes) = shared::copy(names.0, Some(names.1)) else {
            return Vec::new();
        };
        let Some(memory) = SharedMemory::parse(&bytes) else {
            return Vec::new();
        };
        let fresh = self
            .memory
            .is_fresh(memory.poll_time, unix_time(), 1, memory.grace, now);
        if fresh {
            memory.found(decode)
        } else {
            Vec::new()
        }
    }

    pub fn read_registry(&mut self, now: Instant) -> Vec<Found> {
        let Some(key) = Key::user(r"Software\HWiNFO64\VSB") else {
            return Vec::new();
        };
        // The key has no "last polled" value, so its write time bounds the age.
        let written = key.last_write();
        let wall = filetime(unsafe { GetSystemTimeAsFileTime() });
        let limit = Duration::from_secs(60);
        if !self
            .registry
            .is_fresh(written, wall, 10_000_000, limit, now)
        {
            return Vec::new();
        }
        // They are called `Sensor0`, `Sensor1`..., with gaps.
        let numbers: BTreeSet<u32> = key
            .values()
            .iter()
            .filter_map(|name| name.strip_prefix("Sensor")?.parse().ok())
            .collect();
        let found = numbers
            .into_iter()
            .filter_map(|index| {
                let text = |name: &str| key.text(&format!("{name}{index}"));
                let (sensor, label, shown) = (text("Sensor")?, text("Label")?, text("Value")?);
                let mut found = Found::read(HWINFO, &sensor, &label, &shown)?;
                // Has more digits than the one that is shown.
                if let Some(raw) = parse_number(&text("ValueRaw")?) {
                    let exact = Found::new(HWINFO, &sensor, &label, &found.unit, raw);
                    if !shown.to_uppercase().ends_with('F') {
                        found.number = exact.number;
                    }
                }
                Some(found)
            })
            .collect();
        // If HWiNFO wrote meanwhile, names and values may not belong together.
        if key.last_write() == written {
            found
        } else {
            Vec::new()
        }
    }
}
