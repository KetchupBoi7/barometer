//! Places the widget was moved to by hand, one for each monitor.
//!
//! They are kept apart from the settings: the widget writes these, and the
//! settings window writes those. A position counts until one of the settings it
//! replaced is changed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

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
    fn by(settings: &Settings) -> Self {
        Self {
            monitor: settings.monitor,
            place: settings.place,
            left_offset: settings.left_offset,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Positions {
    /// The monitor the widget was moved to, by its device path. Windows can
    /// renumber monitors, but this stays.
    monitor: Option<String>,
    replaced: Option<Replaced>,
    dropped: BTreeMap<String, Dropped>,
}

impl Positions {
    /// An unreadable file is as good as none: the settings still apply.
    pub fn from_toml(text: &str) -> Self {
        let mut positions: Self = toml::from_str(text).unwrap_or_default();
        positions
            .dropped
            .retain(|_, dropped| !matches!(dropped, Dropped::Share(share) if !share.is_finite()));
        positions
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.monitor.is_none() && self.dropped.is_empty()
    }

    /// Whether this puts the widget anywhere else than the settings do, which
    /// is on this monitor.
    pub fn differ_from(&self, monitor: Option<&str>) -> bool {
        let elsewhere = self.monitor.is_some() && self.monitor.as_deref() != monitor;
        elsewhere || !self.dropped.is_empty()
    }

    /// Drops what a change of settings made out of date.
    pub fn reconcile(&mut self, settings: &Settings) {
        let new = Replaced::by(settings);
        let Some(old) = self.replaced.replace(new.clone()) else {
            return;
        };
        if old.monitor != new.monitor {
            self.monitor = None;
        }
        if (old.place, old.left_offset) != (new.place, new.left_offset) {
            self.dropped.clear();
        }
    }

    pub fn record(&mut self, settings: &Settings, monitor: &str, dropped: Dropped) {
        self.replaced = Some(Replaced::by(settings));
        self.monitor = Some(monitor.to_owned());
        self.dropped.insert(monitor.to_owned(), dropped);
    }

    /// Moves the widget to another monitor, to the place it last had there.
    pub fn move_to(&mut self, settings: &Settings, monitor: &str) {
        self.replaced = Some(Replaced::by(settings));
        self.monitor = Some(monitor.to_owned());
    }

    /// Goes back to what the settings say.
    pub fn clear(&mut self, settings: &Settings) {
        *self = Self {
            replaced: Some(Replaced::by(settings)),
            ..Self::default()
        };
    }

    /// Where the widget goes on a monitor.
    pub fn spot(&self, settings: &Settings, monitor: &str) -> Spot {
        match self.dropped.get(monitor) {
            Some(Dropped::Share(share)) => Spot::Share(share.clamp(0.0, 1.0)),
            Some(Dropped::At(place)) => place.spot(settings.left_offset),
            None => settings.place.spot(settings.left_offset),
        }
    }

    /// Which taskbar has the widget: the number of its monitor and the device
    /// path are given for each. A missing one is replaced by the first, which
    /// is the primary monitor's, until it is back.
    pub fn choose(&self, settings: &Settings, taskbars: &[(i32, &str)]) -> usize {
        let found = match &self.monitor {
            Some(monitor) => taskbars.iter().position(|(_, path)| path == monitor),
            None => taskbars
                .iter()
                .position(|(number, _)| *number == settings.monitor),
        };
        found.unwrap_or(0)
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
        positions.record(&settings, LAPTOP, Dropped::Share(0.25));
        positions.record(&settings, DESK, Dropped::At(Place::BesideTray));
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
        let mut same = original.clone();
        same.reconcile(&Settings {
            width: 500,
            ..settings.clone()
        });
        assert_eq!(same, original);

        let mut other_monitor = original.clone();
        other_monitor.reconcile(&Settings {
            monitor: 2,
            ..settings.clone()
        });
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
            positions.reconcile(&changed);
            assert!(positions.dropped.is_empty());
        }
    }
}
