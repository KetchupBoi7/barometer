//! Places the widgets were moved to by hand, one for each monitor.
//!
//! They are kept apart from the settings: the widget writes these, and the
//! settings window writes those. A position counts until one of the settings it
//! replaced is changed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::config::{Config, Scope};
use crate::placement::Spot;
use crate::settings::{Place, Settings};

/// Where the widget was dropped.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Dropped {
    /// Next to something, so it follows that when it moves.
    At(Place),
    /// A share of the available travel.
    Share(f64),
}

/// The settings that positions replace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Replaced {
    monitor: i32,
    place: Place,
    left_offset: i32,
}

impl Replaced {
    fn same_place(&self, other: &Self) -> bool {
        (self.place, self.left_offset) == (other.place, other.left_offset)
    }

    fn by(settings: &Settings) -> Self {
        Self {
            monitor: settings.monitor,
            place: settings.place,
            left_offset: settings.left_offset,
        }
    }
}

/// Where a floating widget is: a share of the free way on one screen, from the
/// left and from the top.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Floating {
    pub monitor: String,
    pub x: f64,
    pub y: f64,
}

/// Where one widget was moved to.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Positions {
    /// The monitor the widget was moved to, by its device path. Windows can
    /// renumber monitors, but this stays.
    monitor: Option<String>,
    replaced: Option<Replaced>,
    dropped: BTreeMap<String, Dropped>,
    /// The same as `replaced`, for each monitor: they can differ.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    places: BTreeMap<String, Replaced>,
    #[serde(skip_serializing_if = "Option::is_none")]
    floating: Option<Floating>,
}

impl Positions {
    /// An unreadable file is as good as none: the settings still apply.
    pub fn from_toml(text: &str) -> Self {
        toml::from_str::<Self>(text).unwrap_or_default().checked()
    }

    fn checked(mut self) -> Self {
        self.dropped
            .retain(|_, dropped| !matches!(dropped, Dropped::Share(share) if !share.is_finite()));
        self.floating
            .take_if(|place| !place.x.is_finite() || !place.y.is_finite());
        self
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.monitor.is_none() && self.dropped.is_empty() && self.floating.is_none()
    }

    /// Whether this puts the widget anywhere else than the settings do, which
    /// is on this monitor.
    pub fn differ_from(&self, monitor: Option<&str>) -> bool {
        let elsewhere = self.monitor.is_some() && self.monitor.as_deref() != monitor;
        elsewhere || !self.dropped.is_empty() || self.floating.is_some()
    }

    /// Drops what a change of settings made out of date. `on` returns the
    /// settings that count on a monitor.
    pub fn reconcile(&mut self, settings: &Settings, on: impl Fn(&str) -> Settings) {
        let new = Replaced::by(settings);
        let Some(old) = self.replaced.replace(new.clone()) else {
            return;
        };
        if old.monitor != new.monitor {
            self.monitor = None;
        }
        let places = std::mem::take(&mut self.places);
        self.dropped.retain(|monitor, _| {
            let replaced = places.get(monitor).unwrap_or(&old);
            replaced.same_place(&Replaced::by(&on(monitor)))
        });
        self.places = places;
        self.places
            .retain(|monitor, _| self.dropped.contains_key(monitor));
    }

    /// `base` is what counts for every monitor, and `settings` on this one.
    pub fn record(&mut self, base: &Settings, settings: &Settings, monitor: &str, at: Dropped) {
        self.move_to(base, monitor);
        self.dropped.insert(monitor.to_owned(), at);
        self.places
            .insert(monitor.to_owned(), Replaced::by(settings));
    }

    /// Moves the widget to another monitor, to the place it last had there.
    pub fn move_to(&mut self, base: &Settings, monitor: &str) {
        self.replaced = Some(Replaced::by(base));
        self.monitor = Some(monitor.to_owned());
    }

    /// Goes back to what the settings say.
    pub fn clear(&mut self, base: &Settings) {
        *self = Self {
            replaced: Some(Replaced::by(base)),
            ..Self::default()
        };
    }

    /// Where the widget goes on a monitor.
    pub fn spot(&self, settings: &Settings, monitor: &str) -> Spot {
        // A profile can want it elsewhere for a while.
        let replaced = self.places.get(monitor).or(self.replaced.as_ref());
        let counts = replaced.is_none_or(|old| old.same_place(&Replaced::by(settings)));
        match self.dropped.get(monitor).filter(|_| counts) {
            Some(Dropped::Share(share)) => Spot::Share(share.clamp(0.0, 1.0)),
            Some(Dropped::At(place)) => place.spot(settings.left_offset),
            None => settings.place.spot(settings.left_offset),
        }
    }

