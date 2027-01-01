//! Text shown in the widget. Independent of the system locale.

use crate::explain::Missing;
use crate::lang::tr;
use crate::metrics::Memory;
use crate::reading::{Group, Kind, Reading, Value};

pub const NO_PERCENT: &str = "--%";
pub const NO_CAPACITY: &str = "--/--G";
pub const NO_USED: &str = "--G";
pub const BYTE_UNITS: [&str; 3] = [" KB/s", " MB/s", " GB/s"];
pub const BIT_UNITS: [&str; 3] = [" Kbps", " Mbps", " Gbps"];
/// For narrow taskbars, where the unit itself has no room.
pub const SHORT_UNITS: [&str; 3] = ["K", "M", "G"];

/// How numbers are written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Units {
    pub fahrenheit: bool,
    /// One digit after the point for percentages, degrees and watts.
    pub decimals: bool,
    /// Network speed in bits.
    pub bits: bool,
}

impl Units {
    pub fn degrees(self, celsius: f64) -> f64 {
        if self.fahrenheit {
            celsius * 1.8 + 32.0
        } else {
            celsius
        }
    }
}

fn fixed(value: f64, decimals: bool) -> String {
    // Halves round away from zero, unlike `format!`.
    let scaled = (value.abs() * if decimals { 10.0 } else { 1.0 }).round() as i64;
    let sign = if value < 0.0 && scaled != 0 { "-" } else { "" };
    if decimals {
        format!("{sign}{}.{}", scaled / 10, scaled % 10)
    } else {
        format!("{sign}{scaled}")
    }
}

pub fn percent(value: Option<f64>, units: Units) -> String {
    value.map_or_else(
        || NO_PERCENT.into(),
        |v| format!("{:.*}%", usize::from(units.decimals), v.clamp(0.0, 100.0)),
    )
}

/// From degrees Celsius.
pub fn temperature(value: Option<f64>, units: Units) -> String {
    let unit = if units.fahrenheit { 'F' } else { 'C' };
    value.map_or_else(
        || format!("--°{unit}"),
        |v| format!("{}°{unit}", fixed(units.degrees(v), units.decimals)),
    )
}

/// Such as `512 MB`, `12.3 GB` or `1.8 TB`.
pub fn size(gib: f64) -> String {
    match gib.abs() {
        size if size < 0.995 => format!("{} MB", fixed(gib * 1024.0, false)),
        size if size < 99.95 => format!("{} GB", fixed(gib, true)),
        size if size < 999.5 => format!("{} GB", fixed(gib, false)),
        _ => format!("{} TB", fixed(gib / 1024.0, true)),
    }
}

/// Such as `3:05` for hours and minutes, or `2d 5h`.
pub fn duration(seconds: f64) -> String {
    let minutes = (seconds.max(0.0) / 60.0) as u64;
    let (days, hours) = (minutes / 1440, minutes / 60 % 24);
    if days > 0 {
        format!("{days}d {hours}h")
    } else {
        format!("{hours}:{:02}", minutes % 60)
    }
}

/// A number whose size isn't known beforehand, with three digits or so.
fn other(number: f64, unit: &str) -> String {
    let number = match number.abs() {
        size if size < 9.995 => format!("{number:.2}"),
        size if size < 99.95 => format!("{number:.1}"),
        _ => format!("{number:.0}"),
    };
    if unit.is_empty() || unit == "%" || unit.starts_with('°') {
        format!("{number}{unit}")
    } else {
        format!("{number} {unit}")
    }
}

