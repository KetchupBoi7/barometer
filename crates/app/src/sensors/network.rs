//! Traffic of the PC's network adapters, and whether one of them is a VPN.

use std::time::Instant;

use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, IF_TYPE_IEEE80211, IF_TYPE_PPP, IF_TYPE_SOFTWARE_LOOPBACK,
    IF_TYPE_TUNNEL, MIB_IF_ROW2, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

use barometer_core::explain::Missing;
use barometer_core::metrics::{Network, Snapshot};
use barometer_core::reading::{Reading, Value};

use super::Needs;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adapter {
    id: u64,
    /// As the user sees it, such as `Wi-Fi`.
    pub name: String,
    pub description: String,
    pub physical: bool,
    pub up: bool,
    kind: u32,
    received: u64,
    sent: u64,
}

impl Adapter {
    fn matches(&self, wanted: &str) -> bool {
        let has = |text: &str| text.to_lowercase().contains(&wanted.to_lowercase());
        has(&self.name) || has(&self.description)
    }

    pub fn is_wifi(&self) -> bool {
        self.kind == IF_TYPE_IEEE80211 && self.physical
    }

    /// Windows doesn't know what a VPN is, so this goes by type and by name.
    fn is_vpn(&self) -> bool {
        const NAMES: [&str; 25] = [
            "vpn",
            "wireguard",
            "wintun",
            "tap-windows",
            "tailscale",
            "zerotier",
            "nordlynx",
            "proton",
            "mullvad",
            "anyconnect",
            "cisco secure client",
            "fortinet",
            "pangp",
            "globalprotect",
            "juniper",
            "pulse secure",
            "ivanti",
            "check point",
            "sonicwall",
            "cloudflare",
            "hamachi",
            "surfshark",
            "windscribe",
            "netbird",
            "softether",
        ];
        const NOT: [&str; 4] = ["teredo", "isatap", "6to4", "ip-https"];
        let text = format!("{} {}", self.name, self.description).to_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
        if !self.up || self.physical || has(&NOT) {
            return false;
        }
        [IF_TYPE_PPP, IF_TYPE_TUNNEL].contains(&self.kind) || has(&NAMES)
    }
}

#[derive(Default)]
pub struct Counters {
    before: Option<(Instant, Vec<Adapter>)>,
    now: Option<(Instant, Vec<Adapter>)>,
}

impl Counters {
    pub fn read(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        let rates = needs.has(Reading::NetDown) || needs.has(Reading::NetUp);
        if !rates && !needs.has(Reading::Vpn) {
            *self = Self::default();
            return;
        }
        self.update(adapters(), now);
        let usual = &needs.settings.network_adapter;
        snapshot.network = self.rates(usual);
        for reading in [Reading::NetDown, Reading::NetUp] {
            for slot in needs.of(reading) {
                let wanted = if slot.source.is_empty() {
                    if snapshot.network.is_some() {
                        continue;
                    }
                    usual
                } else {
                    &slot.source
                };
                let value = self.rates(wanted).map(|rates| {
                    Value::number(match reading {
                        Reading::NetDown => rates.down,
                        _ => rates.up,
                    })
                });
                let value = value.ok_or_else(|| self.why(wanted));
                snapshot.more.insert(slot.clone(), value);
            }
        }
        if needs.has(Reading::Vpn) {
            let vpn = self.adapters().iter().find(|adapter| adapter.is_vpn());
            let value = match vpn {
                Some(vpn) => Value::flag(true).named(&vpn.name),
                None => Value::flag(false),
            };
            snapshot.more.insert(Reading::Vpn.into(), Ok(value));
        }
    }

    fn adapters(&self) -> &[Adapter] {
        self.now.as_ref().map_or(&[], |(_, adapters)| adapters)
    }

    fn why(&self, wanted: &str) -> Missing {
        if self.before.is_none() {
            Missing::Waiting
        } else if wanted.is_empty() || self.adapters().iter().any(|a| a.matches(wanted)) {
            Missing::Idle("The network isn't connected.")
        } else {
            Missing::NoHardware("network adapter with that name")
        }
    }

    fn update(&mut self, adapters: Vec<Adapter>, now: Instant) {
        self.before = self.now.replace((now, adapters));
    }

