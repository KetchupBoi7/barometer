//! Collects every reading on one background thread.

mod adapter;
mod gpu;
mod hwinfo;
mod network;
mod pdh;

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

use barometer_core::hwinfo::Choice;
use barometer_core::metrics::{Memory, Snapshot, TemperatureProvider, GIB};
use barometer_core::settings::{Settings, TemperatureSource, ThermalZoneAggregation};

use crate::log;
use pdh::{Counter, Query};

const COUNTER_RETRY: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct Sensors {
    cpu_times: Option<CpuTimes>,
    cpu: Option<CpuCounters>,
    next_cpu_open: Option<Instant>,
    gpu: gpu::Gpu,
    selection: adapter::Selection,
    thermometer: adapter::Thermometer,
    hwinfo: hwinfo::HwInfo,
    network: network::Counters,
}

#[derive(Clone, Copy)]
struct CpuTimes {
    idle: u64,
    /// Includes idle time.
    total: u64,
}

struct CpuCounters {
    query: Query,
    utility: Option<Counter>,
    thermal: Option<Counter>,
}

impl CpuTimes {
    fn now() -> Option<Self> {
        let (mut idle, mut kernel, mut user) = Default::default();
        unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
        let ticks =
            |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        Some(Self {
            idle: ticks(idle),
            total: ticks(kernel) + ticks(user),
        })
    }

    fn usage_since(self, before: Self) -> Option<f64> {
        let idle = self.idle.checked_sub(before.idle)?;
        let total = self.total.checked_sub(before.total)?;
        (total > 0 && idle <= total).then(|| 100.0 * (total - idle) as f64 / total as f64)
    }
}

fn read_ram() -> Option<Memory> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(Memory {
        percent: f64::from(status.dwMemoryLoad),
        used_gib: (status.ullTotalPhys - status.ullAvailPhys) as f64 / GIB,
        total_gib: status.ullTotalPhys as f64 / GIB,
    })
}

fn needs_thermal_zones(settings: &Settings) -> bool {
    matches!(
        settings.temperature_source,
        TemperatureSource::Auto | TemperatureSource::WindowsNative
    )
}

impl Sensors {
    /// Takes the first readings. Rates only become available after the next.
    pub fn new(settings: &Settings) -> Self {
        let mut sensors = Self {
            cpu_times: CpuTimes::now(),
            ..Self::default()
        };
        let now = Instant::now();
        sensors.prime_cpu(settings, now);
        sensors.gpu.prime(now);
        sensors
    }

    /// Returns true if this call took the first reading.
    fn prime_cpu(&mut self, settings: &Settings, now: Instant) -> bool {
        let thermal_needed = needs_thermal_zones(settings);
        let complete = self
            .cpu
            .as_ref()
            .is_some_and(|c| c.utility.is_some() && (c.thermal.is_some() || !thermal_needed));
        if complete || self.next_cpu_open.is_some_and(|at| now < at) {
            return false;
        }
        self.next_cpu_open = Some(now + COUNTER_RETRY);
        let mut counters = match self.cpu.take() {
            Some(counters) => counters,
            None => match Query::open() {
                Some(query) => CpuCounters {
                    query,
                    utility: None,
                    thermal: None,
                },
                None => return false,
            },
        };
        let mut added = false;
        if counters.utility.is_none() {
            // The same figure as Task Manager.
            counters.utility = counters
                .query
                .add(w!("\\Processor Information(_Total)\\% Processor Utility"));
            added |= counters.utility.is_some();
        }
        if thermal_needed && counters.thermal.is_none() {
            counters.thermal = counters
                .query
                .add(w!("\\Thermal Zone Information(*)\\Temperature"));
            added |= counters.thermal.is_some();
        }
        if counters.utility.is_none() && counters.thermal.is_none() {
            return false;
        }
        if added {
            let _ = counters.query.collect();
        }
        self.cpu = Some(counters);
        added
    }

