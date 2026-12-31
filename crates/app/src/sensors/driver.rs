//! What graphics drivers say about their cards: temperature, speed, power use
//! and fans. Cards that sleep are left alone.

use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::core::{s, GUID};
use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GETIDLIST_FILTER_CLASS, CM_GETIDLIST_FILTER_PRESENT,
};
use windows::Win32::Devices::Properties::DEVPKEY_Device_PowerData;
use windows::Win32::Foundation::{DEVPROPKEY, STATUS_NOT_IMPLEMENTED, STATUS_NOT_SUPPORTED};

use barometer_core::explain::Missing;

use super::adapter::{close, query, Adapter};
use super::battery::{nodes, property, DISPLAY_CLASS};
use crate::library::Library;

/// How long a card has to be idle until it is asked less often, so that it can
/// fall asleep, and how often it is asked then.
const IDLE: Duration = Duration::from_secs(10);
const REST: Duration = Duration::from_secs(20);
/// The same if it may not sleep. Waking it for an answer takes half a second.
const SHORT_REST: Duration = Duration::from_secs(5);
/// More watts than any card uses. Once a card has slept, NVIDIA's library
/// starts to answer with nonsense until it is loaded again.
const POSSIBLE_POWER: f64 = 2000.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Performance {
    pub temperature: Option<f64>,
    /// Turns per minute.
    pub fan: Option<f64>,
    /// Megahertz.
    pub speed: Option<f64>,
    /// Watts.
    pub power: Option<f64>,
    /// Percent of what the card may use, if it doesn't tell watts.
    pub power_share: Option<f64>,
    /// Percent of its highest speed, if it doesn't tell turns.
    pub fan_share: Option<f64>,
}

#[derive(Default)]
struct Card {
    handle: u32,
    failures: u32,
    next_attempt: Option<Instant>,
    /// The device, to find out whether it sleeps.
    node: Option<u32>,
    node_searched: bool,
    busy: Option<Instant>,
    last: Option<(Instant, Performance)>,
}

#[derive(Default)]
pub struct Drivers {
    cards: HashMap<u64, Card>,
    nvidia: Option<Nvidia>,
    nvidia_next: Option<Instant>,
}

impl Drivers {
    /// `use_percent` tells whether the card has something to do. `detailed`
    /// also asks NVIDIA's own library, which needs more time.
    pub fn read(
        &mut self,
        adapter: &Adapter,
        use_percent: Option<f64>,
        (detailed, wake): (bool, bool),
        now: Instant,
    ) -> Result<Performance, Missing> {
        // Only the big card of a laptop falls asleep.
        let sleeps = !wake && !adapter.looks_integrated();
        let card = self.cards.entry(adapter.id()).or_default();
        if let Some((_, last)) = card.last.filter(|(time, _)| *time == now) {
            return Ok(last);
        }
        if use_percent.is_none_or(|percent| percent >= 0.5) || card.busy.is_none() {
            card.busy = Some(now);
        }
        if sleeps && card.is_asleep(adapter) {
            card.release();
            card.last = None;
            self.nvidia = None;
            return Err(Missing::CardAsleep);
        }
        if !adapter.looks_integrated() {
            let idle = card.busy.is_some_and(|busy| now >= busy + IDLE);
            let rest = if sleeps { REST } else { SHORT_REST };
            if let Some((time, last)) = card.last.filter(|_| idle) {
                if now < time + rest {
                    return Ok(last);
                }
            }
        }
        let mut performance = card.read(adapter, now).unwrap_or_default();
        if detailed && adapter.name.to_lowercase().contains("nvidia") {
            if self.nvidia.is_none() && self.nvidia_next.is_none_or(|at| now >= at) {
                self.nvidia = Nvidia::new();
                let missing = self.nvidia.is_none();
                self.nvidia_next = missing.then(|| now + Duration::from_secs(60));
            }
            if let Some(nvidia) = &self.nvidia {
                if !nvidia.read(&adapter.name, &mut performance) {
                    // The old one has to be gone before a new one helps.
                    self.nvidia = None;
                    self.nvidia = Nvidia::new();
                    if let Some(nvidia) = &self.nvidia {
                        nvidia.read(&adapter.name, &mut performance);
                    }
                }
            }
        }
        let card = self.cards.entry(adapter.id()).or_default();
        card.last = Some((now, performance));
        Ok(performance)
    }

    /// Forgets cards that are gone.
    pub fn keep(&mut self, adapters: &[Adapter]) {
        self.cards
            .retain(|id, _| adapters.iter().any(|adapter| adapter.id() == *id));
    }
}

impl Card {
    fn is_asleep(&mut self, adapter: &Adapter) -> bool {
        /// `{60b193cb-5276-4d0f-96fc-f173abad3ec6} 2`, the card's identity.
        const LUID: DEVPROPKEY = DEVPROPKEY {
            fmtid: GUID::from_u128(0x60b193cb_5276_4d0f_96fc_f173abad3ec6),
            pid: 2,
        };
        const DEEP_SLEEP: u8 = 4;
        if !self.node_searched {
            self.node_searched = true;
            let flags = CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT;
            self.node = nodes(DISPLAY_CLASS, flags).into_iter().find(|node| {
                let mut luid = [0u8; 8];
                property(*node, &LUID, &mut luid) == Some(8)
                    && u64::from_le_bytes(luid) == adapter.id()
            });
        }
        let Some(node) = self.node else { return false };
        // Its size, then the state it is in, as 32-bit numbers.
        let mut power = [0u8; 64];
        let size = property(node, &DEVPKEY_Device_PowerData, &mut power);
        size.is_some_and(|size| size >= 8) && power[4] == DEEP_SLEEP
    }

