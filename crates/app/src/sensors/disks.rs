//! Disk activity, space and temperature.

use std::collections::{BTreeSet, HashMap};
use std::mem::size_of;
use std::time::{Duration, Instant};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Ioctl::{
    PropertyStandardQuery, StorageDeviceTemperatureProperty, IOCTL_STORAGE_QUERY_PROPERTY,
    STORAGE_PROPERTY_QUERY, STORAGE_TEMPERATURE_DATA_DESCRIPTOR,
};
use windows::Win32::System::IO::DeviceIoControl;

use barometer_core::explain::Missing;
use barometer_core::metrics::{Memory, Snapshot, GIB};
use barometer_core::reading::{Reading, Value};

use super::pdh::{Counter, Item, Query};
use super::Needs;

const COUNTER_RETRY: Duration = Duration::from_secs(30);
const PATHS: [PCWSTR; 3] = [
    w!("\\PhysicalDisk(*)\\% Idle Time"),
    w!("\\PhysicalDisk(*)\\Disk Read Bytes/sec"),
    w!("\\PhysicalDisk(*)\\Disk Write Bytes/sec"),
];
/// The disk doesn't get hot or cold any faster.
const TEMPERATURE_EVERY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Disks {
    counters: Option<(Query, [Option<Counter>; 3], Instant)>,
    next_open: Option<Instant>,
    temperatures: HashMap<String, (Instant, Result<f64, Missing>)>,
}

/// The letters of the drives inside or attached to the PC.
pub fn drives() -> Vec<String> {
    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;
    let letters = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|index| letters & (1 << index) != 0)
        .map(|index| format!("{}:", char::from(b'A' + index)))
        .filter(|drive| {
            let root = HSTRING::from(format!("{drive}\\"));
            matches!(unsafe { GetDriveTypeW(&root) }, REMOVABLE | FIXED)
        })
        .collect()
}

/// The drive that Windows is on.
fn system_drive() -> String {
    std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())
}

/// `C`, `c:` and `C:\` are the same.
fn letter(source: &str) -> String {
    match source.chars().next() {
        Some(letter) if letter.is_ascii_alphabetic() => format!("{}:", letter.to_ascii_uppercase()),
        _ => system_drive(),
    }
}

impl Disks {
    pub fn read(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        self.read_activity(snapshot, needs, now);
        for reading in [Reading::DiskSpace, Reading::DiskFree] {
            for slot in needs.of(reading) {
                let value = space(&letter(&slot.source)).map(|(memory, free)| match reading {
                    Reading::DiskSpace => Value::from(memory),
                    _ => Value::number(free),
                });
                let missing = Missing::NoHardware("drive with that letter");
                snapshot.more.insert(slot.clone(), value.ok_or(missing));
            }
        }
        for slot in needs.of(Reading::DiskTemp) {
            let drive = letter(&slot.source);
            let entry = self.temperatures.entry(drive.clone());
            let (_, degrees) = entry
                .and_modify(|(next, degrees)| {
                    if now >= *next {
                        *next = now + TEMPERATURE_EVERY;
                        *degrees = temperature(&drive);
                    }
                })
                .or_insert_with(|| (now + TEMPERATURE_EVERY, temperature(&drive)));
            let value = degrees.clone().map(|d| Value::number(d).named(&drive));
            snapshot.more.insert(slot.clone(), value);
        }
    }

    fn read_activity(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        const READINGS: [Reading; 3] = [Reading::DiskUse, Reading::DiskRead, Reading::DiskWrite];
        if !READINGS.iter().any(|reading| needs.has(*reading)) {
            self.counters = None;
            return;
        }
        if self.counters.is_none() && self.next_open.is_none_or(|at| now >= at) {
            self.next_open = Some(now + COUNTER_RETRY);
            self.counters = Query::open().map(|query| {
                let counters = PATHS.map(|path| query.add(path));
                (query, counters, now)
            });
        }
        let items: Option<Vec<Vec<Item>>> = self.counters.as_ref().and_then(|counters| {
            let (query, counters, since) = counters;
            query.collect().ok().filter(|()| *since < now)?;
            let items = |counter: &Option<Counter>| {
                counter.and_then(|c| c.items().ok()).unwrap_or_default()
            };
            Some(counters.iter().map(items).collect())
        });
        for (index, reading) in READINGS.into_iter().enumerate() {
            for slot in needs.of(reading) {
                let value = match &items {
                    None => Err(Missing::Waiting),
                    Some(items) => find(&items[index], &slot.source)
                        .map(|number| match reading {
                            // As Task Manager shows it.
                            Reading::DiskUse => (100.0 - number).clamp(0.0, 100.0),
                            _ => number,
                        })
                        .map(Value::number)
                        .ok_or(Missing::NoHardware("drive with that letter")),
                };
                snapshot.more.insert(slot.clone(), value);
            }
        }
    }
}

