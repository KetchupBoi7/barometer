//! The PC's memory and its page file.

use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use barometer_core::explain::Missing;
use barometer_core::metrics::{Memory, Snapshot, GIB};
use barometer_core::reading::{Reading, Value};

use super::pdh::{Counter, Query};
use super::Needs;

const COUNTER_RETRY: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct Ram {
    page_file: Option<(Query, Counter)>,
    next_open: Option<Instant>,
}

/// What is used, and what is free in GiB.
pub fn read_ram() -> Option<(Memory, f64)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    let memory = Memory {
        percent: f64::from(status.dwMemoryLoad),
        used_gib: (status.ullTotalPhys - status.ullAvailPhys) as f64 / GIB,
        total_gib: status.ullTotalPhys as f64 / GIB,
    };
    Some((memory, status.ullAvailPhys as f64 / GIB))
}

impl Ram {
    pub fn read(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        let ram = read_ram();
        snapshot.ram = ram.map(|(memory, _)| memory);
        if needs.has(Reading::RamFree) {
            let free = ram.map(|(_, free)| Value::number(free));
            let free = free.ok_or(Missing::NotReported);
            snapshot.more.insert(Reading::RamFree.into(), free);
        }
        if !needs.has(Reading::PageFile) {
            self.page_file = None;
            return;
        }
        if self.page_file.is_none() && self.next_open.is_none_or(|at| now >= at) {
            self.next_open = Some(now + COUNTER_RETRY);
            self.page_file = Query::open().and_then(|query| {
                let counter = query.add(w!("\\Paging File(_Total)\\% Usage"))?;
                Some((query, counter))
            });
        }
        let percent = self.page_file.as_ref().and_then(|(query, counter)| {
            query.collect().ok()?;
            counter.value()
        });
        let value = percent.map(Value::number);
        let value = value.ok_or(Missing::NoHardware("page file"));
        snapshot.more.insert(Reading::PageFile.into(), value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_memory_of_this_pc() {
        let (ram, free) = read_ram().unwrap();
        assert!(ram.used_gib > 0.0 && ram.used_gib < ram.total_gib);
        assert!((ram.used_gib + free - ram.total_gib).abs() < 0.001);
    }
}
