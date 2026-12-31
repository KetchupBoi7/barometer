//! GPU usage and memory, from performance counters. Also of AI chips, which
//! Windows counts in the same way.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};

use barometer_core::explain::Missing;
use barometer_core::metrics::{Memory, Snapshot, GIB};
use barometer_core::reading::{Reading, Slot, Value};
use barometer_core::settings::Settings;

use super::adapter::{Adapter, Selection};
use super::pdh::{Counter, Failure, Item, Query};
use super::Needs;

const USAGE: PCWSTR = w!("\\GPU Engine(*)\\Utilization Percentage");
const DEDICATED: PCWSTR = w!("\\GPU Adapter Memory(*)\\Dedicated Usage");
const SHARED: PCWSTR = w!("\\GPU Adapter Memory(*)\\Shared Usage");

const COUNTER_RETRY: Duration = Duration::from_secs(30);
const RECOVERY_DELAY: Duration = Duration::from_secs(1);
const RECOVERY_COOLDOWN: Duration = Duration::from_secs(60);
const FAILURE_LIMIT: u32 = 3;

struct Counters {
    query: Query,
    usage: Option<Counter>,
    dedicated: Option<Counter>,
    shared: Option<Counter>,
}

/// A second usage query, to find out whether the main one has gone stale.
struct Probe {
    query: Query,
    usage: Counter,
    ready_at: Instant,
}

#[derive(Default)]
pub struct Gpu {
    counters: Option<Counters>,
    next_open: Option<Instant>,
    next_recovery: Option<Instant>,
    failures: u32,
    invalid_samples: u32,
    probe: Option<Probe>,
    /// Of the last sample, for every card.
    engines: Option<Items>,
}

enum Usage {
    Percent(f64),
    /// The card has no engines listed: idle, or the counters are stale.
    Absent,
    /// Engines are listed but none has a usable value.
    Invalid,
}

type Items = Result<Vec<Item>, Failure>;

/// The busiest engine, of those with this in their name.
fn usage(items: &Items, adapter: &Adapter, engine: &str) -> Result<Usage, Failure> {
    let items = match items {
        Err(Failure::Empty) => return Ok(Usage::Absent),
        Err(failure) => return Err(*failure),
        Ok(items) => items,
    };
    let key = adapter.counter_key();
    let mut engines: HashMap<String, f64> = HashMap::new();
    let mut listed = false;
    for item in items {
        // Names look like pid_4_luid_0x0_0x1234_phys_0_eng_0_engtype_3D. The
        // same engine is listed once per process.
        let name = item.name.to_ascii_lowercase();
        let Some(at) = name.find(&key) else { continue };
        if !name[at..].contains(engine) {
            continue;
        }
        listed = true;
        if let Some(value) = item.value {
            *engines.entry(name[at..].to_owned()).or_default() += value;
        }
    }
    Ok(match engines.into_values().reduce(f64::max) {
        Some(busiest) => Usage::Percent(busiest.clamp(0.0, 100.0)),
        None if listed => Usage::Invalid,
        None => Usage::Absent,
    })
}

fn memory(items: &Items, adapter: &Adapter) -> Result<Option<f64>, Failure> {
    let items = match items {
        Err(Failure::Empty) => return Ok(None),
        Err(failure) => return Err(*failure),
        Ok(items) => items,
    };
    let key = adapter.counter_key();
    Ok(items
        .iter()
        .filter(|item| item.name.to_ascii_lowercase().contains(&key))
        .filter_map(|item| item.value)
        .reduce(|a, b| a + b))
}

/// Of the memory that this card uses.
fn share(used: f64, total: u64) -> Option<Memory> {
    let (used_gib, total_gib) = (used / GIB, total as f64 / GIB);
    (total > 0).then(|| Memory {
        percent: (used_gib / total_gib * 100.0).clamp(0.0, 100.0),
        used_gib,
        total_gib,
    })
}

impl Gpu {
    /// Opens the counters. Returns true if this call took the first reading:
    /// usage needs two readings a while apart, so there is no value yet.
    pub fn prime(&mut self, now: Instant) -> bool {
        let complete = self
            .counters
            .as_ref()
            .is_some_and(|c| c.usage.is_some() && c.dedicated.is_some() && c.shared.is_some());
        if complete || self.next_open.is_some_and(|at| now < at) {
            return false;
        }
        self.next_open = Some(now + COUNTER_RETRY);
        let mut counters = match self.counters.take() {
            Some(counters) => counters,
            None => match Query::open() {
                Some(query) => Counters {
                    query,
                    usage: None,
                    dedicated: None,
                    shared: None,
                },
                None => return false,
            },
        };
        let mut added = false;
        for (slot, path) in [
            (&mut counters.usage, USAGE),
            (&mut counters.dedicated, DEDICATED),
            (&mut counters.shared, SHARED),
        ] {
            if slot.is_none() {
                *slot = counters.query.add(path);
                added |= slot.is_some();
            }
        }
        if counters.usage.is_none() && counters.dedicated.is_none() && counters.shared.is_none() {
            return false;
        }
        if added {
            let _ = counters.query.collect();
        }
        self.counters = Some(counters);
        added
    }