    /// Which taskbar has the widget: the number of its monitor and the device
    /// path are given for each. A missing one is replaced by the first, which
    /// is the primary monitor's, until it is back.
    pub fn choose(&self, settings: &Settings, taskbars: &[(i32, &str)]) -> usize {
        let replaced = self.replaced.as_ref();
        let counts = replaced.is_none_or(|old| old.monitor == settings.monitor);
        let found = match self.monitor.as_ref().filter(|_| counts) {
            Some(monitor) => taskbars.iter().position(|(_, path)| path == monitor),
            None => taskbars
                .iter()
                .position(|(number, _)| *number == settings.monitor),
        };
        found.unwrap_or(0)
    }

    /// Where it floats, unless that was never decided.
    pub fn floating(&self) -> Option<&Floating> {
        self.floating.as_ref()
    }

    pub fn float_at(&mut self, base: &Settings, place: Floating) {
        self.replaced.get_or_insert_with(|| Replaced::by(base));
        self.floating = Some(Floating {
            x: place.x.clamp(0.0, 1.0),
            y: place.y.clamp(0.0, 1.0),
            ..place
        });
    }
}

/// The places of all widgets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    main: Positions,
    /// Those of extra widgets, by name.
    widgets: BTreeMap<String, Positions>,
}

impl Places {
    pub fn from_toml(text: &str) -> Self {
        let mut table: toml::Table = text.parse().unwrap_or_default();
        let read = |value: toml::Value| {
            let positions = value.try_into::<Positions>();
            positions.unwrap_or_default().checked()
        };
        let widgets = match table.remove("widgets") {
            Some(toml::Value::Table(widgets)) => widgets
                .into_iter()
                .map(|(name, value)| (name, read(value)))
                .collect(),
            _ => BTreeMap::new(),
        };
        Self {
            main: read(toml::Value::Table(table)),
            widgets,
        }
    }

    pub fn to_toml(&self) -> String {
        let mut table = toml::Table::try_from(&self.main).unwrap_or_default();
        let widgets: BTreeMap<_, _> = self.widgets.iter().filter(|(_, p)| !p.is_empty()).collect();
        if !widgets.is_empty() {
            if let Ok(widgets) = toml::Value::try_from(widgets) {
                table.insert("widgets".into(), widgets);
            }
        }
        toml::to_string(&table).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.main.is_empty() && self.widgets.values().all(Positions::is_empty)
    }

    /// The places of a widget. The first one has no name.
    pub fn of(&self, widget: &str) -> &Positions {
        const NONE: &Positions = &Positions {
            monitor: None,
            replaced: None,
            dropped: BTreeMap::new(),
            places: BTreeMap::new(),
            floating: None,
        };
        if widget.is_empty() {
            &self.main
        } else {
            self.widgets.get(widget).unwrap_or(NONE)
        }
    }

    pub fn of_mut(&mut self, widget: &str) -> &mut Positions {
        if widget.is_empty() {
            &mut self.main
        } else {
            self.widgets.entry(widget.to_owned()).or_default()
        }
    }

