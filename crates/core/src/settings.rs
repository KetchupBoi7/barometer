//! User settings. The mod's keys and defaults are the same here; most of the
//! others are new.
//!
//! The mod's `reserveSpace` and `reserveGap` are missing on purpose: they move
//! the Start button, which is only possible from inside Explorer.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::action::Action;
use crate::alert::Threshold;
use crate::clock;
use crate::color::Color;
use crate::format::Units;
use crate::item::{self, Item, View};
use crate::lang::Language;
use crate::limits::{self, limit};
use crate::placement::Spot;
use crate::reading::{Kind, Reading, Slot};
use crate::rules::{self, Rule};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LayoutMode {
    #[default]
    Full,
    NoGraphs,
    CompactTwoRows,
    CompactOneRow,
    /// Made of `items`.
    Custom,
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
    LibreHardwareMonitor,
    CoreTemp,
    Aida64,
    Afterburner,
    Disabled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThermalZoneAggregation {
    #[default]
    Average,
    Hottest,
}

macro_rules! choices {
    ($($(#[$note:meta])* $name:ident { $first:ident $(, $other:ident)* })*) => {$(
        $(#[$note])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub enum $name {
            #[default]
            $first,
            $($other,)*
        }
    )*};
}

choices! {
    TemperatureUnit { Celsius, Fahrenheit }
    /// What stands in front of the values.
    Labels { Names, Icons, Nothing }
    GraphStyle { Line, Area, Columns }
    /// What the colour of graphs, bars and rings depends on.
    ColorBy { Fixed, Accent, Heat }
    /// What is behind the widget. Only a floating one can blur what it covers.
    Background { Nothing, Card, Blur }
    Scroll { Views, Volume, Nothing }
    TrayLook { Logo, Number, Graph }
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

    // What the custom layout shows.
    pub items: Vec<Item>,
    pub item_rows: i32,
    /// What scrolling switches to. Empty for the ready-made ones.
    pub views: Vec<View>,
    /// Seconds until the first view comes back. Zero for never.
    pub view_reset: i32,
    pub temperature_unit: TemperatureUnit,
    pub decimals: bool,

    // Looks.
    pub labels: Labels,
    pub graph_style: GraphStyle,
    pub color_by: ColorBy,
    pub color_blind: bool,
    /// Marks high values with a line or a frame too, not only with a colour.
    pub alert_marks: bool,
    pub bold_text: bool,
    pub text_outline: bool,
    pub background: Background,
    /// Empty for one that suits the taskbar.
    pub background_color: String,
    pub background_opacity: i32,
    pub corner_radius: i32,
    pub border: bool,
    pub dividers: bool,
    pub smooth_graphs: bool,
    pub fade: bool,
    pub pulse: bool,
    pub follow_seasons: bool,

    // Where it is, and when it hides.
    pub floating: bool,
    pub floating_on_top: bool,
    /// Floats when it can't be put on the taskbar.
    pub float_fallback: bool,
    pub hide_idle_minutes: i32,
    pub hide_when_sharing: bool,

    // What it does.
    pub mouse: bool,
    pub hover_details: bool,
    pub drag_edges: bool,
    pub left_click: Action,
    pub double_click: Action,
    pub middle_click: Action,
    pub right_click: Action,
    pub scroll: Scroll,
    pub hide_hotkey: String,
    pub view_hotkey: String,

    // Sleep and screens.
    pub keep_awake: bool,
    pub keep_screens_on: bool,
    /// Turning the screens black also switches them off.
    pub black_off: bool,
    pub awake_hotkey: String,
    pub black_hotkey: String,

    // Readings.
    pub network_adapter: String,
    pub ping_host: String,
    pub wake_cards: bool,
    pub script_seconds: i32,

    // Alerts.
    pub alerts: bool,
    pub rules: Vec<Rule>,
    pub snooze_minutes: i32,
    pub quiet_from: String,
    pub quiet_to: String,
    pub quiet_in_games: bool,

    // History.
    /// How many days are kept. Zero keeps none.
    pub record_days: i32,
    pub game_summary: bool,

    // Links to other programs. All of them are off until someone wants them.
    pub server: bool,
    pub server_port: i32,
    pub server_network: bool,
    pub server_key: String,
    pub open_rgb: bool,
    pub discord: bool,
    pub discord_app: String,

    // The program itself.
    pub language: Language,
    pub tray_look: TrayLook,
    pub tray_reading: Reading,
    pub check_updates: bool,
    pub beta_updates: bool,
    pub update_at_start: bool,
    pub skipped_version: String,
    pub save_power: bool,
    pub keep_log: bool,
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

            items: item::usual(),
            item_rows: 2,
            views: Vec::new(),
            view_reset: 0,
            temperature_unit: TemperatureUnit::Celsius,
            decimals: false,

            labels: Labels::Names,
            graph_style: GraphStyle::Line,
            color_by: ColorBy::Fixed,
            color_blind: false,
            alert_marks: false,
            bold_text: false,
            text_outline: false,
            background: Background::Nothing,
            background_color: String::new(),
            background_opacity: 40,
            corner_radius: 6,
            border: false,
            dividers: false,
            smooth_graphs: false,
            fade: true,
            pulse: false,
            follow_seasons: false,

            floating: false,
            floating_on_top: true,
            float_fallback: true,
            hide_idle_minutes: 0,
            hide_when_sharing: false,

            mouse: true,
            hover_details: true,
            drag_edges: true,
            left_click: Action::Details,
            double_click: Action::Nothing,
            middle_click: Action::TaskManager,
            right_click: Action::Menu,
            scroll: Scroll::Views,
            hide_hotkey: String::new(),
            view_hotkey: String::new(),

            keep_awake: false,
            keep_screens_on: false,
            black_off: false,
            awake_hotkey: String::new(),
            black_hotkey: String::new(),

            network_adapter: String::new(),
            ping_host: String::new(),
            wake_cards: false,
            script_seconds: 30,

            alerts: true,
            rules: rules::usual(),
            snooze_minutes: 60,
            quiet_from: String::new(),
            quiet_to: String::new(),
            quiet_in_games: true,

            record_days: 7,
            game_summary: true,

            server: false,
            server_port: 8790,
            server_network: false,
            server_key: String::new(),
            open_rgb: false,
            discord: false,
            discord_app: String::new(),

            language: Language::Automatic,
            tray_look: TrayLook::Logo,
            tray_reading: Reading::CpuUse,
            check_updates: false,
            beta_updates: false,
            update_at_start: false,
            skipped_version: String::new(),
            save_power: true,
            keep_log: true,
        }
    }
}

