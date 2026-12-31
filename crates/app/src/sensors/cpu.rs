//! The processor, from performance counters.

use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::GetSystemTimes;

use barometer_core::explain::Missing;
use barometer_core::metrics::Snapshot;
use barometer_core::reading::{Reading, Value};
use barometer_core::settings::{Settings, ThermalZoneAggregation};

use super::pdh::{Counter, Item, Query};
use super::{needs_thermal_zones, Needs};

const COUNTER_RETRY: Duration = Duration::from_secs(30);

/// In the order of [`PATHS`].
#[derive(Clone, Copy, PartialEq)]
enum Path {
    Use,
    Cores,
    Performance,
    Frequency,
    Limit,
    LimitFlags,
    Power,
    Zones,
}

const PATHS: [(Path, PCWSTR); 8] = [
    // The same figure as Task Manager.
    (
        Path::Use,
        w!("\\Processor Information(_Total)\\% Processor Utility"),
    ),
    (
        Path::Cores,
        w!("\\Processor Information(*)\\% Processor Utility"),
    ),
    (
        Path::Performance,
        w!("\\Processor Information(_Total)\\% Processor Performance"),
    ),
    (
        Path::Frequency,
        w!("\\Processor Information(_Total)\\Processor Frequency"),
    ),
    (
        Path::Limit,
        w!("\\Processor Information(_Total)\\% Performance Limit"),
    ),
    (
        Path::LimitFlags,
        w!("\\Processor Information(_Total)\\Performance Limit Flags"),
    ),
    (Path::Power, w!("\\Energy Meter(*)\\Power")),
    (Path::Zones, w!("\\Thermal Zone Information(*)\\Temperature")),
];

#[derive(Default)]
pub struct Cpu {
    times: Option<CpuTimes>,
    query: Option<Query>,
    /// When it was added, which also was its first reading.
    counters: [Option<(Counter, Instant)>; PATHS.len()],
    next_attempt: Option<Instant>,
}

#[derive(Clone, Copy)]
struct CpuTimes {
    idle: u64,
    /// Includes idle time.
    total: u64,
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

fn wanted(path: Path, needs: &Needs) -> bool {
    let has = |reading| needs.has(reading);
    match path {
        Path::Use => true,
        Path::Cores => has(Reading::CpuCores),
        Path::Performance | Path::Frequency => has(Reading::CpuSpeed),
        Path::Limit | Path::LimitFlags => has(Reading::CpuSlowed),
        Path::Power => has(Reading::CpuPower) || has(Reading::GpuPower),
        Path::Zones => needs_thermal_zones(&needs.settings),
    }
}

impl Cpu {
    /// Adds the counters that are needed. Most need two readings a while apart.
    pub fn prepare(&mut self, needs: &Needs, now: Instant) {
        if self.times.is_none() {
            self.times = CpuTimes::now();
        }
        let missing =
            |(index, (path, _)): (usize, &(Path, _))| {
                self.counters[index].is_none() && wanted(*path, needs)
            };
        if !PATHS.iter().enumerate().any(missing) || self.next_attempt.is_some_and(|at| now < at) {
            return;
        }
        if self.query.is_none() {
            self.query = Query::open();
        }
        let Some(query) = &self.query else {
            self.next_attempt = Some(now + COUNTER_RETRY);
            return;
        };
        let (mut added, mut failed) = (false, false);
        for ((path, name), slot) in PATHS.iter().zip(&mut self.counters) {
            if slot.is_none() && wanted(*path, needs) {
                *slot = query.add(*name).map(|counter| (counter, now));
                added |= slot.is_some();
                failed |= slot.is_none();
            }
        }
        if added {
            let _ = query.collect();
        }
        self.next_attempt = failed.then_some(now + COUNTER_RETRY);
    }

    fn counter(&self, path: Path, now: Instant) -> Option<Counter> {
        let index = PATHS.iter().position(|(p, _)| *p == path)?;
        self.counters[index]
            .filter(|(_, since)| *since < now)
            .map(|(counter, _)| counter)
    }

    fn value(&self, path: Path, now: Instant) -> Option<f64> {
        self.counter(path, now)?.value()
    }