    /// Drops what changed settings made out of date, and widgets that are gone.
    pub fn reconcile(&mut self, config: &Config) {
        self.main.reconcile(&config.base, |monitor| {
            config.settings(&[Scope::Monitor(monitor.into())], None)
        });
        self.widgets
            .retain(|name, _| config.widgets.iter().any(|widget| widget.name == *name));
        for (name, positions) in &mut self.widgets {
            let settings = config.settings(&[Scope::Widget(name.clone())], None);
            positions.reconcile(&settings, |_| settings.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAPTOP: &str = r"\\?\DISPLAY#CSW1659#4&9e";
    const DESK: &str = r"\\?\DISPLAY#GSM5BB1#5&bc";

    fn moved() -> (Settings, Positions) {
        let settings = Settings::default();
        let mut positions = Positions::default();
        positions.record(&settings, &settings, LAPTOP, Dropped::Share(0.25));
        positions.record(&settings, &settings, DESK, Dropped::At(Place::BesideTray));
        (settings, positions)
    }

    #[test]
    fn round_trips() {
        let (_, positions) = moved();
        assert_eq!(Positions::from_toml(&positions.to_toml()), positions);
        assert_eq!(Positions::from_toml("dropped = 3"), Positions::default());
        assert_eq!(
            Positions::from_toml("[dropped]\na = nan\nb = 1.0"),
            Positions::from_toml("[dropped]\nb = 1.0")
        );
    }

    #[test]
    fn each_monitor_has_its_own_place() {
        let (settings, positions) = moved();
        assert_eq!(positions.spot(&settings, LAPTOP), Spot::Share(0.25));
        assert_eq!(positions.spot(&settings, DESK), Spot::BesideTray);
        assert_eq!(positions.spot(&settings, "new"), Spot::Offset(10.0));
    }

    #[test]
    fn moves_between_monitors_and_back_to_the_settings() {
        let (settings, mut positions) = moved();
        let both = [(1, LAPTOP), (2, DESK)];
        positions.move_to(&settings, LAPTOP);
        assert_eq!(positions.choose(&settings, &both), 0);
        assert_eq!(positions.spot(&settings, LAPTOP), Spot::Share(0.25));
        positions.dropped.clear();
        assert!(positions.differ_from(Some(DESK)));
        assert!(!positions.differ_from(Some(LAPTOP)));
        positions.clear(&settings);
        assert!(!positions.differ_from(None));
        assert!(positions.is_empty());
        assert_eq!(positions.spot(&settings, LAPTOP), Spot::Offset(10.0));
    }

    #[test]
    fn an_unplugged_monitor_is_remembered() {
        let (settings, positions) = moved();
        let docked = [(1, LAPTOP), (2, DESK)];
        assert_eq!(positions.choose(&settings, &docked), 1);
        assert_eq!(positions.choose(&settings, &docked[..1]), 0);
        assert_eq!(positions.choose(&settings, &docked), 1);
    }

    #[test]
    fn the_monitor_setting_counts_until_the_widget_is_moved() {
        let settings = Settings {
            monitor: 3,
            ..Settings::default()
        };
        let none = Positions::default();
        assert_eq!(none.choose(&settings, &[(1, "a"), (3, "c")]), 1);
        // That monitor has no taskbar.
        assert_eq!(none.choose(&settings, &[(1, "a"), (2, "b")]), 0);
    }

    #[test]
    fn changed_settings_win() {
        let (settings, original) = moved();
        let everywhere = |positions: &mut Positions, settings: Settings| {
            positions.reconcile(&settings, |_| settings.clone());
        };
        let mut same = original.clone();
        let wider = Settings {
            width: 500,
            ..settings.clone()
        };
        everywhere(&mut same, wider);
        assert_eq!(same, original);

        let mut other_monitor = original.clone();
        let second = Settings {
            monitor: 2,
            ..settings.clone()
        };
        everywhere(&mut other_monitor, second);
        assert_eq!(other_monitor.monitor, None);
        assert_eq!(other_monitor.dropped.len(), 2);

        for changed in [
            Settings {
                left_offset: 50,
                ..settings.clone()
            },
            Settings {
                place: Place::AfterApps,
                ..settings
            },
        ] {
            let mut positions = original.clone();
            // Until then they only don't count.
            assert_eq!(
                positions.spot(&changed, LAPTOP),
                changed.place.spot(changed.left_offset)
            );
            everywhere(&mut positions, changed);
            assert!(positions.dropped.is_empty() && positions.places.is_empty());
        }
    }

    #[test]
    fn a_monitor_with_its_own_settings_keeps_its_place() {
        let base = Settings::default();
        let own = Settings {
            place: Place::BesideTray,
            ..base.clone()
        };
        let mut positions = Positions::default();
        positions.record(&base, &own, DESK, Dropped::Share(0.5));
        positions.record(&base, &base, LAPTOP, Dropped::Share(0.1));
        let on = |monitor: &str| if monitor == DESK { &own } else { &base }.clone();
        let mut same = positions.clone();
        same.reconcile(&base, on);
        assert_eq!(same, positions);
        assert_eq!(positions.spot(&own, DESK), Spot::Share(0.5));
        assert_eq!(positions.spot(&base, LAPTOP), Spot::Share(0.1));
        // Without its own settings, that place is out of date.
        same.reconcile(&base, |_| base.clone());
        assert_eq!(same.spot(&base, DESK), Spot::Offset(10.0));
        assert_eq!(same.spot(&base, LAPTOP), Spot::Share(0.1));
    }

    #[test]
    fn every_widget_has_its_own_places() {
        let mut config = Config::default();
        let name = config.add_widget();
        let mut places = Places::default();
        assert!(places.is_empty() && places.of(&name).is_empty());
        let settings = config.base.clone();
        places
            .of_mut("")
            .record(&settings, &settings, LAPTOP, Dropped::Share(0.25));
        places
            .of_mut(&name)
            .record(&settings, &settings, DESK, Dropped::At(Place::AfterApps));
        places.of_mut(&name).float_at(
            &settings,
            Floating {
                monitor: DESK.into(),
                x: 0.5,
                y: 2.0,
            },
        );
        let text = places.to_toml();
        assert_eq!(Places::from_toml(&text), places);
        // Version 0.2 reads the same file.
        assert_eq!(Positions::from_toml(&text), *places.of(""));
        assert_eq!(places.of(&name).floating().unwrap().y, 1.0);
        assert_eq!(places.of(&name).spot(&settings, DESK), Spot::AfterApps);
        let mut same = places.clone();
        same.reconcile(&config);
        assert_eq!(same, places);
        config.remove(&Scope::Widget(name.clone()));
        same.reconcile(&config);
        assert!(same.of(&name).is_empty());
        assert!(!same.of("").is_empty());
        assert_eq!(Places::from_toml("= broken"), Places::default());
    }
}
