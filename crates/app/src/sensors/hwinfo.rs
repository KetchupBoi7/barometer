//! Reads temperatures that HWiNFO publishes, if it is running.

use std::collections::BTreeSet;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::{w, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
use windows::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualQuery, FILE_MAP_READ,
    MEMORY_BASIC_INFORMATION,
};
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::{
    OpenMutexW, ReleaseMutex, WaitForSingleObject, MUTEX_MODIFY_STATE, SYNCHRONIZATION_SYNCHRONIZE,
};

use barometer_core::hwinfo::{parse_number, to_celsius, Choice, Heartbeat, Picker, SharedMemory};

type Temperatures = (Option<f64>, Option<f64>);

#[derive(Default)]
pub struct HwInfo {
    memory: Heartbeat,
    registry: Heartbeat,
}

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl HwInfo {
    pub fn read_memory(&mut self, choice: Choice, now: Instant) -> Temperatures {
        let Some(bytes) = copy_shared_memory() else {
            return (None, None);
        };
        let Some(memory) = SharedMemory::parse(&bytes) else {
            return (None, None);
        };
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        if !self
            .memory
            .is_fresh(memory.poll_time, wall, 1, memory.grace, now)
        {
            return (None, None);
        }
        let mut picker = Picker::new(choice);
        memory.pick(&mut picker, decode);
        picker.finish()
    }

    pub fn read_registry(&mut self, choice: Choice, now: Instant) -> Temperatures {
        let mut key = Key(HKEY::default());
        let opened = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\HWiNFO64\\VSB"),
                None,
                KEY_QUERY_VALUE,
                &mut key.0,
            )
        };
        if opened.is_err() {
            return (None, None);
        }
        // The key has no "last polled" value, so its write time bounds the age.
        let written = key.last_write();
        let wall = filetime(unsafe { GetSystemTimeAsFileTime() });
        let limit = Duration::from_secs(60);
        if !self
            .registry
            .is_fresh(written, wall, 10_000_000, limit, now)
        {
            return (None, None);
        }
        let mut picker = Picker::new(choice);
        for index in key.sensor_indices() {
            let reading = (|| {
                let sensor = key.string(&format!("Sensor{index}"))?;
                let label = key.string(&format!("Label{index}"))?;
                let raw = key.string(&format!("ValueRaw{index}"))?;
                let shown = key.string(&format!("Value{index}"))?;
                Some((sensor, label, to_celsius(parse_number(&raw)?, &shown)?))
            })();
            if let Some((sensor, label, celsius)) = reading {
                picker.offer(&sensor, &label, celsius);
            }
        }
        // If HWiNFO wrote meanwhile, names and values may not belong together.
        if key.last_write() != written {
            return (None, None);
        }
        picker.finish()
    }
}

fn copy_shared_memory() -> Option<Vec<u8>> {
    unsafe {
        let mapping =
            Owned(OpenFileMappingW(FILE_MAP_READ.0, false, w!("Global\\HWiNFO_SENS_SM2")).ok()?);
        let mutex = OpenMutexW(
            SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
            false,
            w!("Global\\HWiNFO_SM2_MUTEX"),
        )
        .ok()
        .map(Owned);
        if let Some(mutex) = &mutex {
            let wait = WaitForSingleObject(mutex.0, 50);
            if wait != WAIT_OBJECT_0 && wait != WAIT_ABANDONED {
                return None;
            }
        }
        let view = MapViewOfFile(mapping.0, FILE_MAP_READ, 0, 0, 0);
        let mut copy = None;
        if !view.Value.is_null() {
            let mut region = MEMORY_BASIC_INFORMATION::default();
            let known = VirtualQuery(
                Some(view.Value),
                &mut region,
                std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
            );
            if known != 0 {
                let bytes = std::slice::from_raw_parts(view.Value.cast::<u8>(), region.RegionSize);
                let first = bytes.to_vec();
                // Without the lock, a second look at the header shows whether
                // HWiNFO was writing during the copy.
                let intact = mutex.is_some() || bytes.get(..48) == first.get(..48);
                copy = intact.then_some(first);
            }
            let _ = UnmapViewOfFile(view);
        }
        if let Some(mutex) = &mutex {
            let _ = ReleaseMutex(mutex.0);
        }
        copy
    }
}

/// HWiNFO stores names in the system's legacy encoding.
fn decode(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let mut wide = vec![0u16; bytes.len()];
    let length = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            bytes,
            Some(&mut wide),
        )
    };
    String::from_utf16_lossy(&wide[..length.max(0) as usize])
}

fn filetime(value: windows::Win32::Foundation::FILETIME) -> i64 {
    (i64::from(value.dwHighDateTime) << 32) | i64::from(value.dwLowDateTime)
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

impl Key {
    fn last_write(&self) -> i64 {
        let mut time = Default::default();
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

    /// Numbers of the `Sensor0`, `Sensor1`... values, which can have gaps.
    fn sensor_indices(&self) -> BTreeSet<u32> {
        let mut indices = BTreeSet::new();
        for value in 0.. {
            let mut name = [0u16; 64];
            let mut length = name.len() as u32;
            let status = unsafe {
                RegEnumValueW(
                    self.0,
                    value,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut length,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if status == windows::Win32::Foundation::ERROR_MORE_DATA {
                continue; // Too long to be one of these.
            }
            if status.is_err() {
                break;
            }
            let name = String::from_utf16_lossy(&name[..length as usize]);
            if let Some(index) = name.strip_prefix("Sensor").and_then(|n| n.parse().ok()) {
                indices.insert(index);
            }
        }
        indices
    }

    fn string(&self, name: &str) -> Option<String> {
        let mut buffer = [0u16; 512];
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
        status
            .is_ok()
            .then(|| String::from_utf16_lossy(&buffer[..(size as usize / 2).saturating_sub(1)]))
    }
}
