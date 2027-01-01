//! More widgets, monitors with settings of their own, and profiles.

use eframe::egui::*;

use barometer_core::config::{Config, Profile, Scope, Trigger};
use barometer_core::item::{Item, Look};
use barometer_core::lang::{fill, tr};
use barometer_core::reading::Reading;
use barometer_core::settings::{Labels, LayoutMode, Settings};

use super::position::describe;
use super::Page;
use crate::settings_window::controls::*;
use crate::settings_window::Window;

#[derive(Default)]
pub struct State {
    /// The profile that shows its settings.
    open: Option<usize>,
}

const TRIGGERS: [(Trigger, &str); 5] = [
    (Trigger::ByHand, "Only when I choose it"),
    (Trigger::Game, "During games"),
    (Trigger::Battery, "On battery"),
    (Trigger::Apps, "While an app is in front"),
    (Trigger::Hours, "At some hours"),
];

/// Something to start from.
#[derive(Clone, Copy)]
enum Template {
    Gaming,
    Work,
    Battery,
    Empty,
}

impl Template {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Gaming, "Gaming"),
        (Self::Work, "Work"),
        (Self::Battery, "On battery"),
        (Self::Empty, "Empty"),
    ];

    fn profile(self, name: String, base: &Settings) -> Profile {
        let mut profile = Profile {
            name,
            ..Profile::default()
        };
        let mut settings = base.clone();
        let own = |settings: &mut Settings, items: Vec<Item>| {
            settings.preferred_layout = LayoutMode::Custom;
            settings.items = items;
        };
        match self {
            Self::Gaming => {
                profile.when = Trigger::Game;
                own(
                    &mut settings,
                    vec![
                        Item::new(Reading::GpuUse, Look::Graph).with(Reading::GpuTemp),
                        Item::new(Reading::CpuUse, Look::Graph).with(Reading::CpuTemp),
                        Item::new(Reading::Vram, Look::Bar).with(Reading::Vram),
                        Item::new(Reading::Fps, Look::Text),
                    ],
                );
            }
            Self::Work => {
                profile.when = Trigger::Hours;
                (profile.from, profile.to) = ("09:00".into(), "17:00".into());
                settings.preferred_layout = LayoutMode::CompactOneRow;
                settings.labels = Labels::Icons;
            }
            Self::Battery => {
                profile.when = Trigger::Battery;
                settings.update_interval = settings.update_interval.max(3);
                settings.smooth_graphs = false;
                own(
                    &mut settings,
                    vec![
                        Item::new(Reading::Battery, Look::Bar),
                        Item::new(Reading::BatteryTime, Look::Text),
                        Item::new(Reading::CpuUse, Look::Text),
                        Item::new(Reading::Ram, Look::Text),
                    ],
                );
            }
            Self::Empty => {}
        }
        let mut config = Config {
            base: base.clone(),
            profiles: vec![profile],
            ..Config::default()
        };
        let scope = Scope::Profile(config.profiles[0].name.clone());
        config.store(&scope, &settings);
        config.profiles.remove(0)
    }
}

/// The first of `Work`, `Work 2` and so on that nothing is called yet.
fn free_name(profiles: &[Profile], wanted: &str) -> String {
    let taken = |name: &str| profiles.iter().any(|profile| profile.name == name);
    (1..)
        .map(|number| match number {
            1 => wanted.to_owned(),
            _ => format!("{wanted} {number}"),
        })
        .find(|name| !taken(name))
        .unwrap_or_default()
}

/// How many settings are different there.
fn differences(count: usize) -> String {
    match count {
        0 => tr("Uses the settings for everything.").into(),
        1 => tr("1 setting differs.").into(),
        _ => fill(tr("{} settings differ."), &[&count.to_string()]),
    }
}

impl Window {
    pub(super) fn profiles(&mut self, ui: &mut Ui) {
        self.look_around(ui.ctx());
        let mut change = None;
        self.widgets(ui, &mut change);
        self.monitors(ui, &mut change);
        self.profile_list(ui, &mut change);
        if let Some(scope) = change {
            let ctx = ui.ctx().clone();
            self.go_to(Page::Content);
            self.choose_scope(&ctx, scope);
        }
    }

