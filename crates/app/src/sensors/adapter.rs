//! Chooses the graphics card, and reads its temperature from the driver.

use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};

use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::Foundation::{LUID, NTSTATUS, STATUS_NOT_IMPLEMENTED, STATUS_NOT_SUPPORTED};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

use barometer_core::settings::{GpuMemoryMode, Settings};

const HYBRID_INTEGRATED: u32 = 1 << 5;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adapter {
    pub name: String,
    pub luid: LUID,
    pub dedicated: u64,
    pub shared: u64,
    pub integrated: bool,
}

impl Adapter {
    /// The part of a performance counter's name that identifies this card.
    pub fn counter_key(&self) -> String {
        format!(
            "luid_0x{:08x}_0x{:08x}",
            self.luid.HighPart, self.luid.LowPart
        )
    }

    pub fn uses_shared_memory(&self, settings: &Settings) -> bool {
        match settings.gpu_memory_mode {
            GpuMemoryMode::Dedicated => false,
            GpuMemoryMode::Shared => true,
            GpuMemoryMode::Auto => self.shared > 0 && self.looks_integrated(),
        }
    }

    fn looks_integrated(&self) -> bool {
        // Some drivers don't say so, but reserve a little memory from a much
        // larger shared pool.
        self.integrated
            || self.dedicated == 0
            || (self.dedicated <= 512 * 1024 * 1024 && self.shared > self.dedicated)
    }
}

fn query<T: Default>(handle: u32, kind: KMTQUERYADAPTERINFOTYPE) -> Result<T, NTSTATUS> {
    let mut data = T::default();
    let mut info = D3DKMT_QUERYADAPTERINFO {
        hAdapter: handle,
        Type: kind,
        pPrivateDriverData: (&raw mut data).cast::<c_void>(),
        PrivateDriverDataSize: size_of::<T>() as u32,
    };
    let status = unsafe { D3DKMTQueryAdapterInfo(&mut info) };
    if status.0 == 0 {
        Ok(data)
    } else {
        Err(status)
    }
}

fn close(handle: u32) {
    if handle != 0 {
        unsafe {
            let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: handle });
        }
    }
}

fn text(value: &[u16]) -> String {
    let end = value.iter().position(|c| *c == 0).unwrap_or(value.len());
    String::from_utf16_lossy(&value[..end])
}

/// The names of every real graphics card, to choose from.
pub fn names() -> Vec<String> {
    let mut names: Vec<String> = every_adapter()
        .into_iter()
        .map(|adapter| adapter.name)
        // Windows' own stand-in for when there is no card.
        .filter(|name| !name.is_empty() && !name.starts_with("Microsoft Basic"))
        .collect();
    names.sort();
    names.dedup();
    names
}

fn every_adapter() -> Vec<Adapter> {
    let mut adapters = [D3DKMT_ADAPTERINFO::default(); 16];
    let mut list = D3DKMT_ENUMADAPTERS2 {
        NumAdapters: adapters.len() as u32,
        pAdapters: adapters.as_mut_ptr(),
    };
    if unsafe { D3DKMTEnumAdapters2(&mut list) }.0 != 0 {
        return Vec::new();
    }
    let mut found = Vec::new();
    for info in &adapters[..adapters.len().min(list.NumAdapters as usize)] {
        let registry =
            query::<D3DKMT_ADAPTERREGISTRYINFO>(info.hAdapter, KMTQAITYPE_ADAPTERREGISTRYINFO);
        let segments = query::<D3DKMT_SEGMENTSIZEINFO>(info.hAdapter, KMTQAITYPE_GETSEGMENTSIZE)
            .unwrap_or_default();
        // The type is a set of flags, read here as one number.
        let flags = query::<u32>(info.hAdapter, KMTQAITYPE_ADAPTERTYPE).unwrap_or_default();
        close(info.hAdapter);
        found.push(Adapter {
            name: registry
                .map(|r| {
                    // Copied out because the original may not be aligned.
                    let name = r.AdapterString;
                    text(&name)
                })
                .unwrap_or_default(),
            luid: info.AdapterLuid,
            dedicated: segments.DedicatedVideoMemorySize,
            shared: segments.SharedSystemMemorySize,
            integrated: flags & HYBRID_INTEGRATED != 0,
        });
    }
    found
}

fn from_driver(filter: &str) -> Option<Adapter> {
    let mut best: Option<Adapter> = None;
    for candidate in every_adapter() {
        if !candidate.name.to_lowercase().contains(filter) {
            continue;
        }
        // Most dedicated memory, then one with a name, then most shared.
        let rank = |a: &Adapter| (a.dedicated, !a.name.is_empty(), a.shared);
        if best.as_ref().is_none_or(|b| rank(&candidate) > rank(b)) {
            best = Some(candidate);
        }
    }
    // Leftover entries can keep their memory size but lose their name. Those
    // are ambiguous, so let DXGI decide instead.
    best.filter(|a| !a.name.is_empty())
}

