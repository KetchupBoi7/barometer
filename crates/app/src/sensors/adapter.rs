//! Finds the graphics cards and AI chips, and chooses one.

use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};

use windows::core::s;
use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::Foundation::{LUID, NTSTATUS};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

use barometer_core::settings::{GpuMemoryMode, Settings};

use crate::library::Library;

// Flags of an adapter's type.
const SOFTWARE: u32 = 1 << 2;
const HYBRID_INTEGRATED: u32 = 1 << 5;
const INDIRECT_DISPLAY: u32 = 1 << 6;
const COMPUTE_ONLY: u32 = 1 << 11;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adapter {
    pub name: String,
    pub luid: LUID,
    pub dedicated: u64,
    pub shared: u64,
    pub integrated: bool,
    /// Computes but doesn't draw: an AI chip.
    pub compute_only: bool,
    /// Only a program, or a screen on the network.
    pub made_up: bool,
}

impl Adapter {
    /// The identity as one number.
    pub fn id(&self) -> u64 {
        (u64::from(self.luid.HighPart as u32) << 32) | u64::from(self.luid.LowPart)
    }

    /// A graphics card that someone could hold in their hands.
    pub fn is_card(&self) -> bool {
        !self.name.is_empty() && !self.compute_only && !self.made_up && !self.stands_in()
    }

    /// Windows' own, for when there is no card or no driver for it. It has no
    /// readings.
    fn stands_in(&self) -> bool {
        self.name.starts_with("Microsoft Basic")
    }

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

    pub fn looks_integrated(&self) -> bool {
        // Some drivers don't say so, but reserve a little memory from a much
        // larger shared pool.
        self.integrated
            || self.dedicated == 0
            || (self.dedicated <= 512 * 1024 * 1024 && self.shared > self.dedicated)
    }
}

pub fn query<T: Default>(handle: u32, kind: KMTQUERYADAPTERINFOTYPE) -> Result<T, NTSTATUS> {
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

pub fn close(handle: u32) {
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
        .filter(Adapter::is_card)
        .map(|adapter| adapter.name)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Opens every adapter. AI chips are only listed by newer versions of Windows.
fn open_all(adapters: &mut [D3DKMT_ADAPTERINFO]) -> usize {
    #[repr(C)]
    struct List {
        filter: u64,
        count: u32,
        adapters: *mut D3DKMT_ADAPTERINFO,
    }
    type Enumerate = unsafe extern "system" fn(*mut List) -> NTSTATUS;
    const COMPUTE_ONLY_TOO: u64 = 1;
    let newer: Option<Enumerate> = Library::system("gdi32.dll")
        .and_then(|library| unsafe { library.function(s!("D3DKMTEnumAdapters3")) });
    if let Some(enumerate) = newer {
        let mut list = List {
            filter: COMPUTE_ONLY_TOO,
            count: adapters.len() as u32,
            adapters: adapters.as_mut_ptr(),
        };
        if unsafe { enumerate(&mut list) }.0 == 0 {
            return adapters.len().min(list.count as usize);
        }
    }
    let mut list = D3DKMT_ENUMADAPTERS2 {
        NumAdapters: adapters.len() as u32,
        pAdapters: adapters.as_mut_ptr(),
    };
    if unsafe { D3DKMTEnumAdapters2(&mut list) }.0 != 0 {
        return 0;
    }
    adapters.len().min(list.NumAdapters as usize)
}

pub fn every_adapter() -> Vec<Adapter> {
    let mut adapters = [D3DKMT_ADAPTERINFO::default(); 16];
    let count = open_all(&mut adapters);
    let mut found = Vec::new();
    for info in &adapters[..count] {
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
            compute_only: flags & COMPUTE_ONLY != 0,
            made_up: flags & (SOFTWARE | INDIRECT_DISPLAY) != 0,
        });
    }
    found
}

/// The best card whose name contains `filter`, in lower case.
fn from_driver<'a>(all: &'a [Adapter], filter: &str) -> Option<&'a Adapter> {
    let mut best: Option<&Adapter> = None;
    for candidate in all {
        let suits = candidate.name.to_lowercase().contains(filter);
        if !suits || candidate.compute_only || candidate.made_up || candidate.stands_in() {
            continue;
        }
        // Most dedicated memory, then one with a name, then most shared.
        let rank = |a: &Adapter| (a.dedicated, !a.name.is_empty(), a.shared);
        if best.is_none_or(|b| rank(candidate) > rank(b)) {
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
            ..Adapter::default()
        };
        if candidate.stands_in() {
            continue;
        }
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
    all: Vec<Adapter>,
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
            self.all = every_adapter();
            self.current = from_driver(&self.all, &filter)
                .cloned()
                .or_else(|| from_dxgi(&filter));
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

    /// Everything that Windows listed last time.
    pub fn all(&self) -> &[Adapter] {
        &self.all
    }

    /// Another card than the chosen one, by a part of its name.
    pub fn other(&self, name: &str) -> Option<&Adapter> {
        from_driver(&self.all, &name.to_lowercase())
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
    fn a_stand_in_is_no_card() {
        let named = |name: &str, dedicated| Adapter {
            name: name.into(),
            dedicated,
            shared: 8 * GIB,
            ..Adapter::default()
        };
        let stand_in = named("Microsoft Basic Render Driver", 2 * GIB);
        assert!(!stand_in.is_card());
        assert_eq!(from_driver(std::slice::from_ref(&stand_in), ""), None);
        let all = [stand_in, named("Intel(R) UHD Graphics", 128 << 20)];
        assert_eq!(from_driver(&all, ""), Some(&all[1]));
        assert_eq!(from_driver(&all, "microsoft"), None);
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