    fn read(&mut self, adapter: &Adapter, now: Instant) -> Option<Performance> {
        if self.next_attempt.is_some_and(|at| now < at) {
            return None;
        }
        if self.handle == 0 {
            let mut open = D3DKMT_OPENADAPTERFROMLUID {
                AdapterLuid: adapter.luid,
                hAdapter: 0,
            };
            let status = unsafe { D3DKMTOpenAdapterFromLuid(&mut open) };
            if status.0 != 0 || open.hAdapter == 0 {
                self.postpone(false, now);
                return None;
            }
            self.handle = open.hAdapter;
        }
        let data = match query::<D3DKMT_ADAPTER_PERFDATA>(self.handle, KMTQAITYPE_ADAPTERPERFDATA) {
            Ok(data) => data,
            Err(status) => {
                let unsupported = [STATUS_NOT_IMPLEMENTED, STATUS_NOT_SUPPORTED].contains(&status);
                self.postpone(unsupported, now);
                return None;
            }
        };
        self.failures = 0;
        let node = query::<D3DKMT_NODE_PERFDATA>(self.handle, KMTQAITYPE_NODEPERFDATA);
        let some = |number: f64| (number > 0.0).then_some(number);
        Some(Performance {
            // Tenths of a degree. Zero means the driver has no reading.
            temperature: some(f64::from(data.Temperature) / 10.0).filter(|t| *t <= 200.0),
            fan: some(f64::from(data.FanRPM)),
            // The first engine is the one that draws.
            speed: node.ok().and_then(|n| some({ n.Frequency } as f64 / 1e6)),
            power: None,
            power_share: some(f64::from(data.Power) / 10.0).filter(|p| *p <= 200.0),
            fan_share: None,
        })
    }

    /// Tries again in a minute if unsupported, otherwise in 5, 10, 20... s.
    fn postpone(&mut self, unsupported: bool, now: Instant) {
        let seconds = if unsupported {
            60
        } else {
            (5 << self.failures.min(4)).min(60)
        };
        self.failures += 1;
        self.next_attempt = Some(now + Duration::from_secs(seconds));
        self.release();
    }

    fn release(&mut self) {
        close(std::mem::take(&mut self.handle));
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        self.release();
    }
}

type Device = *mut c_void;
type Ask = unsafe extern "C" fn(Device, *mut u32) -> i32;
type AskAbout = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;

/// NVIDIA's management library, which comes with the driver.
struct Nvidia {
    devices: Vec<(String, Device)>,
    power: Option<Ask>,
    fan: Option<Ask>,
    clock: Option<AskAbout>,
    shut_down: Option<unsafe extern "C" fn() -> i32>,
}

impl Nvidia {
    fn new() -> Option<Self> {
        type Plain = unsafe extern "C" fn() -> i32;
        type Count = unsafe extern "C" fn(*mut u32) -> i32;
        type Get = unsafe extern "C" fn(u32, *mut Device) -> i32;
        type Name = unsafe extern "C" fn(Device, *mut u8, u32) -> i32;
        let library = Library::system("nvml.dll")?;
        unsafe {
            let start: Plain = library.function(s!("nvmlInit_v2"))?;
            let count: Count = library.function(s!("nvmlDeviceGetCount_v2"))?;
            let get: Get = library.function(s!("nvmlDeviceGetHandleByIndex_v2"))?;
            let name: Name = library.function(s!("nvmlDeviceGetName"))?;
            if start() != 0 {
                return None;
            }
            let mut nvidia = Self {
                devices: Vec::new(),
                power: library.function(s!("nvmlDeviceGetPowerUsage")),
                fan: library.function(s!("nvmlDeviceGetFanSpeed")),
                clock: library.function(s!("nvmlDeviceGetClockInfo")),
                shut_down: library.function(s!("nvmlShutdown")),
            };
            let mut found = 0;
            if count(&mut found) != 0 {
                return None;
            }
            for index in 0..found.min(16) {
                let mut device = std::ptr::null_mut();
                let mut text = [0u8; 96];
                if get(index, &mut device) == 0
                    && name(device, text.as_mut_ptr(), text.len() as u32) == 0
                {
                    let end = text.iter().position(|b| *b == 0).unwrap_or(text.len());
                    let name = String::from_utf8_lossy(&text[..end]).into_owned();
                    nvidia.devices.push((name, device));
                }
            }
            Some(nvidia)
        }
    }

    /// Returns false if the answers can't be right.
    fn read(&self, name: &str, performance: &mut Performance) -> bool {
        let device = self
            .devices
            .iter()
            .find(|(own, _)| own == name || name.contains(own.as_str()))
            .or_else(|| self.devices.first().filter(|_| self.devices.len() == 1));
        let Some((_, device)) = device else {
            return true;
        };
        const GRAPHICS: u32 = 0;
        let ask = |ask: Option<Ask>| {
            let mut number = 0;
            let answer = ask.map(|ask| unsafe { ask(*device, &mut number) });
            (answer == Some(0)).then_some(f64::from(number))
        };
        let watts = ask(self.power).map(|milliwatts| milliwatts / 1000.0);
        performance.power = watts.filter(|watts| *watts <= POSSIBLE_POWER);
        performance.fan_share = ask(self.fan);
        if let Some(clock) = self.clock {
            let mut speed = 0;
            if unsafe { clock(*device, GRAPHICS, &mut speed) } == 0 {
                performance.speed = Some(f64::from(speed));
            }
        }
        watts == performance.power
    }
}

impl Drop for Nvidia {
    fn drop(&mut self) {
        if let Some(shut_down) = self.shut_down {
            unsafe { shut_down() };
        }
    }
}
