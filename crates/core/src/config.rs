//! The settings file: the settings themselves, and what differs on some
//! monitors, for extra widgets and in profiles.

use serde::{Deserialize, Serialize};
use toml::Table;

use crate::action::Action;
use crate::clock::{self, Stamp};
use crate::item::Item;
use crate::reading::Reading;
use crate::settings::{Settings, CONTENT_KEYS, LOOK_KEYS, MOUSE_KEYS, PLACE_KEYS};
use crate::themes;

/// When a profile takes over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Trigger {
    /// Only when it is chosen in a menu.
    #[default]
    ByHand,
    Game,
    Battery,
    /// While one of some apps is in front.
    Apps,
    Hours,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub when: Trigger,
    /// Names such as `code.exe`, with commas between them.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub apps: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub to: String,
    /// Done once when the profile starts.
    pub action: Action,
    pub changes: Table,
}

/// Changes for one monitor or for one more widget.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Layer {
    /// The path of a monitor, or the name of a widget.
    pub name: String,
    pub changes: Table,
}

/// Which part of the settings file is meant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Everything,
    Monitor(String),
    Widget(String),
    Profile(String),
}

/// What decides which profile is active.
#[derive(Clone, Copy, Debug, Default)]
pub struct Surroundings<'a> {
    pub in_game: bool,
    pub on_battery: bool,
    /// The file name of the program in front, such as `code.exe`.
    pub app: &'a str,
    pub time: Stamp,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    pub base: Settings,
    pub monitors: Vec<Layer>,
    pub widgets: Vec<Layer>,
    pub profiles: Vec<Profile>,
}

impl From<Settings> for Config {
    fn from(base: Settings) -> Self {
        Self {
            base,
            ..Self::default()
        }
    }
}

impl Config {
    pub fn from_toml(text: &str) -> (Self, Vec<String>) {
        let mut table = match text.parse::<Table>() {
            Ok(table) => table,
            Err(_) => {
                let (base, problems) = Settings::from_toml(text);
                return (base.into(), problems);
            }
        };
        let mut problems = Vec::new();
        let monitors = list(&mut table, "monitors", &mut problems);
        let widgets = list(&mut table, "widgets", &mut problems);
        let profiles = list(&mut table, "profiles", &mut problems);
        let (base, more) = Settings::from_table(table);
        problems.extend(more);
        let config = Self {
            base,
            monitors,
            widgets,
            profiles,
        };
        (config, problems)
    }

    pub fn to_toml(&self) -> String {
        let mut table = self.base.to_table();
        let mut add = |key: &str, layers: Result<toml::Value, _>| {
            if let Ok(toml::Value::Array(layers)) = layers {
                if !layers.is_empty() {
                    table.insert(key.into(), layers.into());
                }
            }
        };
        add("monitors", toml::Value::try_from(&self.monitors));
        add("widgets", toml::Value::try_from(&self.widgets));
        add("profiles", toml::Value::try_from(&self.profiles));
        toml::to_string(&table).unwrap_or_default()
    }