    pub fn read(
        &mut self,
        snapshot: &mut Snapshot,
        needs: &Needs,
        selection: &mut Selection,
        now: Instant,
    ) {
        let settings = &needs.settings;
        self.engines = None;
        if self.prime(now) {
            return;
        }
        let Some(counters) = &self.counters else {
            return;
        };
        if counters.query.collect().is_err() {
            self.probe = None;
            self.invalid_samples = 0;
            self.record_failure(selection, now);
            return;
        }
        let adapter = selection.get(settings, now).cloned();
        if std::mem::take(&mut selection.changed) {
            self.reopen(selection, now);
            return;
        }
        let Some(adapter) = adapter else {
            return;
        };
        let (usage_counter, dedicated, shared) =
            (counters.usage, counters.dedicated, counters.shared);
        let use_shared = adapter.uses_shared_memory(settings);
        let (memory_counter, total) = if use_shared {
            (shared, adapter.shared)
        } else {
            (dedicated, adapter.dedicated)
        };

        snapshot.card.clone_from(&adapter.name);
        let used = memory_counter.map_or(Ok(None), |c| memory(&c.items(), &adapter));
        if let Ok(Some(used)) = used {
            snapshot.vram = share(used, total);
        }
        let engines = usage_counter.map(Counter::items);
        if let Some(engines) = &engines {
            let memories = [dedicated, shared];
            read_others(snapshot, needs, selection, &adapter, engines, memories);
        }
        let usage = engines.as_ref().map(|items| usage(items, &adapter, ""));
        self.engines = engines;
        match usage {
            Some(Ok(Usage::Percent(percent))) => snapshot.gpu = Some(percent),
            // Its memory counter works, so the card is there and just idle.
            Some(Ok(Usage::Absent)) if snapshot.vram.is_some() => snapshot.gpu = Some(0.0),
            _ => {}
        }

        let broken = matches!(usage, Some(Err(Failure::Broken(_))))
            || matches!(used, Err(Failure::Broken(_)));
        if broken {
            self.probe = None;
            self.invalid_samples = 0;
            self.record_failure(selection, now);
            return;
        }
        self.failures = 0;
        if matches!(usage, Some(Ok(Usage::Invalid))) && snapshot.vram.is_some() {
            self.check_invalid_usage(&adapter, settings, selection, now);
        } else {
            self.probe = None;
            self.invalid_samples = 0;
        }
        if memory_counter.is_some() && total > 0 && matches!(used, Ok(None)) {
            self.check_missing_card(&adapter, use_shared, selection, now);
        }
    }

    /// How busy any card was in the last sample, in percent.
    pub fn busy(&self, adapter: &Adapter) -> Option<f64> {
        match usage(self.engines.as_ref()?, adapter, "") {
            Ok(Usage::Percent(percent)) => Some(percent),
            Ok(Usage::Absent) => Some(0.0),
            Ok(Usage::Invalid) | Err(_) => None,
        }
    }

    fn may_recover(&self, now: Instant) -> bool {
        self.next_recovery.is_none_or(|at| now >= at)
    }

    fn record_failure(&mut self, selection: &mut Selection, now: Instant) {
        self.failures = (self.failures + 1).min(FAILURE_LIMIT);
        if self.failures == FAILURE_LIMIT && self.may_recover(now) {
            self.reopen(selection, now);
        }
    }

    fn reopen(&mut self, selection: &mut Selection, now: Instant) {
        self.probe = None;
        self.counters = None;
        self.invalid_samples = 0;
        self.failures = 0;
        selection.invalidate();
        self.next_open = Some(now + RECOVERY_DELAY);
        self.next_recovery = Some(now + RECOVERY_COOLDOWN);
    }

    /// Reopens the counters only if a fresh query can see the card. A card that
    /// is powered down is missing from both.
    fn check_missing_card(
        &mut self,
        adapter: &Adapter,
        shared: bool,
        selection: &mut Selection,
        now: Instant,
    ) {
        if !self.may_recover(now) {
            return;
        }
        self.next_recovery = Some(now + RECOVERY_COOLDOWN);
        let visible = Query::open().is_some_and(|query| {
            query
                .add(if shared { SHARED } else { DEDICATED })
                .filter(|_| query.collect().is_ok())
                .is_some_and(|counter| matches!(memory(&counter.items(), adapter), Ok(Some(_))))
        });
        if visible {
            self.reopen(selection, now);
        }
    }