/// Names look like `0 C: D:`, and `_Total` for all disks together.
fn find(items: &[Item], source: &str) -> Option<f64> {
    let wanted = if source.is_empty() {
        "_Total".to_owned()
    } else {
        letter(source)
    };
    items
        .iter()
        .find(|item| item.name.split(' ').any(|part| part == wanted))
        .and_then(|item| item.value)
}

/// Used and total space, and what is free, in GiB.
fn space(drive: &str) -> Option<(Memory, f64)> {
    let (mut total, mut free) = (0u64, 0u64);
    let root = HSTRING::from(format!("{drive}\\"));
    unsafe { GetDiskFreeSpaceExW(&root, None, Some(&mut total), Some(&mut free)) }.ok()?;
    let used = total.saturating_sub(free) as f64;
    (total > 0).then(|| {
        let memory = Memory {
            percent: used / total as f64 * 100.0,
            used_gib: used / GIB,
            total_gib: total as f64 / GIB,
        };
        (memory, free as f64 / GIB)
    })
}

/// What the drive says about itself. Needs no special rights.
fn temperature(drive: &str) -> Result<f64, Missing> {
    #[repr(C)]
    #[derive(Default)]
    struct Answer {
        head: STORAGE_TEMPERATURE_DATA_DESCRIPTOR,
        /// Room for more sensors than the first.
        more: [u64; 32],
    }
    struct Owned(HANDLE);
    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
    let path = HSTRING::from(format!(r"\\.\{drive}"));
    let handle = unsafe {
        CreateFileW(
            &path,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    };
    let handle = Owned(handle.map_err(|_| Missing::NoHardware("drive with that letter"))?);
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceTemperatureProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let mut answer = Answer::default();
    let mut size = 0;
    unsafe {
        DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const query).cast()),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some((&raw mut answer).cast()),
            size_of::<Answer>() as u32,
            Some(&mut size),
            None,
        )
    }
    .map_err(|_| Missing::NotReported)?;
    let degrees = answer.head.TemperatureInfo[0].Temperature;
    let known = size as usize >= size_of::<STORAGE_TEMPERATURE_DATA_DESCRIPTOR>()
        && answer.head.InfoCount > 0
        && (1..=150).contains(&degrees);
    known.then_some(f64::from(degrees)).ok_or(Missing::NotReported)
}

/// Every drive that a letter was asked for, for tests and reports.
pub fn sources() -> BTreeSet<String> {
    drives().into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_disk_of_a_letter() {
        let item = |name: &str, value: f64| Item {
            name: name.into(),
            value: Some(value),
        };
        let items = [item("_Total", 1.0), item("0 C: D:", 2.0), item("1 E:", 3.0)];
        assert_eq!(find(&items, ""), Some(1.0));
        assert_eq!(find(&items, "d"), Some(2.0));
        assert_eq!(find(&items, "E:\\"), Some(3.0));
        assert_eq!(find(&items, "F:"), None);
    }

    #[test]
    fn knows_the_space_on_this_pc() {
        let drive = system_drive();
        assert!(sources().contains(&drive));
        let (memory, free) = space(&drive).unwrap();
        assert!((memory.used_gib + free - memory.total_gib).abs() < 0.01);
        assert!(space("?:").is_none());
        // Virtual machines have no thermometer.
        if let Ok(degrees) = temperature(&drive) {
            assert!((1.0..=150.0).contains(&degrees));
        }
    }
}