/// What belongs together, for the pages of the settings window. Every key is in
/// one of these lists.
pub const CONTENT_KEYS: &[&str] = &[
    "preferredLayout",
    "showCpuGraph",
    "showGpuGraph",
    "items",
    "itemRows",
    "views",
    "viewReset",
    "showNetwork",
    "networkUnit",
    "temperatureUnit",
    "decimals",
    "updateInterval",
    "historySeconds",
];
/// Also what a theme consists of.
pub const LOOK_KEYS: &[&str] = &[
    "fontSize",
    "fontFamily",
    "textColor",
    "adaptiveColors",
    "graphColor",
    "warningColor",
    "criticalColor",
    "textOpacity",
    "labels",
    "graphStyle",
    "colorBy",
    "colorBlind",
    "alertMarks",
    "boldText",
    "textOutline",
    "background",
    "backgroundColor",
    "backgroundOpacity",
    "cornerRadius",
    "border",
    "dividers",
    "smoothGraphs",
    "fade",
    "pulse",
    "followSeasons",
];
pub const PLACE_KEYS: &[&str] = &[
    "widthMode",
    "width",
    "matchAdjust",
    "graphWidth",
    "columnGap",
    "sidePadding",
    "place",
    "leftOffset",
    "monitor",
    "allMonitors",
    "moveHotkey",
    "floating",
    "floatingOnTop",
    "floatFallback",
    "hideIdleMinutes",
    "hideWhenSharing",
];
pub const MOUSE_KEYS: &[&str] = &[
    "mouse",
    "hoverDetails",
    "dragEdges",
    "leftClick",
    "doubleClick",
    "middleClick",
    "rightClick",
    "scroll",
    "hideHotkey",
    "viewHotkey",
];
pub const SLEEP_KEYS: &[&str] = &[
    "keepAwake",
    "keepScreensOn",
    "blackOff",
    "awakeHotkey",
    "blackHotkey",
];
pub const ALERT_KEYS: &[&str] = &[
    "cpuWarningTemp",
    "cpuCriticalTemp",
    "gpuWarningTemp",
    "gpuCriticalTemp",
    "memoryWarningPercent",
    "memoryCriticalPercent",
    "alerts",
    "rules",
    "snoozeMinutes",
    "quietFrom",
    "quietTo",
    "quietInGames",
];
pub const SENSOR_KEYS: &[&str] = &[
    "gpuAdapter",
    "gpuMemoryMode",
    "temperatureSource",
    "windowsThermalZoneFilter",
    "windowsThermalZoneAggregation",
    "cpuTempSensor",
    "gpuTempSensor",
    "networkAdapter",
    "pingHost",
    "wakeCards",
    "scriptSeconds",
];
pub const HISTORY_KEYS: &[&str] = &["recordDays", "gameSummary"];
pub const LINK_KEYS: &[&str] = &[
    "server",
    "serverPort",
    "serverNetwork",
    "serverKey",
    "openRgb",
    "discord",
    "discordApp",
];
pub const APP_KEYS: &[&str] = &[
    "language",
    "trayLook",
    "trayReading",
    "checkUpdates",
    "betaUpdates",
    "updateAtStart",
    "skippedVersion",
    "savePower",
    "keepLog",
];