    pub fn collect(&mut self, settings: &Settings) -> Snapshot {
        let now = Instant::now();
        let mut snapshot = Snapshot::empty(now);

        let times = CpuTimes::now();
        if let (Some(before), Some(times)) = (self.cpu_times, times) {
            snapshot.cpu = times.usage_since(before);
        }
        self.cpu_times = times;
        snapshot.ram = read_ram();
        if settings.show_network {
            snapshot.network = self.network.read(now);
        } else {
            self.network = Default::default();
        }

        let basics = now.elapsed();
        let primed = self.prime_cpu(settings, now);
        if let Some(counters) = self.cpu.as_ref().filter(|_| !primed) {
            if counters.query.collect().is_ok() {
                if let Some(utility) = counters.utility.and_then(Counter::value) {
                    snapshot.cpu = Some(utility.min(100.0));
                }
            } else {
                self.cpu = None;
                self.next_cpu_open = Some(now + COUNTER_RETRY);
            }
        }
        let cpu = now.elapsed();
        self.gpu
            .read(&mut snapshot, settings, &mut self.selection, now);
        let gpu = now.elapsed();
        self.read_temperatures(&mut snapshot, settings, now);
        let all = now.elapsed();
        log!(
            "sample: basics {basics:.1?}, cpu {:.1?}, gpu {:.1?}, temperatures {:.1?}",
            cpu - basics,
            gpu - cpu,
            all - gpu
        );
        snapshot
    }

    fn read_temperatures(&mut self, snapshot: &mut Snapshot, settings: &Settings, now: Instant) {
        use TemperatureSource::*;
        let source = settings.temperature_source;
        let uses_hwinfo = matches!(source, Auto | HwinfoAuto | SharedMemory | GadgetRegistry);
        if uses_hwinfo {
            let name = self.selection.name(settings, now);
            let choice = Choice {
                cpu_filter: &settings.cpu_temp_sensor,
                gpu_filter: &settings.gpu_temp_sensor,
                adapter: name.as_deref(),
            };
            if source != GadgetRegistry {
                let found = self.hwinfo.read_memory(choice, now);
                fill(snapshot, found, TemperatureProvider::HwInfoSharedMemory);
            }
            let incomplete = snapshot.cpu_temp.is_none() || snapshot.gpu_temp.is_none();
            if source != SharedMemory && incomplete {
                let found = self.hwinfo.read_registry(choice, now);
                fill(snapshot, found, TemperatureProvider::HwInfoGadgetRegistry);
            }
        }
        if matches!(source, Auto | WindowsNative) {
            if snapshot.gpu_temp.is_none() {
                let celsius = self
                    .selection
                    .get(settings, now)
                    .and_then(|adapter| self.thermometer.read(adapter, now));
                fill(
                    snapshot,
                    (None, celsius),
                    TemperatureProvider::WindowsD3dkmt,
                );
            }
            if snapshot.cpu_temp.is_none() {
                let celsius = self.read_thermal_zones(settings);
                fill(
                    snapshot,
                    (celsius, None),
                    TemperatureProvider::WindowsThermalZones,
                );
            }
        }
    }

    fn read_thermal_zones(&self, settings: &Settings) -> Option<f64> {
        let items = self.cpu.as_ref()?.thermal?.items().ok()?;
        let filter = settings.windows_thermal_zone_filter.to_lowercase();
        let zones: Vec<f64> = items
            .iter()
            .filter(|item| item.name.to_lowercase().contains(&filter))
            .filter_map(|item| item.value)
            // Kelvin. Unused zones report values near zero.
            .filter(|kelvin| (200.0..=473.15).contains(kelvin))
            .map(|kelvin| kelvin - 273.15)
            .collect();
        match settings.windows_thermal_zone_aggregation {
            ThermalZoneAggregation::Hottest => zones.into_iter().reduce(f64::max),
            ThermalZoneAggregation::Average => {
                (!zones.is_empty()).then(|| zones.iter().sum::<f64>() / zones.len() as f64)
            }
        }
    }
}

