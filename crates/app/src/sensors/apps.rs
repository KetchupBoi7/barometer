//! Which apps use the processor and the memory most.

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::time::Instant;

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::STATUS_INFO_LENGTH_MISMATCH;
use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESS_INFORMATION;

use barometer_core::metrics::{App, GIB};

struct Process {
    id: usize,
    name: String,
    /// In units of 100 nanoseconds.
    time: u64,
    memory: u64,
}

#[derive(Default)]
pub struct Apps {
    before: Option<(Instant, HashMap<usize, u64>)>,
    buffer: Vec<u64>,
}

impl Apps {
    pub fn has_baseline(&self) -> bool {
        self.before.is_some()
    }

    /// Everything that runs. Processor use needs two readings a while apart.
    pub fn read(&mut self, now: Instant) -> Vec<App> {
        let processes = list(&mut self.buffer);
        let times = processes.iter().map(|p| (p.id, p.time)).collect();
        let before = self.before.replace((now, times));
        let processors = std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64);
        let mut apps: HashMap<String, App> = HashMap::new();
        for process in processes {
            let used = before.as_ref().and_then(|(time, times)| {
                let seconds = now.saturating_duration_since(*time).as_secs_f64();
                let ticks = process.time.checked_sub(*times.get(&process.id)?)?;
                (seconds > 0.1).then_some(ticks as f64 / 1e7 / seconds / processors * 100.0)
            });
            let app = apps.entry(process.name.clone()).or_insert_with(|| App {
                name: process.name,
                ..App::default()
            });
            app.cpu += used.unwrap_or(0.0);
            app.memory += process.memory as f64 / GIB;
        }
        apps.into_values().collect()
    }
}

/// Whether one of these programs runs, by their names without `.exe`.
pub fn running(names: &[&'static str]) -> Vec<&'static str> {
    let processes = list(&mut Vec::new());
    let runs = |name: &&str| {
        let name = name.to_lowercase();
        processes
            .iter()
            .any(|process| process.name.to_lowercase().starts_with(&name))
    };
    names.iter().copied().filter(|name| runs(name)).collect()
}

/// Whether a program with exactly this name runs.
pub fn running_now(name: &str) -> bool {
    let processes = list(&mut Vec::new());
    processes.iter().any(|p| p.name.eq_ignore_ascii_case(name))
}

/// The processor time of one process in seconds, and its memory in GiB.
pub fn usage(process: u32) -> Option<(f64, f64)> {
    let processes = list(&mut Vec::new());
    let found = processes.iter().find(|p| p.id == process as usize)?;
    Some((found.time as f64 / 1e7, found.memory as f64 / GIB))
}

fn list(buffer: &mut Vec<u64>) -> Vec<Process> {
    if buffer.is_empty() {
        buffer.resize(64 * 1024, 0);
    }
    let mut size = 0;
    for _ in 0..5 {
        let bytes = (buffer.len() * 8) as u32;
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                buffer.as_mut_ptr().cast::<c_void>(),
                bytes,
                &mut size,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            // Some more, for what starts in the meantime.
            buffer.resize((size.max(bytes) as usize) / 8 * 5 / 4, 0);
        } else if status.0 == 0 {
            return unsafe { entries(buffer, size as usize) };
        } else {
            break;
        }
    }
    Vec::new()
}

/// The kernel filled `size` bytes of `buffer`.
unsafe fn entries(buffer: &[u64], size: usize) -> Vec<Process> {
    // Fields that the documentation calls reserved: private memory, and the
    // times spent in the user's and in Windows' part.
    const MEMORY: usize = offset_of!(SYSTEM_PROCESS_INFORMATION, Reserved1);
    const USER_TIME: usize = MEMORY + 32;
    const KERNEL_TIME: usize = MEMORY + 40;
    let start = buffer.as_ptr().cast::<u8>();
    let mut processes = Vec::new();
    let mut at = 0;
    while at + size_of::<SYSTEM_PROCESS_INFORMATION>() <= size {
        let entry = unsafe { start.add(at) };
        let number = |offset: usize| unsafe { entry.add(offset).cast::<u64>().read_unaligned() };
        let info = unsafe { entry.cast::<SYSTEM_PROCESS_INFORMATION>().read_unaligned() };
        let id = info.UniqueProcessId.0 as usize;
        let name = info.ImageName;
        // The idle process counts what nobody uses.
        if id != 0 && !name.Buffer.is_null() {
            let words =
                unsafe { std::slice::from_raw_parts(name.Buffer.0, usize::from(name.Length) / 2) };
            let name = String::from_utf16_lossy(words);
            let short = match name.len().checked_sub(4).and_then(|at| name.get(at..)) {
                Some(end) if end.eq_ignore_ascii_case(".exe") => &name[..name.len() - 4],
                _ => &name,
            };
            processes.push(Process {
                id,
                name: short.into(),
                time: number(USER_TIME) + number(KERNEL_TIME),
                memory: number(MEMORY),
            });
        }
        if info.NextEntryOffset == 0 {
            break;
        }
        at += info.NextEntryOffset as usize;
    }
    processes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn sees_itself_work() {
        let own = std::env::current_exe().unwrap();
        let own = own.file_stem().unwrap().to_string_lossy().into_owned();
        let mut apps = Apps::default();
        let start = Instant::now();
        apps.read(start);
        while start.elapsed() < Duration::from_millis(300) {
            std::hint::spin_loop();
        }
        let found = apps.read(Instant::now());
        let app = found.iter().find(|app| app.name == own).unwrap();
        assert!(app.cpu > 0.1 && app.cpu <= 101.0, "{app:?}");
        assert!(app.memory > 0.0 && app.memory < 4.0, "{app:?}");
        assert!(running_now(&own));
        let (seconds, memory) = usage(std::process::id()).unwrap();
        assert!(seconds > 0.1 && memory > 0.0 && memory < 4.0);
        assert!(usage(u32::MAX).is_none());
        assert!(running(&["there is no such program"]).is_empty());
    }
}