    fn items(&self, path: Path, now: Instant) -> Vec<Item> {
        let counter = self.counter(path, now);
        counter.and_then(|c| c.items().ok()).unwrap_or_default()
    }

    pub fn read(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        let times = CpuTimes::now();
        if let (Some(before), Some(times)) = (self.times, times) {
            snapshot.cpu = times.usage_since(before);
        }
        self.times = times;
        self.prepare(needs, now);
        if let Some(query) = &self.query {
            if query.collect().is_err() {
                *self = Self {
                    times,
                    next_attempt: Some(now + COUNTER_RETRY),
                    ..Self::default()
                };
                return;
            }
        }
        if let Some(percent) = self.value(Path::Use, now) {
            snapshot.cpu = Some(percent.min(100.0));
        }
        let mut put = |reading: Reading, value: Option<Value>, waits: Path| {
            if needs.has(reading) {
                let missing = match self.counter(waits, now) {
                    Some(_) => Missing::NotReported,
                    None => Missing::Waiting,
                };
                snapshot
                    .more
                    .insert(reading.into(), value.ok_or(missing));
            }
        };
        let cores = cores(&self.items(Path::Cores, now));
        put(
            Reading::CpuCores,
            (!cores.is_empty()).then(|| Value {
                number: cores.iter().copied().fold(0.0, f32::max).into(),
                parts: cores,
                ..Value::default()
            }),
            Path::Cores,
        );
        let speed = || {
            let percent = self.value(Path::Performance, now)?;
            Some(Value::number(percent / 100.0 * self.value(Path::Frequency, now)?))
        };
        put(
            Reading::CpuSpeed,
            speed().filter(|speed| speed.number > 0.0),
            Path::Performance,
        );
        let slowed = self.value(Path::Limit, now).map(|limit| {
            let flags = self.value(Path::LimitFlags, now).unwrap_or(0.0);
            Value::flag(limit < 99.5 || flags > 0.0)
        });
        put(Reading::CpuSlowed, slowed, Path::Limit);
        put(
            Reading::CpuPower,
            self.meter("_pkg", now)
                .filter(|watts| *watts > 0.0)
                .map(Value::number),
            Path::Power,
        );
    }

    /// Watts, from the meters whose names end like this. They count milliwatts.
    pub fn meter(&self, end: &str, now: Instant) -> Option<f64> {
        self.items(Path::Power, now)
            .iter()
            .filter(|item| item.name.to_ascii_lowercase().ends_with(end))
            .filter_map(|item| item.value)
            .reduce(|a, b| a + b)
            .map(|milliwatts| milliwatts / 1000.0)
    }

    pub fn thermal_zones(&self, settings: &Settings, now: Instant) -> Option<f64> {
        let filter = settings.windows_thermal_zone_filter.to_lowercase();
        let zones: Vec<f64> = self
            .items(Path::Zones, now)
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

/// Every core in order. Names look like `0,11`; totals have no number there.
fn cores(items: &[Item]) -> Vec<f32> {
    let mut cores: Vec<((u32, u32), f64)> = items
        .iter()
        .filter_map(|item| {
            let (group, index) = item.name.split_once(',')?;
            let place = (group.parse().ok()?, index.parse().ok()?);
            Some((place, item.value?))
        })
        .collect();
    cores.sort_by_key(|(place, _)| *place);
    let percent = |(_, value): ((u32, u32), f64)| value.clamp(0.0, 100.0) as f32;
    cores.into_iter().map(percent).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_usage_from_times() {
        let times = |idle, total| CpuTimes { idle, total };
        assert_eq!(times(175, 200).usage_since(times(100, 100)), Some(25.0));
        assert_eq!(times(100, 100).usage_since(times(100, 100)), None);
        assert_eq!(times(0, 100).usage_since(times(50, 50)), None);
        assert!(CpuTimes::now().is_some());
    }

    #[test]
    fn cores_are_sorted_by_number() {
        let item = |name: &str, value| Item {
            name: name.into(),
            value,
        };
        let items = [
            item("0,10", Some(30.0)),
            item("0,2", Some(120.0)),
            item("0,_Total", Some(50.0)),
            item("_Total", Some(50.0)),
            item("1,0", None),
            item("0,0", Some(5.0)),
        ];
        assert_eq!(cores(&items), [5.0, 100.0, 30.0]);
    }
}