    /// The same check for usage, which needs a second reading later.
    fn check_invalid_usage(
        &mut self,
        adapter: &Adapter,
        settings: &Settings,
        selection: &mut Selection,
        now: Instant,
    ) {
        self.invalid_samples = (self.invalid_samples + 1).min(FAILURE_LIMIT);
        if let Some(probe) = &self.probe {
            if now < probe.ready_at {
                return;
            }
            let works = probe.query.collect().is_ok()
                && matches!(
                    usage(&probe.usage.items(), adapter, ""),
                    Ok(Usage::Percent(_))
                );
            self.probe = None;
            if works {
                self.reopen(selection, now);
            }
            return;
        }
        if self.invalid_samples < FAILURE_LIMIT || !self.may_recover(now) {
            return;
        }
        self.next_recovery = Some(now + RECOVERY_COOLDOWN);
        self.probe = Query::open().and_then(|query| {
            let usage = query.add(USAGE)?;
            query.collect().ok()?;
            Some(Probe {
                query,
                usage,
                ready_at: now + Duration::from_secs(settings.update_interval as u64),
            })
        });
    }
}

/// Other cards than the chosen one, video, and the AI chip.
fn read_others(
    snapshot: &mut Snapshot,
    needs: &Needs,
    selection: &Selection,
    chosen: &Adapter,
    engines: &Items,
    [dedicated, shared]: [Option<Counter>; 2],
) {
    let find = |slot: &Slot| match slot.source.as_str() {
        "" => Ok(chosen),
        name => selection
            .other(name)
            .ok_or_else(|| Missing::NoCard(name.into())),
    };
    let busy = |adapter: &Adapter, engine: &str| match usage(engines, adapter, engine) {
        Ok(Usage::Percent(percent)) => Ok(Value::number(percent).named(&adapter.name)),
        // Engines that nothing uses aren't listed.
        Ok(Usage::Absent) => Ok(Value::number(0.0).named(&adapter.name)),
        Ok(Usage::Invalid) | Err(_) => Err(Missing::Waiting),
    };
    for (reading, engine) in [
        (Reading::GpuUse, ""),
        (Reading::GpuEncode, "videoencode"),
        (Reading::GpuDecode, "videodecode"),
    ] {
        for slot in needs.of(reading) {
            if reading == Reading::GpuUse && slot.source.is_empty() {
                continue;
            }
            let value = find(slot).and_then(|adapter| busy(adapter, engine));
            snapshot.more.insert(slot.clone(), value);
        }
    }
    for slot in needs.of(Reading::Vram).filter(|s| !s.source.is_empty()) {
        let value = find(slot).and_then(|adapter| {
            let (counter, total) = if adapter.uses_shared_memory(&needs.settings) {
                (shared, adapter.shared)
            } else {
                (dedicated, adapter.dedicated)
            };
            counter
                .and_then(|c| memory(&c.items(), adapter).ok().flatten())
                .and_then(|used| share(used, total))
                .map(|memory| Value::from(memory).named(&adapter.name))
                .ok_or(Missing::NotReported)
        });
        snapshot.more.insert(slot.clone(), value);
    }
    if needs.has(Reading::NpuUse) {
        let chip = selection.all().iter().find(|a| a.compute_only);
        let value = chip
            .ok_or(Missing::NoHardware("AI chip"))
            .and_then(|chip| busy(chip, ""));
        snapshot.more.insert(Reading::NpuUse.into(), value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::LUID;

    #[test]
    fn adds_up_processes_and_takes_the_busiest_engine() {
        let item = |name: &str, value: f64| Item {
            name: format!("pid_{name}"),
            value: Some(value),
        };
        let engines: Items = Ok(vec![
            item("1_luid_0x00000000_0x0000AAAA_phys_0_eng_0_engtype_3D", 20.0),
            item("2_luid_0x00000000_0x0000AAAA_phys_0_eng_0_engtype_3D", 15.0),
            item(
                "2_luid_0x00000000_0x0000AAAA_phys_0_eng_5_engtype_VideoEncode",
                7.0,
            ),
            item("2_luid_0x00000000_0x0000BBBB_phys_0_eng_0_engtype_3D", 90.0),
        ]);
        let card = |low| Adapter {
            luid: LUID {
                LowPart: low,
                HighPart: 0,
            },
            ..Adapter::default()
        };
        let percent = |low, engine| match usage(&engines, &card(low), engine) {
            Ok(Usage::Percent(percent)) => Some(percent),
            _ => None,
        };
        assert_eq!(percent(0xAAAA, ""), Some(35.0));
        assert_eq!(percent(0xAAAA, "videoencode"), Some(7.0));
        assert_eq!(percent(0xBBBB, ""), Some(90.0));
        assert_eq!(percent(0xBBBB, "videodecode"), None);
        let half = share(4.0 * GIB, 8 << 30).unwrap();
        assert_eq!((half.percent, half.used_gib), (50.0, 4.0));
        assert!(share(1.0, 0).is_none());
    }
}
