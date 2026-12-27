//! Text shown in the widget. Independent of the system locale.

use crate::metrics::Memory;

pub const NO_PERCENT: &str = "--%";
pub const NO_CAPACITY: &str = "--/--G";
pub const NO_USED: &str = "--G";
pub const BYTE_UNITS: [&str; 3] = [" KB/s", " MB/s", " GB/s"];
pub const BIT_UNITS: [&str; 3] = [" Kbps", " Mbps", " Gbps"];
/// For narrow taskbars, where the unit itself has no room.
pub const SHORT_UNITS: [&str; 3] = ["K", "M", "G"];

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

pub fn percent(value: Option<f64>) -> String {
    value.map_or_else(
        || NO_PERCENT.into(),
        |v| format!("{:.0}%", v.clamp(0.0, 100.0)),
    )
}

pub fn temperature(value: Option<f64>) -> String {
    value.map_or_else(|| "--°C".into(), |v| format!("{}°C", fixed(v, false)))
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
        assert_eq!(percent(Some(9.4)), "9%");
        assert_eq!(percent(Some(-3.0)), "0%");
        assert_eq!(percent(Some(250.0)), "100%");
        assert_eq!(percent(None), "--%");
    }

    #[test]
    fn temperatures() {
        assert_eq!(temperature(Some(41.5)), "42°C");
        assert_eq!(temperature(Some(-0.4)), "0°C");
        assert_eq!(temperature(Some(-12.0)), "-12°C");
        assert_eq!(temperature(None), "--°C");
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