    fn changes(&self, scope: &Scope) -> Option<&Table> {
        let find = |layers: &'static str, name: &String| {
            let layers = match layers {
                "monitors" => &self.monitors,
                _ => &self.widgets,
            };
            layers.iter().find(|l| l.name == *name).map(|l| &l.changes)
        };
        match scope {
            Scope::Everything => None,
            Scope::Monitor(name) => find("monitors", name),
            Scope::Widget(name) => find("widgets", name),
            Scope::Profile(name) => {
                let profile = self.profiles.iter().find(|p| p.name == *name);
                profile.map(|p| &p.changes)
            }
        }
    }

    /// The settings with the changes of these parts on top, the last ones last.
    /// With a date, the look of the season comes before them.
    pub fn settings(&self, scopes: &[Scope], date: Option<Stamp>) -> Settings {
        let mut settings = self.base.clone();
        if let Some(theme) = date
            .filter(|_| settings.follow_seasons)
            .and_then(themes::of_season)
        {
            settings.change(&theme.changes());
        }
        for changes in scopes.iter().filter_map(|scope| self.changes(scope)) {
            settings.change(changes);
        }
        settings.sanitize();
        settings
    }

    /// Whether one of these settings is different there.
    pub fn sets(&self, scope: &Scope, keys: &[&str]) -> bool {
        let changes = self.changes(scope);
        changes.is_some_and(|changes| keys.iter().any(|key| changes.contains_key(*key)))
    }

    /// Whether something is different there.
    pub fn is_changed(&self, scope: &Scope) -> bool {
        self.changes(scope).is_some_and(|table| !table.is_empty())
    }

    /// Keeps only what differs from the settings for everything.
    pub fn store(&mut self, scope: &Scope, settings: &Settings) {
        if *scope == Scope::Everything {
            self.base = settings.clone();
            return;
        }
        let base = self.base.to_table();
        let mut changes = settings.to_table();
        changes.retain(|key, value| allowed(scope, key) && base.get(key) != Some(value));
        match scope {
            Scope::Everything => {}
            Scope::Monitor(name) => set(&mut self.monitors, name, changes),
            Scope::Widget(name) => set(&mut self.widgets, name, changes),
            Scope::Profile(name) => {
                if let Some(profile) = self.profiles.iter_mut().find(|p| p.name == *name) {
                    profile.changes = changes;
                }
            }
        }
        // A monitor without changes is like all others. An extra widget stays.
        self.monitors.retain(|layer| !layer.changes.is_empty());
    }

    pub fn remove(&mut self, scope: &Scope) {
        match scope {
            Scope::Everything => {}
            Scope::Monitor(name) => self.monitors.retain(|l| l.name != *name),
            Scope::Widget(name) => self.widgets.retain(|l| l.name != *name),
            Scope::Profile(name) => self.profiles.retain(|p| p.name != *name),
        }
    }

    /// Adds a widget and returns its name.
    pub fn add_widget(&mut self) -> String {
        let name = (2..)
            .map(|number| number.to_string())
            .find(|name| !self.widgets.iter().any(|w| w.name == *name))
            .unwrap_or_default();
        self.widgets.push(Layer {
            name: name.clone(),
            changes: Table::new(),
        });
        name
    }

    pub fn profile(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|profile| profile.name == name)
    }

    /// The first profile whose time has come.
    pub fn active_profile(&self, surroundings: Surroundings) -> Option<&Profile> {
        self.profiles.iter().find(|profile| match profile.when {
            Trigger::ByHand => false,
            Trigger::Game => surroundings.in_game,
            Trigger::Battery => surroundings.on_battery,
            Trigger::Apps => profile
                .apps
                .split(',')
                .map(str::trim)
                .any(|app| !app.is_empty() && is_app(app, surroundings.app)),
            Trigger::Hours => clock::within(
                surroundings.time.minute_of_day(),
                &profile.from,
                &profile.to,
            ),
        })
    }

    /// Every command that these settings would run, such as scripts.
    pub fn commands(&self) -> Vec<String> {
        let mut commands = Vec::new();
        let mut collect = |settings: &Settings| {
            let items = settings.items.iter();
            let views = settings.views.iter().flat_map(|view| &view.items);
            for item in items.chain(views) {
                match item.action() {
                    Some(Action::Run(command)) => commands.push(command),
                    _ if item.reading == Reading::Script => {
                        commands.push(item.source.clone());
                    }
                    _ => {}
                }
            }
            let clicks = [
                &settings.left_click,
                &settings.double_click,
                &settings.middle_click,
                &settings.right_click,
            ];
            let rules = settings.rules.iter().map(|rule| &rule.action);
            for action in clicks.into_iter().chain(rules) {
                if let Action::Run(command) = action {
                    commands.push(command.clone());
                }
            }
            let sounds = settings.rules.iter().map(|rule| &rule.sound);
            commands.extend(sounds.filter(|sound| is_far(sound)).cloned());
        };
        collect(&self.base);
        for scope in self.scopes() {
            collect(&self.settings(&[scope], None));
        }
        for profile in &self.profiles {
            if let Action::Run(command) = &profile.action {
                commands.push(command.clone());
            }
        }
        commands.sort();
        commands.dedup();
        commands.retain(|command| !command.is_empty());
        commands
    }

    /// Takes out everything that would start a program, for settings that come
    /// from someone else.
    pub fn drop_commands(&mut self) {
        let runs = |action: &Action| matches!(action, Action::Run(_));
        let clean = |settings: &mut Settings| {
            let stays = |item: &Item| {
                item.reading != Reading::Script && !item.action().is_some_and(|a| runs(&a))
            };
            settings.items.retain(stays);
            for view in &mut settings.views {
                view.items.retain(stays);
            }
            let clicks = [
                &mut settings.left_click,
                &mut settings.double_click,
                &mut settings.middle_click,
                &mut settings.right_click,
            ];
            let rules = settings.rules.iter_mut().map(|rule| &mut rule.action);
            for action in clicks.into_iter().chain(rules).filter(|a| runs(a)) {
                *action = Action::Nothing;
            }
            for rule in settings.rules.iter_mut().filter(|r| is_far(&r.sound)) {
                rule.sound.clear();
            }
        };
        let layers = self.scopes().into_iter().map(|scope| {
            let mut settings = self.settings(std::slice::from_ref(&scope), None);
            clean(&mut settings);
            (scope, settings)
        });
        let layers: Vec<_> = layers.collect();
        clean(&mut self.base);
        for (scope, settings) in layers {
            self.store(&scope, &settings);
        }
        for profile in self.profiles.iter_mut().filter(|p| runs(&p.action)) {
            profile.action = Action::Nothing;
        }
    }

    fn scopes(&self) -> Vec<Scope> {
        let monitors = self.monitors.iter().map(|l| Scope::Monitor(l.name.clone()));
        let widgets = self.widgets.iter().map(|l| Scope::Widget(l.name.clone()));
        let profiles = self.profiles.iter().map(|p| Scope::Profile(p.name.clone()));
        monitors.chain(widgets).chain(profiles).collect()
    }
}

