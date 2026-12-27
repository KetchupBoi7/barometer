//! User settings. Keys and defaults match the original mod, which doesn't have
//! `place` and most of the settings for the width.
//!
//! The mod's `reserveSpace` and `reserveGap` are missing on purpose: they move
//! the Start button, which is only possible from inside Explorer.

use serde::{Deserialize, Serialize};

use crate::alert::Threshold;
use crate::color::Color;
use crate::limits::{self, limit};
use crate::placement::Spot;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LayoutMode {
    #[default]
    Full,
    NoGraphs,
    CompactTwoRows,
    CompactOneRow,
}

/// Where the widget goes unless it was moved by hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    /// As far along the taskbar as `leftOffset` says. This is what the mod does.
    #[default]
    Offset,
    BeforeStart,
    AfterApps,
    BesideTray,
}

impl Place {
    pub fn spot(self, left_offset: i32) -> Spot {
        match self {
            Self::Offset => Spot::Offset(f64::from(left_offset)),
            Self::BeforeStart => Spot::BeforeStart,
            Self::AfterApps => Spot::AfterApps,
            Self::BesideTray => Spot::BesideTray,
        }
    }
}

/// What decides how wide the widget is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WidthMode {
    /// The `width` setting. This is what the mod does.
    #[default]
    Custom,
    /// Its text, and graphs of `graphWidth`.
    Content,
    /// As wide as the clock and the tray icons.
    MatchTray,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NetworkUnit {
    #[default]
    Bytes,
    Bits,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GpuMemoryMode {
    #[default]
    Auto,
    Dedicated,
    Shared,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TemperatureSource {
    #[default]
    Auto,
    HwinfoAuto,
    SharedMemory,
    GadgetRegistry,
    WindowsNative,
    Disabled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThermalZoneAggregation {
    #[default]
    Average,
    Hottest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub width_mode: WidthMode,
    pub width: i32,
    /// Added to the width of the clock and the tray icons.
    pub match_adjust: i32,
    pub graph_width: i32,
    pub column_gap: i32,
    pub side_padding: i32,
    pub preferred_layout: LayoutMode,
    pub show_cpu_graph: bool,
    pub show_gpu_graph: bool,
    pub place: Place,
    pub left_offset: i32,
    pub monitor: i32,
    pub all_monitors: bool,
    pub move_hotkey: String,
    pub update_interval: i32,
    pub history_seconds: i32,
    pub show_network: bool,
    pub network_unit: NetworkUnit,
    pub font_size: i32,
    pub font_family: String,
    pub text_color: String,
    pub adaptive_colors: bool,
    pub graph_color: String,
    pub warning_color: String,
    pub critical_color: String,
    pub text_opacity: i32,
    pub cpu_warning_temp: i32,
    pub cpu_critical_temp: i32,
    pub gpu_warning_temp: i32,
    pub gpu_critical_temp: i32,
    pub memory_warning_percent: i32,
    pub memory_critical_percent: i32,
    pub gpu_adapter: String,
    pub gpu_memory_mode: GpuMemoryMode,
    pub temperature_source: TemperatureSource,
    pub windows_thermal_zone_filter: String,
    pub windows_thermal_zone_aggregation: ThermalZoneAggregation,
    pub cpu_temp_sensor: String,
    pub gpu_temp_sensor: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            width_mode: WidthMode::Custom,
            width: 410,
            match_adjust: 0,
            graph_width: 80,
            column_gap: 14,
            side_padding: 6,
            preferred_layout: LayoutMode::Full,
            show_cpu_graph: true,
            show_gpu_graph: true,
            place: Place::Offset,
            left_offset: 10,
            monitor: 1,
            all_monitors: false,
            move_hotkey: String::new(),
            update_interval: 1,
            history_seconds: 60,
            show_network: false,
            network_unit: NetworkUnit::Bytes,
            font_size: 11,
            font_family: "Segoe UI Variable Text".into(),
            text_color: String::new(),
            adaptive_colors: true,
            graph_color: "#78A8FF".into(),
            warning_color: "#FFFFB900".into(),
            critical_color: "#FFFF6B6B".into(),
            text_opacity: 96,
            cpu_warning_temp: 75,
            cpu_critical_temp: 85,
            gpu_warning_temp: 80,
            gpu_critical_temp: 90,
            memory_warning_percent: 80,
            memory_critical_percent: 90,
            gpu_adapter: String::new(),
            gpu_memory_mode: GpuMemoryMode::Auto,
            temperature_source: TemperatureSource::Auto,
            windows_thermal_zone_filter: String::new(),
            windows_thermal_zone_aggregation: ThermalZoneAggregation::Average,
            cpu_temp_sensor: String::new(),
            gpu_temp_sensor: String::new(),
        }
    }
}

impl Settings {
    /// Reads settings, keeping every valid value. A bad entry falls back to its
    /// default and is reported, rather than discarding the whole file.
    pub fn from_toml(text: &str) -> (Self, Vec<String>) {
        let mut problems = Vec::new();
        let mut settings = Self::default();
        match text.parse::<toml::Table>() {
            Ok(mut table) => {
                // What version 0.1 had instead of `widthMode`.
                if let Some(value) = table.remove("matchTray") {
                    if value.as_bool() == Some(true) && !table.contains_key("widthMode") {
                        settings.width_mode = WidthMode::MatchTray;
                    }
                }
                for (key, value) in table {
                    let known = toml::Table::try_from(&settings)
                        .ok()
                        .filter(|current| current.contains_key(&key));
                    let Some(mut merged) = known else {
                        problems.push(format!("unknown setting '{key}' ignored"));
                        continue;
                    };
                    merged.insert(key.clone(), value);
                    match merged.try_into() {
                        Ok(next) => settings = next,
                        Err(_) => problems.push(format!("invalid value for '{key}' ignored")),
                    }
                }
            }
            Err(error) => problems.push(format!("settings file unreadable: {}", error.message())),
        }
        problems.extend(settings.sanitize());
        (settings, problems)
    }

    pub fn to_toml(&self) -> String {
        // Only strings, integers, booleans and unit enums: this cannot fail.
        toml::to_string(self).unwrap_or_default()
    }

    /// Applies the limits. Returns a note for each colour it replaced.
    pub fn sanitize(&mut self) -> Vec<String> {
        limit(&mut self.width, limits::WIDTH);
        limit(&mut self.match_adjust, limits::MATCH_ADJUST);
        limit(&mut self.graph_width, limits::GRAPH_WIDTH);
        limit(&mut self.column_gap, limits::COLUMN_GAP);
        limit(&mut self.side_padding, limits::SIDE_PADDING);
        limit(&mut self.left_offset, limits::LEFT_OFFSET);
        limit(&mut self.monitor, limits::MONITOR);
        limit(&mut self.update_interval, limits::UPDATE_INTERVAL);
        limit(&mut self.history_seconds, limits::HISTORY_SECONDS);
        limit(&mut self.font_size, limits::FONT_SIZE);
        limit(&mut self.text_opacity, limits::TEXT_OPACITY);
        limits::CPU_TEMPERATURE.apply(&mut self.cpu_warning_temp, &mut self.cpu_critical_temp);
        limits::GPU_TEMPERATURE.apply(&mut self.gpu_warning_temp, &mut self.gpu_critical_temp);
        limits::MEMORY_USE.apply(
            &mut self.memory_warning_percent,
            &mut self.memory_critical_percent,
        );

        let defaults = Self::default();
        if self.font_family.is_empty() {
            self.font_family = defaults.font_family;
        }
        let mut problems = Vec::new();
        if !self.text_color.is_empty() && Color::parse(&self.text_color).is_none() {
            problems.push("invalid text color; using the system color".into());
            self.text_color.clear();
        }
        for (name, value, default) in [
            ("graph", &mut self.graph_color, defaults.graph_color),
            ("warning", &mut self.warning_color, defaults.warning_color),
            (
                "critical",
                &mut self.critical_color,
                defaults.critical_color,
            ),
        ] {
            if Color::parse(value).is_none() {
                problems.push(format!("invalid {name} color; using the default"));
                *value = default;
            }
        }
        problems
    }

    pub fn cpu_alert(&self) -> Threshold {
        Threshold {
            warning: self.cpu_warning_temp,
            critical: self.cpu_critical_temp,
        }
    }

    pub fn gpu_alert(&self) -> Threshold {
        Threshold {
            warning: self.gpu_warning_temp,
            critical: self.gpu_critical_temp,
        }
    }

    /// For both RAM and VRAM.
    pub fn memory_alert(&self) -> Threshold {
        Threshold {
            warning: self.memory_warning_percent,
            critical: self.memory_critical_percent,
        }
    }

    pub fn shows_temperatures(&self) -> bool {
        self.temperature_source != TemperatureSource::Disabled
    }

    pub fn network_bits(&self) -> bool {
        self.network_unit == NetworkUnit::Bits
    }

    /// Whether both need the same readings, so only the drawing changes.
    pub fn same_sensors(&self, other: &Self) -> bool {
        let needs = |s: &Self| {
            (
                (s.update_interval, s.show_network),
                (s.gpu_adapter.clone(), s.gpu_memory_mode),
                s.temperature_source,
                s.windows_thermal_zone_filter.clone(),
                s.windows_thermal_zone_aggregation,
                (s.cpu_temp_sensor.clone(), s.gpu_temp_sensor.clone()),
            )
        };
        needs(self) == needs(other)
    }

    /// Whether graph samples taken with one still fit the other.
    pub fn same_history(&self, other: &Self) -> bool {
        self.update_interval == other.update_interval
            && self.history_seconds == other.history_seconds
            && self.gpu_adapter == other.gpu_adapter
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_every_mod_setting_that_can_work_outside_explorer() {
        let table = toml::Table::try_from(Settings::default()).unwrap();
        let expected = [
            "width",
            "preferredLayout",
            "showCpuGraph",
            "showGpuGraph",
            "leftOffset",
            "monitor",
            "allMonitors",
            "moveHotkey",
            "updateInterval",
            "historySeconds",
            "showNetwork",
            "networkUnit",
            "fontSize",
            "fontFamily",
            "textColor",
            "adaptiveColors",
            "graphColor",
            "warningColor",
            "criticalColor",
            "textOpacity",
            "cpuWarningTemp",
            "cpuCriticalTemp",
            "gpuWarningTemp",
            "gpuCriticalTemp",
            "memoryWarningPercent",
            "memoryCriticalPercent",
            "gpuAdapter",
            "gpuMemoryMode",
            "temperatureSource",
            "windowsThermalZoneFilter",
            "windowsThermalZoneAggregation",
            "cpuTempSensor",
            "gpuTempSensor",
        ];
        assert_eq!(expected.len(), 33);
        let own = [
            "place",
            "widthMode",
            "matchAdjust",
            "graphWidth",
            "columnGap",
            "sidePadding",
        ];
        assert_eq!(table.len(), expected.len() + own.len());
        for key in expected.into_iter().chain(own) {
            assert!(table.contains_key(key), "{key}");
        }
    }

    #[test]
    fn option_names_match_the_mod() {
        let (settings, problems) = Settings::from_toml(
            r#"
            preferredLayout = "compactTwoRows"
            networkUnit = "bits"
            gpuMemoryMode = "shared"
            temperatureSource = "hwinfoAuto"
            windowsThermalZoneAggregation = "hottest"
            place = "besideTray"
            "#,
        );
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(settings.preferred_layout, LayoutMode::CompactTwoRows);
        assert!(settings.network_bits());
        assert_eq!(settings.place, Place::BesideTray);
        assert_eq!(settings.gpu_memory_mode, GpuMemoryMode::Shared);
        assert_eq!(settings.temperature_source, TemperatureSource::HwinfoAuto);
    }

    #[test]
    fn reads_the_old_name_for_matching_the_tray() {
        for (text, expected) in [
            ("matchTray = true", WidthMode::MatchTray),
            ("matchTray = false", WidthMode::Custom),
            (
                "matchTray = true\nwidthMode = \"content\"",
                WidthMode::Content,
            ),
        ] {
            let (settings, problems) = Settings::from_toml(text);
            assert!(problems.is_empty(), "{problems:?}");
            assert_eq!(settings.width_mode, expected, "{text}");
        }
    }

    #[test]
    fn round_trips() {
        let settings = Settings {
            width: 500,
            gpu_adapter: "RTX \"quoted\"".into(),
            ..Settings::default()
        };
        let (loaded, problems) = Settings::from_toml(&settings.to_toml());
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(loaded, settings);
    }

    #[test]
    fn applies_the_limits() {
        for (written, used) in [(-20, 0), (0, 0), (300, 300), (5000, 800)] {
            let (settings, _) = Settings::from_toml(&format!("width = {written}"));
            assert_eq!(settings.width, used);
        }
        let (settings, _) = Settings::from_toml(
            "columnGap = 0\nsidePadding = 99\nleftOffset = -5\nmonitor = 99\nupdateInterval = 0\nfontSize = 40\n\
             cpuWarningTemp = 95\ncpuCriticalTemp = 50\nmemoryWarningPercent = 98\nmemoryCriticalPercent = 10",
        );
        assert_eq!((settings.column_gap, settings.side_padding), (4, 30));
        assert_eq!(settings.left_offset, 0);
        assert_eq!(settings.monitor, 32);
        assert_eq!(settings.update_interval, 1);
        assert_eq!(settings.font_size, 13);
        assert_eq!(settings.cpu_critical_temp, 96);
        assert_eq!(settings.memory_critical_percent, 99);
    }

    #[test]
    fn one_bad_entry_does_not_lose_the_rest() {
        let (settings, problems) = Settings::from_toml(
            "width = \"wide\"\nfontSize = 12\nmystery = 1\ngraphColor = \"blue\"\ntextColor = \"x\"",
        );
        assert_eq!(settings.width, 410);
        assert_eq!(settings.font_size, 12);
        assert_eq!(settings.graph_color, "#78A8FF");
        assert_eq!(settings.text_color, "");
        assert_eq!(problems.len(), 4, "{problems:?}");
    }

    #[test]
    fn knows_which_settings_affect_the_sensors() {
        let base = Settings::default();
        let looks = Settings {
            width: 500,
            font_size: 12,
            graph_color: "#FFFFFF".into(),
            cpu_warning_temp: 60,
            ..base.clone()
        };
        assert!(base.same_sensors(&looks));
        for changed in [
            "updateInterval = 5",
            "showNetwork = true",
            "gpuAdapter = \"Intel\"",
            "gpuMemoryMode = \"shared\"",
            "temperatureSource = \"disabled\"",
            "windowsThermalZoneFilter = \"a\"",
            "windowsThermalZoneAggregation = \"hottest\"",
            "cpuTempSensor = \"a\"",
            "gpuTempSensor = \"a\"",
        ] {
            assert!(
                !base.same_sensors(&Settings::from_toml(changed).0),
                "{changed}"
            );
        }
    }

    #[test]
    fn broken_file_gives_defaults() {
        let (settings, problems) = Settings::from_toml("width = = 3");
        assert_eq!(settings, Settings::default());
        assert_eq!(problems.len(), 1);
    }
}