/// Any reading, in the form that the widget shows. `None` is unavailable.
pub fn value(reading: Reading, value: Option<&Value>, units: Units) -> String {
    let kind = value.and_then(|v| v.kind).unwrap_or(reading.kind());
    let number = value.map(|v| v.number).filter(|n| n.is_finite());
    match kind {
        Kind::Percent | Kind::Memory => return percent(number, units),
        Kind::Temperature => return temperature(number, units),
        Kind::Extra => return String::new(),
        _ => {}
    }
    let (Some(value), Some(number)) = (value, number) else {
        // The unit tells several readings of one thing apart.
        let text = match kind {
            Kind::Frequency => "-- GHz",
            Kind::Power => "-- W",
            Kind::Fan => "-- rpm",
            Kind::Delay => "-- ms",
            _ => "--",
        };
        return text.into();
    };
    match kind {
        // Always gigahertz, so that the width stays the same.
        Kind::Frequency => format!("{:.2} GHz", number / 1000.0),
        Kind::Power => format!("{} W", fixed(number, units.decimals)),
        Kind::Size => size(number),
        Kind::Rate => {
            let bits = units.bits && reading.about().group == Group::Network;
            network_rate(Some(number), bits, false)
        }
        Kind::Fan => format!("{number:.0} rpm"),
        Kind::Frames => format!("{number:.0}"),
        Kind::Delay => format!("{number:.0} ms"),
        Kind::Duration => duration(number),
        Kind::Flag => {
            let (on, off) = flag(reading);
            tr(if value.is_on() { on } else { off }).into()
        }
        Kind::Text => value.text.clone(),
        Kind::Other => other(number, &value.unit),
        Kind::Percent | Kind::Memory | Kind::Temperature | Kind::Extra => String::new(),
    }
}

/// What a reading says that only has two states.
fn flag(reading: Reading) -> (&'static str, &'static str) {
    match reading {
        Reading::CpuSlowed | Reading::CardLost | Reading::RestartNeeded => ("yes", "no"),
        _ => ("on", "off"),
    }
}

/// Stands in for the readings of a graphics card that sleeps, so that it
/// doesn't look like a problem.
pub const ASLEEP: &str = "Zz";

/// What stands where a reading has no value.
pub fn missing(reading: Reading, why: Option<&Missing>, units: Units) -> String {
    match why {
        Some(Missing::CardAsleep) => ASLEEP.into(),
        _ => value(reading, None, units),
    }
}

/// Texts to reserve room for, with every digit written as 8, so changing
/// readings never move the columns.
pub fn widest(reading: Reading, now: Option<&Value>, units: Units) -> Vec<String> {
    let kind = now.and_then(|v| v.kind).unwrap_or(reading.kind());
    let list = |texts: &[&str]| texts.iter().map(ToString::to_string).collect();
    match kind {
        Kind::Percent | Kind::Memory => list(if units.decimals {
            &["100.0%", "88.8%"]
        } else {
            &["100%", "88%"]
        }),
        Kind::Temperature => list(match (units.fahrenheit, units.decimals) {
            (false, false) => &["188°C"],
            (false, true) => &["188.8°C"],
            (true, false) => &["888°F"],
            (true, true) => &["888.8°F"],
        }),
        Kind::Frequency => list(&["8.88 GHz"]),
        Kind::Power if units.decimals => list(&["888.8 W", "-88.8 W"]),
        Kind::Power => list(&["888 W", "-88 W"]),
        Kind::Size => list(&["888 MB", "88.8 GB", "888 GB", "8.8 TB"]),
        Kind::Rate => {
            let bits = units.bits && reading.about().group == Group::Network;
            let names = if bits { BIT_UNITS } else { BYTE_UNITS };
            let rates = names.map(|unit| [format!("888{unit}"), format!("8.8{unit}")]);
            rates.into_iter().flatten().collect()
        }
        Kind::Fan => list(&["8888 rpm"]),
        Kind::Frames => list(&["888"]),
        Kind::Delay => list(&["888 ms"]),
        Kind::Duration => list(&["88:88", "88d 88h"]),
        Kind::Flag => {
            let (on, off) = flag(reading);
            list(&[tr(on), tr(off)])
        }
        Kind::Text | Kind::Other => {
            let text = value(reading, now, units);
            vec![text
                .chars()
                .map(|c| if c.is_ascii_digit() { '8' } else { c })
                .collect()]
        }
        Kind::Extra => Vec::new(),
    }
}