/// The line and the kind of the first mistake that makes a whole settings file
/// unreadable, such as a missing quotation mark.
pub fn mistake(text: &str) -> Option<(usize, String)> {
    let error = text.parse::<toml::Table>().err()?;
    let before = error.span().and_then(|span| text.get(..span.start));
    let line = before.map_or(1, |before| before.matches('\n').count() + 1);
    Some((line, error.message().trim().into()))
}

impl Settings {
    /// Reads settings, keeping every valid value. A bad entry falls back to its
    /// default and is reported, rather than discarding the whole file.
    pub fn from_toml(text: &str) -> (Self, Vec<String>) {
        match text.parse::<toml::Table>() {
            Ok(table) => Self::from_table(table),
            Err(_) => {
                let (line, mistake) = mistake(text).unwrap_or_default();
                let problem = format!("settings file unreadable: line {line}: {mistake}");
                (Self::default(), vec![problem])
            }
        }
    }

    /// The same for a file that has been read already.
    pub fn from_table(mut table: toml::Table) -> (Self, Vec<String>) {
        // What version 0.1 had instead of `widthMode`.
        if let Some(value) = table.remove("matchTray") {
            if value.as_bool() == Some(true) && !table.contains_key("widthMode") {
                table.insert("widthMode".into(), "matchTray".into());
            }
        }
        let mut settings = Self::default();
        let mut problems = settings.change(&table);
        problems.extend(settings.sanitize());
        (settings, problems)
    }

    pub fn to_table(&self) -> toml::Table {
        // Nothing in the settings can fail to be written.
        toml::Table::try_from(self).unwrap_or_default()
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }

    /// Changes one setting to a value as it is written in the file. Text needs
    /// no quotation marks.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let read = |value: &str| format!("value = {value}").parse::<toml::Table>().ok();
        let mut table = read(value).unwrap_or_default();
        let value = table.remove("value").unwrap_or(value.into());
        let text = value.to_string().trim_matches('"').to_owned();
        let change = |value: toml::Value| toml::Table::from_iter([(key.to_owned(), value)]);
        let mut changed = self.clone();
        // A number can be meant as text, such as a name.
        for value in [value, text.into()] {
            if changed.change(&change(value)).is_empty() {
                let wanted = changed.clone();
                changed.sanitize();
                if changed.to_table().get(key) != wanted.to_table().get(key) {
                    let nearest = changed.to_table().get(key).map(ToString::to_string);
                    return Err(format!(
                        "that value is out of range for {key}; the nearest one is {}",
                        nearest.unwrap_or_default()
                    ));
                }
                *self = changed;
                return Ok(());
            }
        }
        if self.to_table().contains_key(key) {
            Err(format!("{key} can't have that value"))
        } else {
            Err(format!("there is no setting called {key}"))
        }
    }

    /// Takes over every valid value and reports the others.
    pub fn change(&mut self, changes: &toml::Table) -> Vec<String> {
        let mut problems = Vec::new();
        let mut current = self.to_table();
        let mut known = changes.clone();
        known.retain(|key, _| {
            let known = current.contains_key(key);
            if !known {
                problems.push(format!("unknown setting '{key}' ignored"));
            }
            known
        });
        // Usually all is well, and this is much faster than one by one.
        let mut together = current.clone();
        together.extend(known.clone());
        if let Ok(changed) = together.try_into() {
            *self = changed;
            return problems;
        }
        for (key, value) in known {
            let good = |value: &toml::Value| {
                let mut attempt = current.clone();
                attempt.insert(key.clone(), value.clone());
                attempt.try_into::<Self>().ok()
            };
            // One bad entry of a list doesn't lose the others.
            let (value, dropped) = match value {
                toml::Value::Array(entries) if good(&entries.clone().into()).is_none() => {
                    let count = entries.len();
                    let entries: Vec<toml::Value> = entries
                        .into_iter()
                        .filter(|entry| good(&vec![entry.clone()].into()).is_some())
                        .collect();
                    let dropped = entries.len() < count;
                    (toml::Value::Array(entries), dropped)
                }
                value => (value, false),
            };
            if dropped {
                problems.push(format!("invalid entries of '{key}' ignored"));
            }
            match good(&value) {
                Some(changed) => {
                    *self = changed;
                    current.insert(key, value);
                }
                None => problems.push(format!("invalid value for '{key}' ignored")),
            }
        }
        problems
    }

    /// Puts these settings back to how they were at first.
    pub fn reset(&mut self, keys: &[&str]) {
        let mut defaults = Self::default().to_table();
        defaults.retain(|key, _| keys.contains(&key));
        self.change(&defaults);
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
        limit(&mut self.item_rows, limits::ITEM_ROWS);
        limit(&mut self.view_reset, limits::VIEW_RESET);
        limit(&mut self.background_opacity, limits::TEXT_OPACITY);
        limit(&mut self.corner_radius, limits::CORNER_RADIUS);
        limit(&mut self.hide_idle_minutes, limits::HIDE_IDLE);
        limit(&mut self.script_seconds, limits::SCRIPT_SECONDS);
        limit(&mut self.snooze_minutes, limits::SNOOZE);
        limit(&mut self.record_days, limits::RECORD_DAYS);
        limit(&mut self.server_port, limits::PORT);
        for item in self
            .items
            .iter_mut()
            .chain(self.views.iter_mut().flat_map(|view| &mut view.items))
        {
            item.sanitize();
        }
        for rule in &mut self.rules {
            rule.sanitize();
        }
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
        if !self.background_color.is_empty() && Color::parse(&self.background_color).is_none() {
            problems.push("invalid background color; using a suitable one".into());
            self.background_color.clear();
        }
        for (name, time) in [
            ("quietFrom", &mut self.quiet_from),
            ("quietTo", &mut self.quiet_to),
        ] {
            if !time.is_empty() && clock::parse_time(time).is_none() {
                problems.push(format!("'{name}' is not a time such as 22:30"));
                time.clear();
            }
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

    pub fn units(&self) -> Units {
        Units {
            fahrenheit: self.temperature_unit == TemperatureUnit::Fahrenheit,
            decimals: self.decimals,
            bits: self.network_bits(),
        }
    }

    /// The warning and critical level of a reading, if it has any.
    pub fn alert_for(&self, reading: Reading) -> Option<Threshold> {
        Some(match reading {
            Reading::CpuTemp => self.cpu_alert(),
            Reading::GpuTemp | Reading::GpuHotSpot => self.gpu_alert(),
            Reading::Ram | Reading::Vram | Reading::PageFile | Reading::DiskSpace => {
                self.memory_alert()
            }
            Reading::DiskTemp => Threshold {
                warning: 65,
                critical: 75,
            },
            _ => return None,
        })
    }

    /// What the widget shows for a view: the first is its own content.
    pub fn view(&self, index: usize) -> Option<View> {
        let own = View {
            name: String::new(),
            items: self.items.clone(),
        };
        let views = if self.views.is_empty() {
            item::ready_made_views()
        } else {
            self.views.clone()
        };
        let mut all = std::iter::once(own).chain(views);
        all.nth(index)
    }

    pub fn view_count(&self) -> usize {
        1 + match self.views.len() {
            0 => item::ready_made_views().len(),
            count => count,
        }
    }

    /// The settings to draw a view with.
    pub fn for_view(&self, index: usize) -> Self {
        let mut settings = self.clone();
        if index > 0 {
            if let Some(view) = self.view(index) {
                settings.items = view.items;
                settings.preferred_layout = LayoutMode::Custom;
            }
        }
        settings
    }

    /// Everything that the widget, its alerts and the tray icon need.
    pub fn wanted(&self) -> BTreeSet<Slot> {
        use Reading::{CpuTemp, CpuUse, GpuTemp, GpuUse, NetDown, NetUp, Ram, Vram};
        let mut wanted = BTreeSet::new();
        if self.preferred_layout == LayoutMode::Custom {
            for item in &self.items {
                wanted.insert(item.slot());
                wanted.extend(item.detail_slot());
            }
        } else {
            wanted.extend([CpuUse, CpuTemp, GpuUse, GpuTemp, Ram, Vram].map(Slot::from));
            if self.show_network {
                wanted.extend([NetDown, NetUp].map(Slot::from));
            }
        }
        if self.alerts {
            wanted.extend(self.rules.iter().filter(|r| r.on).map(Rule::slot));
        }
        if self.tray_look != TrayLook::Logo {
            wanted.insert(self.tray_reading.into());
        }
        wanted.retain(|slot| slot.reading.kind() != Kind::Extra);
        wanted
    }

    /// Whether both need the same readings, so only the drawing changes.
    pub fn same_sensors(&self, other: &Self) -> bool {
        let needs = |s: &Self| {
            (
                (s.update_interval, s.wanted()),
                (s.gpu_adapter.clone(), s.gpu_memory_mode),
                s.temperature_source,
                s.windows_thermal_zone_filter.clone(),
                s.windows_thermal_zone_aggregation,
                (s.cpu_temp_sensor.clone(), s.gpu_temp_sensor.clone()),
                (s.network_adapter.clone(), s.ping_host.clone()),
                (s.wake_cards, s.script_seconds, s.save_power),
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
    fn finds_the_line_with_a_mistake() {
        assert_eq!(mistake(""), None);
        assert_eq!(mistake("width = 300\nmystery = 1"), None);
        let (line, what) = mistake("width = 300\n\nfontFamily = \"Segoe UI\nfontSize = 9").unwrap();
        assert_eq!(line, 3);
        assert!(!what.is_empty() && !what.contains('\n'), "{what}");
        assert_eq!(mistake("width = 300\nwidth = 400").unwrap().0, 2);
        let (settings, problems) = Settings::from_toml("width = 300\nwidth");
        assert_eq!(settings, Settings::default());
        assert!(problems[0].contains("line 2"), "{problems:?}");
    }

    #[test]
    fn sets_one_value() {
        let mut settings = Settings::default();
        settings.set("width", "300").unwrap();
        settings.set("fontFamily", "Segoe UI").unwrap();
        settings.set("showNetwork", "true").unwrap();
        settings.set("preferredLayout", "custom").unwrap();
        settings.set("monitor", "2").unwrap();
        settings.set("gpuAdapter", "5070").unwrap();
        assert_eq!((settings.width, settings.monitor), (300, 2));
        assert_eq!(settings.font_family, "Segoe UI");
        assert!(settings.show_network);
        assert_eq!(settings.preferred_layout, LayoutMode::Custom);
        assert_eq!(settings.gpu_adapter, "5070");
        let before = settings.clone();
        for (key, value, words) in [
            ("wrong", "1", "no setting"),
            ("width", "wide", "can't have"),
            ("width", "9999", "the nearest one is 800"),
        ] {
            let problem = settings.set(key, value).unwrap_err();
            assert!(problem.contains(words), "{problem}");
        }
        assert_eq!(settings, before);
    }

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
        for key in expected {
            assert!(table.contains_key(key), "{key}");
        }
    }

    #[test]
    fn every_setting_belongs_to_one_page() {
        let table = Settings::default().to_table();
        let pages = [
            CONTENT_KEYS,
            LOOK_KEYS,
            PLACE_KEYS,
            MOUSE_KEYS,
            SLEEP_KEYS,
            ALERT_KEYS,
            SENSOR_KEYS,
            HISTORY_KEYS,
            LINK_KEYS,
            APP_KEYS,
        ];
        let listed: Vec<&str> = pages.concat();
        for key in &listed {
            assert!(table.contains_key(*key), "{key} doesn't exist");
        }
        for key in table.keys() {
            let count = listed.iter().filter(|k| *k == key).count();
            assert_eq!(count, 1, "{key}");
        }
    }

    #[test]
    fn nothing_goes_online_by_itself() {
        let settings = Settings::default();
        assert!(!settings.check_updates && !settings.server && !settings.server_network);
        assert!(!settings.open_rgb && !settings.discord && settings.ping_host.is_empty());
        assert!(!settings.wanted().iter().any(|s| s.reading.goes_online()));
        let views = (0..settings.view_count()).filter_map(|i| settings.view(i));
        for item in views.flat_map(|view| view.items) {
            assert!(!item.reading.goes_online());
        }
    }

    #[test]
    fn resets_only_one_page() {
        let mut settings = Settings {
            width: 500,
            bold_text: true,
            font_size: 12,
            ..Settings::default()
        };
        settings.reset(LOOK_KEYS);
        assert!(!settings.bold_text && settings.font_size == 11);
        assert_eq!(settings.width, 500);
    }

    #[test]
    fn keeps_the_good_entries_of_a_list() {
        let (settings, problems) = Settings::from_toml(
            "[[items]]\nreading = \"cpuUse\"\n[[items]]\nreading = \"mystery\"\n\
             [[items]]\nreading = \"ram\"\nlook = \"ring\"",
        );
        assert_eq!(problems, ["invalid entries of 'items' ignored"]);
        let readings: Vec<Reading> = settings.items.iter().map(|i| i.reading).collect();
        assert_eq!(readings, [Reading::CpuUse, Reading::Ram]);
    }

    #[test]
    fn views_replace_only_the_content() {
        let settings = Settings {
            width: 300,
            ..Settings::default()
        };
        assert_eq!(settings.for_view(0), settings);
        assert_eq!(settings.view_count(), 5);
        let second = settings.for_view(1);
        assert_eq!(second.preferred_layout, LayoutMode::Custom);
        assert_eq!(second.width, 300);
        assert!(second.wanted().contains(&Reading::CpuSpeed.into()));
        assert!(!settings.wanted().contains(&Reading::CpuSpeed.into()));
        assert_eq!(settings.for_view(99), settings);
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
            left_click: Action::Run("a.exe \"b c\"".into()),
            views: item::ready_made_views(),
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
        assert_eq!(settings.font_size, 24);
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