/// Whether a setting can be different there.
pub fn allowed(scope: &Scope, key: &str) -> bool {
    match scope {
        Scope::Everything => true,
        // Which monitor it is on isn't up to the monitor.
        Scope::Monitor(_) => {
            [CONTENT_KEYS, LOOK_KEYS, PLACE_KEYS, MOUSE_KEYS]
                .iter()
                .any(|keys| keys.contains(&key))
                && !matches!(
                    key,
                    "monitor"
                        | "allMonitors"
                        | "moveHotkey"
                        | "hideHotkey"
                        | "viewHotkey"
                        | "updateInterval"
                )
        }
        Scope::Widget(_) => {
            [CONTENT_KEYS, LOOK_KEYS, PLACE_KEYS, MOUSE_KEYS]
                .iter()
                .any(|keys| keys.contains(&key))
                && !matches!(
                    key,
                    "moveHotkey" | "hideHotkey" | "viewHotkey" | "updateInterval"
                )
        }
        Scope::Profile(_) => ![
            crate::settings::APP_KEYS,
            crate::settings::LINK_KEYS,
            crate::settings::HISTORY_KEYS,
        ]
        .iter()
        .any(|keys| keys.contains(&key)),
    }
}

/// A file on another PC. Windows signs in there to open it, so it matters whose
/// PC that is.
fn is_far(file: &str) -> bool {
    file.starts_with(r"\\") || file.starts_with("//")
}

fn is_app(wanted: &str, name: &str) -> bool {
    let plain = |name: &str| name.to_lowercase().trim_end_matches(".exe").to_owned();
    plain(wanted) == plain(name)
}

fn set(layers: &mut Vec<Layer>, name: &str, changes: Table) {
    match layers.iter_mut().find(|layer| layer.name == name) {
        Some(layer) => layer.changes = changes,
        None => layers.push(Layer {
            name: name.into(),
            changes,
        }),
    }
}