/// Used and total memory, such as `14.5/24G`.
///
/// VRAM keeps a decimal in the total when it isn't close to a whole number, so
/// a card reporting 15.67 GiB shows `15.7G`. Windows leaves reserved memory out
/// of the RAM total, so 31.8 GiB of RAM is shown as the installed `32G`.
pub fn capacity(memory: Option<Memory>, vram: bool) -> String {
    let Some(Memory {
        used_gib: used,
        total_gib: total,
        ..
    }) = memory
    else {
        return NO_CAPACITY.into();
    };
    if !used.is_finite() || !total.is_finite() || total <= 0.0 {
        return NO_CAPACITY.into();
    }
    let rounding_error = (total - total.round()).abs();
    let keeps_fraction = vram || total < 4.0;
    let tolerance = if total < 4.0 { 0.05 } else { 0.15 };
    let decimals = total < 1.0 || (keeps_fraction && rounding_error >= tolerance);
    format!("{}/{}G", fixed(used, true), fixed(total, decimals))
}

/// Only the used memory, such as `14.5G`, for taskbars too narrow for both.
pub fn used(memory: Option<Memory>) -> String {
    memory
        .filter(|m| m.used_gib.is_finite() && m.total_gib > 0.0)
        .map_or_else(
            || NO_USED.into(),
            |m| format!("{}G", fixed(m.used_gib, true)),
        )
}

