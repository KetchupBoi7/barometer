//! One sample of every reading the widget shows.

use std::time::{Duration, Instant};

pub const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TemperatureProvider {
    #[default]
    None,
    HwInfoSharedMemory,
    HwInfoGadgetRegistry,
    WindowsD3dkmt,
    WindowsThermalZones,
}

impl TemperatureProvider {
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "unavailable",
            Self::HwInfoSharedMemory => "HWiNFO Shared Memory",
            Self::HwInfoGadgetRegistry => "HWiNFO Gadget Registry",
            Self::WindowsD3dkmt => "Windows D3DKMT",
            Self::WindowsThermalZones => "Windows thermal zones",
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
        }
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
    fn freshness_uses_five_seconds_or_three_intervals() {
        let start = Instant::now();
        let snapshot = Snapshot::empty(start);
        assert!(snapshot.is_fresh(1, start + Duration::from_secs(5)));
        assert!(!snapshot.is_fresh(1, start + Duration::from_millis(5001)));
        assert!(snapshot.is_fresh(10, start + Duration::from_secs(30)));
        assert!(!snapshot.is_fresh(10, start + Duration::from_secs(31)));
    }
}
