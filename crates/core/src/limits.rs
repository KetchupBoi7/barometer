//! What each number may be. The settings file and the settings window share
//! these, so they can't disagree. The mod's own settings have its values, except
//! for the width, which stops at 330 there, and the font size, which ends at 13.

use std::ops::RangeInclusive;

pub type Range = RangeInclusive<i32>;

pub const WIDTH: Range = 0..=800;
pub const MATCH_ADJUST: Range = -200..=200;
pub const GRAPH_WIDTH: Range = 24..=300;
/// Closer than this, one column's text would run into the next.
pub const COLUMN_GAP: Range = 4..=40;
pub const SIDE_PADDING: Range = 0..=30;
/// The mod has no upper limit: the widget moves to the nearest gap anyway.
pub const LEFT_OFFSET: Range = 0..=i32::MAX;
pub const MONITOR: Range = 1..=32;
pub const UPDATE_INTERVAL: Range = 1..=10;
pub const HISTORY_SECONDS: Range = 15..=180;
pub const FONT_SIZE: Range = 9..=24;
pub const TEXT_OPACITY: Range = 0..=100;
pub const ITEM_ROWS: Range = 1..=2;
pub const VIEW_RESET: Range = 0..=600;
pub const CORNER_RADIUS: Range = 0..=20;
pub const HIDE_IDLE: Range = 0..=120;
pub const SCRIPT_SECONDS: Range = 5..=3600;
pub const SNOOZE: Range = 5..=1440;
pub const RECORD_DAYS: Range = 0..=30;
/// Lower ones belong to the system.
pub const PORT: Range = 1024..=65535;

pub const CPU_TEMPERATURE: AlertLimits = AlertLimits::new(40..=95, 105);
pub const GPU_TEMPERATURE: AlertLimits = AlertLimits::new(40..=105, 115);
pub const MEMORY_USE: AlertLimits = AlertLimits::new(50..=98, 100);

/// Puts a value back within its range.
pub fn limit(value: &mut i32, range: Range) {
    *value = (*value).clamp(*range.start(), *range.end());
}

/// Where a warning and a critical level may be. Critical is always higher.
#[derive(Clone, Debug)]
pub struct AlertLimits {
    pub warning: Range,
    highest: i32,
}

impl AlertLimits {
    const fn new(warning: Range, highest: i32) -> Self {
        Self { warning, highest }
    }

    /// The range for the critical level that goes with a warning level.
    pub fn critical(&self, warning: i32) -> Range {
        warning + 1..=self.highest
    }

    /// The warning level wins: a critical level at or below it moves up.
    pub fn apply(&self, warning: &mut i32, critical: &mut i32) {
        limit(warning, self.warning.clone());
        limit(critical, self.critical(*warning));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critical_stays_above_the_warning() {
        for limits in [CPU_TEMPERATURE, GPU_TEMPERATURE, MEMORY_USE] {
            for warning in limits.warning.clone() {
                assert!(!limits.critical(warning).is_empty());
                let (mut low, mut high) = (warning, 0);
                limits.apply(&mut low, &mut high);
                assert_eq!((low, high), (warning, warning + 1));
            }
            let (mut low, mut high) = (i32::MAX, i32::MAX);
            limits.apply(&mut low, &mut high);
            assert_eq!((low, high), (*limits.warning.end(), limits.highest));
        }
    }
}