    fn widgets(&mut self, ui: &mut Ui, change: &mut Option<Scope>) {
        let (mut remove, mut add) = (None, false);
        heading(ui, "Widgets");
        card(ui, |ui| {
            let title = "The first widget";
            let details = "It uses the settings for everything.";
            if button(ui, title, details, "Change") {
                *change = Some(Scope::Everything);
            }
            for widget in &self.config.widgets {
                let title = fill(tr("Widget {}"), &[&widget.name]);
                let details = differences(widget.changes.len());
                let scope = Scope::Widget(widget.name.clone());
                buttons(ui, title, details, |pressed| match pressed {
                    Press::Remove => remove = Some(scope),
                    Press::Change => *change = Some(scope),
                });
            }
            let title = "Another widget";
            let details = "With its own content, look and place, on the same taskbar or another.";
            add = button(ui, title, details, "Add");
        });
        if let Some(scope) = remove {
            self.config.remove(&scope);
        }
        if add {
            *change = Some(Scope::Widget(self.config.add_widget()));
        }
    }

    fn monitors(&mut self, ui: &mut Ui, change: &mut Option<Scope>) {
        let present = &self.pages.around.monitors;
        let mut all: Vec<(String, String)> = present
            .iter()
            .map(|monitor| (monitor.path.clone(), describe(monitor)))
            .collect();
        for layer in &self.config.monitors {
            if !all.iter().any(|(path, _)| *path == layer.name) {
                all.push((layer.name.clone(), tr("Not connected").into()));
            }
        }
        if all.len() < 2 {
            return;
        }
        let mut remove = None;
        heading(ui, "Monitors");
        card(ui, |ui| {
            for (path, name) in all {
                let title = fill(tr("Monitor {}"), &[&name]);
                let layer = self.config.monitors.iter().find(|l| l.name == path);
                let count = layer.map_or(0, |layer| layer.changes.len());
                let details = differences(count);
                let scope = Scope::Monitor(path);
                if count == 0 {
                    if button(ui, title, details, "Change") {
                        *change = Some(scope);
                    }
                    continue;
                }
                buttons(ui, title, details, |pressed| match pressed {
                    Press::Remove => remove = Some(scope),
                    Press::Change => *change = Some(scope),
                });
            }
        });
        if !self.config.base.all_monitors {
            hint(
                ui,
                "The widget is on one of them. Position has a setting to show it on all.",
            );
        }
        if let Some(scope) = remove {
            self.config.remove(&scope);
        }
    }