/// Fills in missing temperatures, noting where they came from.
fn fill(
    snapshot: &mut Snapshot,
    (cpu, gpu): (Option<f64>, Option<f64>),
    provider: TemperatureProvider,
) {
    if snapshot.cpu_temp.is_none() && cpu.is_some() {
        snapshot.cpu_temp = cpu;
        snapshot.cpu_temp_provider = provider;
    }
    if snapshot.gpu_temp.is_none() && gpu.is_some() {
        snapshot.gpu_temp = gpu;
        snapshot.gpu_temp_provider = provider;
    }
}

/// The next sample time. Missed ones are skipped, not made up for in a burst.
fn next_deadline(previous: Instant, now: Instant, interval: Duration) -> Instant {
    let Some(late) = now.checked_duration_since(previous) else {
        return previous;
    };
    previous + interval * (late.as_nanos() / interval.as_nanos() + 1) as u32
}

/// Runs until the returned handle is dropped.
pub struct Worker {
    #[expect(dead_code, reason = "read by `update`")]
    settings: Sender<Settings>,
}

impl Worker {
    pub fn start(settings: Settings, publish: impl Fn(Snapshot) + Send + 'static) -> Self {
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut settings: Settings = settings;
            let mut sensors = Sensors::new(&settings);
            let mut next = Instant::now() + Duration::from_millis(250);
            loop {
                match receiver.recv_timeout(next.saturating_duration_since(Instant::now())) {
                    Ok(changed) => {
                        settings = changed;
                        sensors = Sensors::new(&settings);
                        // A full interval, so the first rates are meaningful.
                        next =
                            Instant::now() + Duration::from_secs(settings.update_interval as u64);
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        publish(sensors.collect(&settings));
                        let interval = Duration::from_secs(settings.update_interval as u64);
                        next = next_deadline(next, Instant::now(), interval);
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Self { settings: sender }
    }

    #[expect(dead_code, reason = "for the settings window, which comes next")]
    pub fn update(&self, settings: Settings) {
        // Fails only if the thread is gone, which leaves nothing to update.
        let _ = self.settings.send(settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missed_deadlines_are_skipped() {
        let start = Instant::now();
        let second = Duration::from_secs(1);
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(next_deadline(at(1000), at(1010), second), at(2000));
        assert_eq!(next_deadline(at(1000), at(5300), second), at(6000));
        assert_eq!(next_deadline(at(1000), at(900), second), at(1000));
    }

    #[test]
    fn cpu_usage_from_times() {
        let times = |idle, total| CpuTimes { idle, total };
        assert_eq!(times(175, 200).usage_since(times(100, 100)), Some(25.0));
        assert_eq!(times(100, 100).usage_since(times(100, 100)), None);
        assert_eq!(times(0, 100).usage_since(times(50, 50)), None);
    }

    #[test]
    fn earlier_sources_win() {
        let mut snapshot = Snapshot::empty(Instant::now());
        fill(
            &mut snapshot,
            (Some(50.0), None),
            TemperatureProvider::HwInfoSharedMemory,
        );
        fill(
            &mut snapshot,
            (Some(60.0), Some(70.0)),
            TemperatureProvider::HwInfoGadgetRegistry,
        );
        assert_eq!(snapshot.cpu_temp, Some(50.0));
        assert_eq!(snapshot.gpu_temp, Some(70.0));
        assert_eq!(
            snapshot.cpu_temp_provider,
            TemperatureProvider::HwInfoSharedMemory
        );
    }

    #[test]
    fn reads_this_pc() {
        let ram = read_ram().unwrap();
        assert!(ram.used_gib > 0.0 && ram.used_gib < ram.total_gib);
        assert!(CpuTimes::now().is_some());
    }
}
