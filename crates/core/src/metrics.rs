//! One sample of every reading the widget shows.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::explain::Missing;
use crate::reading::{Reading, Slot, Value};

pub const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TemperatureProvider {
    #[default]
    None,
    HwInfoSharedMemory,
    HwInfoGadgetRegistry,
    WindowsD3dkmt,
    WindowsThermalZones,
    LibreHardwareMonitor,
    CoreTemp,
    Aida64,
    Afterburner,
}

impl TemperatureProvider {
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "unavailable",
            Self::HwInfoSharedMemory => "HWiNFO Shared Memory",
            Self::HwInfoGadgetRegistry => "HWiNFO Gadget Registry",
            Self::WindowsD3dkmt => "Windows D3DKMT",
            Self::WindowsThermalZones => "Windows thermal zones",
            Self::LibreHardwareMonitor => "LibreHardwareMonitor",
            Self::CoreTemp => "Core Temp",
            Self::Aida64 => "AIDA64",
            Self::Afterburner => "MSI Afterburner",
        }
    }
}

/// Memory use in GiB, with the percentage shown next to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Memory {
    pub percent: f64,
    pub used_gib: f64,
    pub total_gib: f64,
}

/// Network rates in bytes per second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Network {
    pub down: f64,
    pub up: f64,
}

/// All processes of the same program together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// Without `.exe`.
    pub name: String,
    /// Percent of the whole processor.
    pub cpu: f64,
    /// GiB that belong to it alone.
    pub memory: f64,
}

/// `None` always means "unavailable", never zero.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub captured_at: Instant,
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    pub ram: Option<Memory>,
    pub vram: Option<Memory>,
    pub network: Option<Network>,
    pub cpu_temp: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub cpu_temp_provider: TemperatureProvider,
    pub gpu_temp_provider: TemperatureProvider,
    /// The graphics card that the readings above belong to.
    pub card: String,
    /// Everything else that was asked for, and why a reading is missing.
    pub more: BTreeMap<Slot, Result<Value, Missing>>,
    /// What runs, only while someone looks at the details.
    pub apps: Vec<App>,
}

impl Snapshot {
    pub fn empty(captured_at: Instant) -> Self {
        Self {
            captured_at,
            cpu: None,
            gpu: None,
            ram: None,
            vram: None,
            network: None,
            cpu_temp: None,
            gpu_temp: None,
            cpu_temp_provider: TemperatureProvider::None,
            gpu_temp_provider: TemperatureProvider::None,
            card: String::new(),
            more: BTreeMap::new(),
            apps: Vec::new(),
        }
    }

    /// Any reading, or the reason why there is none.
    pub fn value(&self, slot: &Slot) -> Result<Cow<'_, Value>, Missing> {
        let own = |value: Value| Ok(Cow::Owned(value));
        let number = |number: f64| own(Value::number(number));
        if slot.source.is_empty() {
            let found = match slot.reading {
                Reading::CpuUse => self.cpu.map(number),
                Reading::CpuTemp => self.cpu_temp.map(number),
                Reading::GpuUse => self
                    .gpu
                    .map(|gpu| own(Value::number(gpu).named(&self.card))),
                Reading::GpuTemp => self
                    .gpu_temp
                    .map(|temp| own(Value::number(temp).named(&self.card))),
                Reading::Ram => self.ram.map(|memory| own(memory.into())),
                Reading::Vram => self.vram.map(|memory| own(memory.into())),
                Reading::NetDown => self.network.map(|n| number(n.down)),
                Reading::NetUp => self.network.map(|n| number(n.up)),
                _ => None,
            };
            if let Some(found) = found {
                return found;
            }
        }
        match self.more.get(slot) {
            Some(Ok(value)) => Ok(Cow::Borrowed(value)),
            Some(Err(missing)) => Err(missing.clone()),
            None => Err(Missing::Waiting),
        }
    }

    /// Everything there is a value for.
    pub fn values(&self) -> BTreeMap<Slot, Value> {
        const USUAL: [Reading; 8] = [
            Reading::CpuUse,
            Reading::CpuTemp,
            Reading::GpuUse,
            Reading::GpuTemp,
            Reading::Ram,
            Reading::Vram,
            Reading::NetDown,
            Reading::NetUp,
        ];
        let slots = USUAL.map(Slot::from).into_iter();
        slots
            .chain(self.more.keys().cloned())
            .filter_map(|slot| {
                let value = self.value(&slot).ok()?.into_owned();
                Some((slot, value))
            })
            .collect()
    }

    /// Readings expire after five seconds or three intervals, whichever is longer.
    pub fn is_fresh(&self, update_interval: i32, now: Instant) -> bool {
        now.checked_duration_since(self.captured_at)
            .is_some_and(|age| age <= stale_after(update_interval))
    }
}

pub fn stale_after(update_interval: i32) -> Duration {
    Duration::from_secs((update_interval * 3).max(5) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_readings_and_reasons() {
        let mut snapshot = Snapshot::empty(Instant::now());
        snapshot.cpu = Some(12.0);
        let missing = Missing::NoCpuTemperature;
        let temperature = Slot::from(Reading::CpuTemp);
        snapshot
            .more
            .insert(temperature.clone(), Err(missing.clone()));
        let other = Slot::new(Reading::GpuUse, "Intel");
        snapshot.more.insert(other.clone(), Ok(Value::number(3.0)));
        let number = |slot: &Slot| snapshot.value(slot).map(|v| v.number);
        assert_eq!(number(&Reading::CpuUse.into()), Ok(12.0));
        assert_eq!(number(&other), Ok(3.0));
        assert_eq!(number(&temperature), Err(missing));
        assert_eq!(number(&Reading::Fps.into()), Err(Missing::Waiting));
    }

    #[test]
    fn freshness_uses_five_seconds_or_three_intervals() {
        let start = Instant::now();
        let snapshot = Snapshot::empty(start);
        assert!(snapshot.is_fresh(1, start + Duration::from_secs(5)));
        assert!(!snapshot.is_fresh(1, start + Duration::from_millis(5001)));
        assert!(snapshot.is_fresh(10, start + Duration::from_secs(30)));
        assert!(!snapshot.is_fresh(10, start + Duration::from_secs(31)));
    }
}
