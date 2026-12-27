//! Download and upload rates across the PC's physical network adapters.

use std::collections::HashMap;
use std::time::Instant;

use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

use barometer_core::metrics::Network;

/// Bytes received and sent, by adapter.
type Totals = HashMap<u64, (u64, u64)>;

#[derive(Default)]
pub struct Counters {
    previous: Option<(Instant, Totals)>,
}

impl Counters {
    pub fn read(&mut self, now: Instant) -> Option<Network> {
        let Some(totals) = read_totals() else {
            self.previous = None;
            return None;
        };
        self.update(totals, now)
    }

    fn update(&mut self, totals: Totals, now: Instant) -> Option<Network> {
        let previous = self.previous.replace((now, totals));
        let (before, old) = previous?;
        let (_, new) = self.previous.as_ref()?;
        let seconds = now.saturating_duration_since(before).as_secs_f64();
        let mut changes = new.iter().filter_map(|(id, (down, up))| {
            // New or reset adapters only set a starting point.
            let (old_down, old_up) = old.get(id)?;
            Some((down.checked_sub(*old_down)?, up.checked_sub(*old_up)?))
        });
        let first = changes.next()?;
        let (down, up) = changes.fold(first, |a, b| (a.0 + b.0, a.1 + b.1));
        (seconds >= 0.2).then_some(Network {
            down: down as f64 / seconds,
            up: up as f64 / seconds,
        })
    }
}

fn read_totals() -> Option<Totals> {
    const HARDWARE: u8 = 1;
    const FILTER: u8 = 2;
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    unsafe {
        if GetIfTable2(&mut table).is_err() || table.is_null() {
            return None;
        }
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        // Physical adapters only: virtual ones repeat the same traffic.
        let totals = rows
            .iter()
            .filter(|row| {
                row.InterfaceAndOperStatusFlags._bitfield & (HARDWARE | FILTER) == HARDWARE
                    && row.OperStatus == IfOperStatusUp
                    && row.Type != IF_TYPE_SOFTWARE_LOOPBACK
            })
            .map(|row| (row.InterfaceLuid.Value, (row.InOctets, row.OutOctets)))
            .collect();
        FreeMibTable(table.cast());
        Some(totals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn rates_need_a_baseline_and_ignore_resets() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut counters = Counters::default();
        assert_eq!(counters.update(Totals::from([(1, (100, 10))]), start), None);
        assert_eq!(
            counters.update(Totals::from([(1, (2100, 1010))]), after(2)),
            Some(Network {
                down: 1000.0,
                up: 500.0
            })
        );
        // Adapter 1 restarted and adapter 2 just appeared.
        assert_eq!(
            counters.update(Totals::from([(1, (5, 5)), (2, (9999, 9999))]), after(3)),
            None
        );
        assert_eq!(
            counters.update(Totals::from([(1, (6, 5)), (2, (9999, 9999))]), after(4)),
            Some(Network { down: 1.0, up: 0.0 })
        );
    }
}