/// A rate with at most three digits, so the column width never changes.
pub fn network_rate(bytes_per_second: Option<f64>, bits: bool, short: bool) -> String {
    let Some(rate) = bytes_per_second.filter(|v| v.is_finite() && *v >= 0.0) else {
        return "--".into();
    };
    let (step, units) = if bits {
        (1000.0, BIT_UNITS)
    } else {
        (1024.0, BYTE_UNITS)
    };
    let units = if short { SHORT_UNITS } else { units };
    let mut value = if bits { rate * 8.0 } else { rate } / step;
    let mut unit = 0;
    while value >= 999.5 && unit < 2 {
        value /= step;
        unit += 1;
    }
    let value = value.min(999.0);
    format!("{}{}", fixed(value, value < 9.95), units[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory(used_gib: f64, total_gib: f64) -> Option<Memory> {
        Some(Memory {
            percent: 0.0,
            used_gib,
            total_gib,
        })
    }

    #[test]
    fn percentages_are_clamped() {
        let plain = Units::default();
        assert_eq!(percent(Some(9.4), plain), "9%");
        assert_eq!(percent(Some(-3.0), plain), "0%");
        assert_eq!(percent(Some(250.0), plain), "100%");
        assert_eq!(percent(None, plain), "--%");
        let exact = Units {
            decimals: true,
            ..plain
        };
        assert_eq!(percent(Some(9.44), exact), "9.4%");
    }

    #[test]
    fn temperatures() {
        let plain = Units::default();
        assert_eq!(temperature(Some(41.5), plain), "42°C");
        assert_eq!(temperature(Some(-0.4), plain), "0°C");
        assert_eq!(temperature(Some(-12.0), plain), "-12°C");
        assert_eq!(temperature(None, plain), "--°C");
        let american = Units {
            fahrenheit: true,
            decimals: true,
            ..plain
        };
        assert_eq!(temperature(Some(41.5), american), "106.7°F");
        assert_eq!(temperature(None, american), "--°F");
    }

    #[test]
    fn every_kind_of_reading() {
        let units = Units::default();
        let text = |reading, number| value(reading, Some(&Value::number(number)), units);
        assert_eq!(text(Reading::CpuUse, 12.0), "12%");
        assert_eq!(text(Reading::CpuSpeed, 4349.0), "4.35 GHz");
        assert_eq!(text(Reading::CpuPower, 16.2), "16 W");
        assert_eq!(text(Reading::BatteryPower, -8.0), "-8 W");
        assert_eq!(text(Reading::RamFree, 0.5), "512 MB");
        assert_eq!(text(Reading::DiskFree, 381.4), "381 GB");
        assert_eq!(text(Reading::DiskFree, 1862.0), "1.8 TB");
        assert_eq!(text(Reading::DiskRead, 1536.0 * 1024.0), "1.5 MB/s");
        assert_eq!(text(Reading::Fan, 1450.4), "1450 rpm");
        assert_eq!(text(Reading::Fps, 143.7), "144");
        assert_eq!(text(Reading::Ping, 23.0), "23 ms");
        assert_eq!(text(Reading::BatteryTime, 11_100.0), "3:05");
        assert_eq!(text(Reading::Uptime, 190_000.0), "2d 4h");
        assert_eq!(text(Reading::Vpn, 1.0), "on");
        assert_eq!(text(Reading::RestartNeeded, 0.0), "no");
        let missing = |reading| value(reading, None, units);
        assert_eq!(missing(Reading::CpuSpeed), "-- GHz");
        assert_eq!(missing(Reading::GpuPower), "-- W");
        assert_eq!(missing(Reading::Fan), "-- rpm");
        assert_eq!(missing(Reading::Ping), "-- ms");
        assert_eq!(missing(Reading::NetDown), "--");
        let volts = Value {
            unit: "V".into(),
            ..Value::number(1.2)
        };
        assert_eq!(value(Reading::Sensor, Some(&volts), units), "1.20 V");
        // Only the network can be shown in bits.
        let bits = Units {
            bits: true,
            ..units
        };
        let rate = Value::number(125_000.0);
        assert_eq!(value(Reading::NetDown, Some(&rate), bits), "1.0 Mbps");
        assert_eq!(value(Reading::DiskRead, Some(&rate), bits), "122 KB/s");
    }

    #[test]
    fn reserves_room_for_the_longest_text() {
        let units = Units::default();
        for (reading, number) in [
            (Reading::CpuUse, 100.0),
            (Reading::CpuTemp, 104.0),
            (Reading::CpuSpeed, 5600.0),
            (Reading::DiskFree, 999.0),
            (Reading::DiskFree, 9000.0),
            (Reading::NetUp, 1e9),
            (Reading::Uptime, 8_000_000.0),
        ] {
            let text = value(reading, Some(&Value::number(number)), units);
            let room = widest(reading, None, units);
            let longest = room.iter().map(|t| t.chars().count()).max();
            assert!(longest >= Some(text.chars().count()), "{text} in {room:?}");
        }
        let song = Value::text("Track 7");
        assert_eq!(widest(Reading::Song, Some(&song), units), ["Track 8"]);
    }

    #[test]
    fn capacities_match_the_mod() {
        // The two readings visible on the original widget.
        assert_eq!(capacity(memory(14.5, 23.65), false), "14.5/24G");
        assert_eq!(capacity(memory(0.0, 7.7), true), "0.0/7.7G");
        // The examples in the mod's documentation.
        assert_eq!(capacity(memory(8.0, 15.67), true), "8.0/15.7G");
        assert_eq!(capacity(memory(8.0, 31.8), false), "8.0/32G");
        assert_eq!(capacity(memory(2.3, 23.94), true), "2.3/24G");
        assert_eq!(capacity(memory(1.0, 3.9), false), "1.0/3.9G");
        assert_eq!(capacity(memory(0.1, 0.5), false), "0.1/0.5G");
    }

    #[test]
    fn unusable_capacities_show_placeholders() {
        assert_eq!(capacity(None, false), "--/--G");
        assert_eq!(capacity(memory(1.0, 0.0), false), "--/--G");
        assert_eq!(used(None), "--G");
        assert_eq!(used(memory(14.52, 24.0)), "14.5G");
        assert_eq!(capacity(memory(f64::NAN, 8.0), true), "--/--G");
    }

    #[test]
    fn network_rates_never_exceed_three_digits() {
        assert_eq!(network_rate(Some(0.0), false, false), "0.0 KB/s");
        assert_eq!(network_rate(Some(1536.0), false, false), "1.5 KB/s");
        assert_eq!(network_rate(Some(10.0 * 1024.0), false, false), "10 KB/s");
        assert_eq!(
            network_rate(Some(1000.0 * 1024.0), false, false),
            "1.0 MB/s"
        );
        assert_eq!(network_rate(Some(125_000.0), true, false), "1.0 Mbps");
        assert_eq!(network_rate(Some(1e15), false, false), "999 GB/s");
        assert_eq!(network_rate(Some(-1.0), false, false), "--");
        assert_eq!(network_rate(None, true, false), "--");
        assert_eq!(network_rate(Some(1536.0 * 1024.0), false, true), "1.5M");
    }
}