    /// Of the adapters with this name, or of all physical ones: virtual ones
    /// repeat the same traffic.
    fn rates(&self, wanted: &str) -> Option<Network> {
        let ((before, old), (now, new)) = (self.before.as_ref()?, self.now.as_ref()?);
        let seconds = now.saturating_duration_since(*before).as_secs_f64();
        let mut changes = new
            .iter()
            .filter(|adapter| adapter.up)
            .filter(|adapter| match wanted {
                "" => adapter.physical,
                _ => adapter.matches(wanted),
            })
            .filter_map(|adapter| {
                // New or reset adapters only set a starting point.
                let old = old.iter().find(|old| old.id == adapter.id)?;
                let received = adapter.received.checked_sub(old.received)?;
                Some((received, adapter.sent.checked_sub(old.sent)?))
            });
        let first = changes.next()?;
        let (down, up) = changes.fold(first, |a, b| (a.0 + b.0, a.1 + b.1));
        (seconds >= 0.2).then_some(Network {
            down: down as f64 / seconds,
            up: up as f64 / seconds,
        })
    }
}

fn text(words: &[u16]) -> String {
    let end = words.iter().position(|c| *c == 0).unwrap_or(words.len());
    String::from_utf16_lossy(&words[..end])
}

fn adapter(row: &MIB_IF_ROW2) -> Adapter {
    const HARDWARE: u8 = 1;
    const FILTER: u8 = 2;
    Adapter {
        id: unsafe { row.InterfaceLuid.Value },
        name: text(&row.Alias),
        description: text(&row.Description),
        physical: row.InterfaceAndOperStatusFlags._bitfield & (HARDWARE | FILTER) == HARDWARE,
        up: row.OperStatus == IfOperStatusUp,
        kind: row.Type,
        received: row.InOctets,
        sent: row.OutOctets,
    }
}

/// Everything except loopback and the filters that Windows lists as adapters.
pub fn adapters() -> Vec<Adapter> {
    const FILTER: u8 = 2;
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    unsafe {
        if GetIfTable2(&mut table).is_err() || table.is_null() {
            return Vec::new();
        }
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let adapters = rows
            .iter()
            .filter(|row| row.Type != IF_TYPE_SOFTWARE_LOOPBACK)
            .filter(|row| row.InterfaceAndOperStatusFlags._bitfield & FILTER == 0)
            .map(adapter)
            .collect();
        FreeMibTable(table.cast());
        adapters
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(id: u64, received: u64, sent: u64) -> Adapter {
        Adapter {
            id,
            name: format!("Ethernet {id}"),
            physical: true,
            up: true,
            received,
            sent,
            ..Adapter::default()
        }
    }

    #[test]
    fn rates_need_a_baseline_and_ignore_resets() {
        let start = Instant::now();
        let mut counters = Counters::default();
        let mut rates = |adapters: Vec<Adapter>, seconds, wanted: &str| {
            counters.update(adapters, start + Duration::from_secs(seconds));
            counters.rates(wanted).map(|n| (n.down, n.up))
        };
        assert_eq!(rates(vec![at(1, 100, 10)], 0, ""), None);
        assert_eq!(rates(vec![at(1, 2100, 1010)], 2, ""), Some((1000.0, 500.0)));
        // Adapter 1 restarted and adapter 2 just appeared.
        let two = |a: u64, b: u64| vec![at(1, a, 5), at(2, b, 9999)];
        assert_eq!(rates(two(5, 9999), 3, ""), None);
        assert_eq!(rates(two(6, 9999), 4, ""), Some((1.0, 0.0)));
        assert_eq!(rates(two(8, 9999), 5, "ethernet 2"), Some((0.0, 0.0)));
        assert_eq!(rates(two(8, 9999), 6, "wi-fi"), None);
    }

    #[test]
    fn recognizes_vpns() {
        let vpn = |name: &str, kind, physical, up| {
            Adapter {
                name: name.into(),
                kind,
                physical,
                up,
                ..Adapter::default()
            }
            .is_vpn()
        };
        assert!(vpn("Office", IF_TYPE_PPP, false, true));
        assert!(vpn("WireGuard Tunnel", 53, false, true));
        assert!(!vpn("WireGuard Tunnel", 53, false, false));
        assert!(!vpn(
            "Teredo Tunneling Pseudo-Interface",
            IF_TYPE_TUNNEL,
            false,
            true
        ));
        assert!(!vpn("vEthernet (Default Switch)", 6, false, true));
        assert!(!vpn("Wi-Fi", IF_TYPE_IEEE80211, true, true));
    }

    #[test]
    fn lists_the_adapters_of_this_pc() {
        for adapter in adapters() {
            assert!(!adapter.name.is_empty(), "{adapter:?}");
        }
    }
}
