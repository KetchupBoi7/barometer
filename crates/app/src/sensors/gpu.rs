//! GPU usage and memory, from performance counters.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};

use barometer_core::metrics::{Memory, Snapshot, GIB};
use barometer_core::settings::Settings;

use super::adapter::{Adapter, Selection};
use super::pdh::{Counter, Failure, Query};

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
}

enum Usage {
    Percent(f64),
    /// The card has no engines listed: idle, or the counters are stale.
    Absent,
    /// Engines are listed but none has a usable value.
    Invalid,
}

fn read_usage(counter: Counter, adapter: &Adapter) -> Result<Usage, Failure> {
    let items = match counter.items() {
        Err(Failure::Empty) => return Ok(Usage::Absent),
        other => other?,
    };
    let key = adapter.counter_key();
    let mut engines: HashMap<String, f64> = HashMap::new();
    let mut listed = false;
    for item in items {
        // Names look like pid_4_luid_0x0_0x1234_phys_0_eng_0_engtype_3D. The
        // same engine is listed once per process.
        let name = item.name.to_ascii_lowercase();
        let Some(at) = name.find(&key) else { continue };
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

fn read_memory(counter: Counter, adapter: &Adapter) -> Result<Option<f64>, Failure> {
    let items = match counter.items() {
        Err(Failure::Empty) => return Ok(None),
        other => other?,
    };
    let key = adapter.counter_key();
    Ok(items
        .into_iter()
        .filter(|item| item.name.to_ascii_lowercase().contains(&key))
        .filter_map(|item| item.value)
        .reduce(|a, b| a + b))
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
        settings: &Settings,
        selection: &mut Selection,
        now: Instant,
    ) {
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

        let used = memory_counter.map_or(Ok(None), |c| read_memory(c, &adapter));
        if let Ok(Some(used)) = used {
            if total > 0 {
                let (used_gib, total_gib) = (used / GIB, total as f64 / GIB);
                snapshot.vram = Some(Memory {
                    percent: (used_gib / total_gib * 100.0).clamp(0.0, 100.0),
                    used_gib,
                    total_gib,
                });
            }
        }
        let usage = usage_counter.map(|c| read_usage(c, &adapter));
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
                .is_some_and(|counter| matches!(read_memory(counter, adapter), Ok(Some(_))))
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
                && matches!(read_usage(probe.usage, adapter), Ok(Usage::Percent(_)));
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