fn list<T: serde::de::DeserializeOwned>(
    table: &mut Table,
    key: &str,
    problems: &mut Vec<String>,
) -> Vec<T> {
    let Some(value) = table.remove(key) else {
        return Vec::new();
    };
    let toml::Value::Array(entries) = value else {
        problems.push(format!("invalid value for '{key}' ignored"));
        return Vec::new();
    };
    let count = entries.len();
    let entries: Vec<T> = entries
        .into_iter()
        .filter_map(|entry| entry.try_into().ok())
        .collect();
    if entries.len() < count {
        problems.push(format!("invalid entries of '{key}' ignored"));
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::Item;
    use crate::reading::Reading;
    use crate::settings::LayoutMode;

    fn monitor() -> Scope {
        Scope::Monitor(r"\\?\DISPLAY#A".into())
    }

    #[test]
    fn keeps_only_what_is_different() {
        let mut config = Config::default();
        let mut settings = config.settings(&[monitor()], None);
        settings.width = 200;
        settings.check_updates = true;
        config.store(&monitor(), &settings);
        assert_eq!(config.monitors[0].changes.len(), 1);
        assert!(config.is_changed(&monitor()));
        // Later changes for everything still reach this monitor.
        config.base.font_size = 13;
        let there = config.settings(&[monitor()], None);
        assert_eq!((there.width, there.font_size), (200, 13));
        assert!(!there.check_updates);
        config.store(&monitor(), &config.base.clone());
        assert!(config.monitors.is_empty());
    }

    #[test]
    fn round_trips_with_everything_in_it() {
        let mut config = Config::default();
        let name = config.add_widget();
        assert_eq!(name, "2");
        let widget = Scope::Widget(name);
        let mut settings = config.settings(std::slice::from_ref(&widget), None);
        settings.preferred_layout = LayoutMode::Custom;
        settings.items.push(Item::default());
        config.store(&widget, &settings);
        config.profiles.push(Profile {
            name: "Gaming".into(),
            when: Trigger::Game,
            action: Action::Performance,
            ..Profile::default()
        });
        let (loaded, problems) = Config::from_toml(&config.to_toml());
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(loaded, config);
        assert_eq!(config.add_widget(), "3");
        config.remove(&widget);
        assert_eq!(config.widgets.len(), 1);
    }

    #[test]
    fn reads_the_file_of_an_older_version() {
        let (config, problems) = Config::from_toml("width = 300\nshowNetwork = true\n");
        assert!(problems.is_empty());
        assert_eq!(config.base.width, 300);
        assert!(config.base.show_network && config.profiles.is_empty());
        let (config, problems) = Config::from_toml("width = = 1");
        assert_eq!((config, problems.len()), (Config::default(), 1));
    }

    #[test]
    fn the_first_profile_that_fits_wins() {
        let profile = |name: &str, when| Profile {
            name: name.into(),
            when,
            apps: "Code.exe, word".into(),
            from: "9:00".into(),
            to: "17:00".into(),
            ..Profile::default()
        };
        let config = Config {
            profiles: vec![
                profile("hand", Trigger::ByHand),
                profile("game", Trigger::Game),
                profile("apps", Trigger::Apps),
                profile("battery", Trigger::Battery),
                profile("hours", Trigger::Hours),
            ],
            ..Config::default()
        };
        let name = |surroundings| {
            let profile = config.active_profile(surroundings);
            profile.map(|p| p.name.as_str())
        };
        let nothing = Surroundings::default();
        assert_eq!(name(nothing), None);
        let in_game = Surroundings {
            in_game: true,
            on_battery: true,
            ..nothing
        };
        assert_eq!(name(in_game), Some("game"));
        for (app, expected) in [
            ("code.EXE", Some("apps")),
            ("WORD.exe", Some("apps")),
            ("", None),
        ] {
            assert_eq!(name(Surroundings { app, ..nothing }), expected, "{app}");
        }
        let time = Stamp {
            hour: 10,
            ..Stamp::default()
        };
        assert_eq!(name(Surroundings { time, ..nothing }), Some("hours"));
    }

    #[test]
    fn lists_the_programs_it_would_run() {
        let mut config = Config::default();
        assert!(config.commands().is_empty());
        config.base.left_click = Action::Run("a.exe".into());
        config.base.items.push(Item {
            source: "b.cmd".into(),
            ..Item::new(Reading::Script, crate::item::Look::Text)
        });
        config.profiles.push(Profile {
            action: Action::Run("c.exe".into()),
            ..Profile::default()
        });
        assert_eq!(config.commands(), ["a.exe", "b.cmd", "c.exe"]);
    }

    #[test]
    fn takes_out_the_programs_it_would_run() {
        let run = |name: &str| Action::Run(name.into());
        let script = Item {
            source: "b.cmd".into(),
            ..Item::new(Reading::Script, crate::item::Look::Text)
        };
        let mut config = Config::default();
        config.base.left_click = run("a.exe");
        config.base.scroll = crate::settings::Scroll::Volume;
        config.base.items.push(script.clone());
        config.base.views = crate::item::ready_made_views();
        config.base.views[0].items.push(script);
        config.base.rules[0].action = run("d.exe");
        config.base.rules[0].sound = r"\\there\share\a.wav".into();
        let widget = Scope::Widget(config.add_widget());
        let mut settings = config.settings(std::slice::from_ref(&widget), None);
        settings.middle_click = run("e.exe");
        settings.font_size = 20;
        config.store(&widget, &settings);
        config.profiles.push(Profile {
            action: run("c.exe"),
            ..Profile::default()
        });
        assert_eq!(config.commands().len(), 6, "{:?}", config.commands());
        config.drop_commands();
        assert!(config.commands().is_empty(), "{:?}", config.commands());
        // Everything else stays.
        assert_eq!(config.base.scroll, crate::settings::Scroll::Volume);
        assert_eq!(config.settings(&[widget], None).font_size, 20);
        let views = crate::item::ready_made_views();
        assert_eq!(config.base.views, views);
    }
}