    fn profile_list(&mut self, ui: &mut Ui, change: &mut Option<Scope>) {
        const BUTTONS: f32 = 2.0 * 36.0;
        heading(ui, "Profiles");
        hint(
            ui,
            "A profile changes some settings for a while. The first one on the list that fits \
             is used. You can also choose one in the widget's menu.",
        );
        if !is_searching() {
            ui.add_space(4.0);
        }
        let count = self.config.profiles.len();
        let (mut swap, mut remove) = (None, None);
        card(ui, |ui| {
            for index in 0..count {
                let mut profile = self.config.profiles[index].clone();
                let mut open = self.pages.profiles.open == Some(index);
                let was_open = open;
                let when = TRIGGERS.iter().find(|(when, _)| *when == profile.when);
                let when = when.map_or("", |(_, name)| tr(name));
                let details = format!("{when}. {}", differences(profile.changes.len()));
                ui.push_id(("profile", index), |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let name = profile.name.clone();
                    opening(ui, name.clone(), details, &mut open, BUTTONS, |ui| {
                        let step = |ui: &mut Ui, on: bool, symbol: &str, action: &str| {
                            let name = format!("{action}: {name}");
                            ui.add_enabled_ui(on, |ui| icon_button(ui, symbol, &name).clicked())
                                .inner
                        };
                        if step(ui, index + 1 < count, "\u{E74B}", tr("Later")) {
                            swap = Some((index, index + 1));
                        }
                        if step(ui, index > 0, "\u{E74A}", tr("Earlier")) {
                            swap = Some((index - 1, index));
                        }
                    });
                    if open || is_searching() {
                        match self.profile(ui, &mut profile, index) {
                            Some(Press::Change) => {
                                *change = Some(Scope::Profile(profile.name.clone()));
                            }
                            Some(Press::Remove) => remove = Some(index),
                            None => {}
                        }
                    }
                });
                if open != was_open {
                    self.pages.profiles.open = open.then_some(index);
                }
                if profile != self.config.profiles[index] {
                    self.config.profiles[index] = profile;
                }
            }
            let title = "Another profile";
            let details = "Start from one of these, and change what you like.";
            row(ui, title, details, CONTROL_WIDTH, |ui| {
                drop_down(ui, CONTROL_WIDTH, tr(title), tr("Add a profile"), |ui| {
                    for (template, name) in Template::ALL {
                        if ui.selectable_label(false, tr(name)).clicked() {
                            let wanted = match template {
                                Template::Empty => tr("Profile"),
                                _ => tr(name),
                            };
                            let name = free_name(&self.config.profiles, wanted);
                            let profile = template.profile(name, &self.config.base);
                            self.config.profiles.push(profile);
                            self.pages.profiles.open = Some(self.config.profiles.len() - 1);
                            ui.close();
                        }
                    }
                });
            });
        });
        if let Some((a, b)) = swap {
            self.config.profiles.swap(a, b);
            self.pages.profiles.open = None;
        }
        if let Some(index) = remove {
            self.config.profiles.remove(index);
            self.pages.profiles.open = None;
        }
    }

    fn profile(&mut self, ui: &mut Ui, profile: &mut Profile, index: usize) -> Option<Press> {
        let others = &self.config.profiles;
        let free = |name: &str| {
            let mut others = others.iter().enumerate();
            !name.trim().is_empty() && !others.any(|(i, p)| i != index && p.name == name)
        };
        checked_text(
            ui,
            "Name",
            "For the menu and this list.",
            "It needs a name that no other profile has.",
            &mut profile.name,
            free,
        );
        choice(ui, "When to use it", "", &mut profile.when, &TRIGGERS);
        match profile.when {
            Trigger::Apps => text(
                ui,
                "Apps",
                "The names of their programs, with commas between them.",
                &mut profile.apps,
                "code.exe, winword.exe",
            ),
            Trigger::Hours => hours(
                ui,
                "Hours",
                "They may go past midnight.",
                &mut profile.from,
                &mut profile.to,
            ),
            _ => {}
        }
        action(
            ui,
            &mut self.files,
            "Also do this",
            "Once, when the profile starts.",
            &mut profile.action,
        );
        let mut pressed = None;
        let title = "What it changes";
        let details = "Opens What to show. Every page with \u{201C}Settings for\u{201D} at its \
                       top can be different here.";
        row(ui, title, details, CONTROL_WIDTH + 40.0, |ui| {
            if ui.button(tr("Remove the profile")).clicked() {
                pressed = Some(Press::Remove);
            }
            if ui.add(main_button(tr("Change"), ui)).clicked() {
                pressed = Some(Press::Change);
            }
        });
        pressed
    }
}

#[derive(Clone, Copy)]
enum Press {
    Change,
    Remove,
}

/// A row for something that can be changed or removed.
fn buttons(ui: &mut Ui, title: String, details: String, then: impl FnOnce(Press)) {
    let mut pressed = None;
    row(ui, title.clone(), details, CONTROL_WIDTH, |ui| {
        for (label, press) in [("Remove", Press::Remove), ("Change", Press::Change)] {
            let label = tr(label);
            let button = ui.add(Button::new(label).min_size(vec2(0.0, 32.0)));
            if button
                .accessible_name(format!("{label}: {title}"))
                .clicked()
            {
                pressed = Some(press);
            }
        }
    });
    if let Some(press) = pressed {
        then(press);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use barometer_core::action::Action;

    #[test]
    fn templates_change_only_a_little() {
        let base = Settings::default();
        for (template, name) in Template::ALL {
            let profile = template.profile(name.into(), &base);
            assert_eq!(profile.name, name);
            assert_eq!(profile.action, Action::Nothing);
            let empty = matches!(template, Template::Empty);
            assert_eq!(profile.changes.is_empty(), empty, "{name}");
            assert!(profile.changes.len() < 6, "{name}: {:?}", profile.changes);
        }
    }

    #[test]
    fn finds_a_free_name() {
        let named = |name: &str| Profile {
            name: name.into(),
            ..Profile::default()
        };
        assert_eq!(free_name(&[], "Work"), "Work");
        assert_eq!(free_name(&[named("Work")], "Work"), "Work 2");
        let both = [named("Work"), named("Work 2")];
        assert_eq!(free_name(&both, "Work"), "Work 3");
    }
}