fn from_dxgi(filter: &str) -> Option<Adapter> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut best: Option<Adapter> = None;
    let mut index = 0;
    while let Ok(adapter) = unsafe { factory.EnumAdapters(index) } {
        index += 1;
        let Ok(description) = (unsafe { adapter.GetDesc() }) else {
            continue;
        };
        let candidate = Adapter {
            name: text(&description.Description),
            luid: description.AdapterLuid,
            dedicated: description.DedicatedVideoMemory as u64,
            shared: description.SharedSystemMemory as u64,
            integrated: false,
        };
        if !filter.is_empty() {
            if candidate.name.to_lowercase().contains(filter) {
                return Some(candidate);
            }
        } else if best
            .as_ref()
            .is_none_or(|b| candidate.dedicated > b.dedicated)
        {
            best = Some(candidate);
        }
    }
    best
}

/// Remembers the chosen card, and looks again once a minute.
#[derive(Default)]
pub struct Selection {
    current: Option<Adapter>,
    next_check: Option<Instant>,
    last_luid: Option<LUID>,
    /// Set when the card got a new identity, such as after a driver restart.
    /// Existing counters may keep pointing at the old one.
    pub changed: bool,
}

impl Selection {
    pub fn get(&mut self, settings: &Settings, now: Instant) -> Option<&Adapter> {
        if self.next_check.is_none_or(|at| now >= at) {
            let filter = settings.gpu_adapter.to_lowercase();
            self.current = from_driver(&filter).or_else(|| from_dxgi(&filter));
            let delay = match &self.current {
                Some(adapter) => {
                    if self.last_luid.is_some_and(|last| last != adapter.luid) {
                        self.changed = true;
                    }
                    self.last_luid = Some(adapter.luid);
                    60
                }
                None => 5,
            };
            self.next_check = Some(now + Duration::from_secs(delay));
        }
        self.current.as_ref()
    }

    /// The name used to match HWiNFO readings. Empty accepts any card, which is
    /// only safe if Windows never listed one.
    pub fn name(&mut self, settings: &Settings, now: Instant) -> Option<String> {
        if let Some(adapter) = self.get(settings, now) {
            return Some(adapter.name.clone());
        }
        (settings.gpu_adapter.is_empty() && self.last_luid.is_none()).then(String::new)
    }

    pub fn invalidate(&mut self) {
        self.current = None;
        self.next_check = None;
    }
}

/// The driver's own temperature reading.
#[derive(Default)]
pub struct Thermometer {
    handle: u32,
    luid: LUID,
    failures: u32,
    next_attempt: Option<Instant>,
}

impl Thermometer {
    pub fn read(&mut self, adapter: &Adapter, now: Instant) -> Option<f64> {
        if self.luid != adapter.luid {
            self.release();
            self.luid = adapter.luid;
            self.failures = 0;
            self.next_attempt = None;
        }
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
        match query::<D3DKMT_ADAPTER_PERFDATA>(self.handle, KMTQAITYPE_ADAPTERPERFDATA) {
            // Tenths of a degree. Zero means the driver has no reading.
            Ok(data) if (1..=2000).contains(&{ data.Temperature }) => {
                self.failures = 0;
                Some(f64::from(data.Temperature) / 10.0)
            }
            result => {
                let unsupported = match result {
                    Ok(_) => true,
                    Err(status) => {
                        status == STATUS_NOT_IMPLEMENTED || status == STATUS_NOT_SUPPORTED
                    }
                };
                self.postpone(unsupported, now);
                None
            }
        }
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

impl Drop for Thermometer {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn formats_the_counter_key() {
        let adapter = Adapter {
            luid: LUID {
                LowPart: 0x1A2B,
                HighPart: 0,
            },
            ..Adapter::default()
        };
        assert_eq!(adapter.counter_key(), "luid_0x00000000_0x00001a2b");
    }

    #[test]
    fn integrated_cards_use_shared_memory() {
        let auto = Settings::default();
        let card = |dedicated, shared| Adapter {
            dedicated,
            shared,
            ..Adapter::default()
        };
        assert!(!card(8 * GIB, 12 * GIB).uses_shared_memory(&auto));
        assert!(card(128 << 20, 12 * GIB).uses_shared_memory(&auto));
        assert!(card(0, 12 * GIB).uses_shared_memory(&auto));
        assert!(!card(0, 0).uses_shared_memory(&auto));
        let forced = Settings {
            gpu_memory_mode: GpuMemoryMode::Shared,
            ..auto
        };
        assert!(card(8 * GIB, 12 * GIB).uses_shared_memory(&forced));
    }
}
