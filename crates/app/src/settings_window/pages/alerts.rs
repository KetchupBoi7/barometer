//! Alerts: when a reading changes its colour, and when it says so.

use std::path::Path;

use eframe::egui::*;

use barometer_core::action::Action;
use barometer_core::lang::{fill, tr};
use barometer_core::limits;
use barometer_core::reading::{Kind, Reading};
use barometer_core::rules::{Rule, When, USUAL_SOUND};
use barometer_core::settings::Settings;

use super::items::{describe, source_of};
use crate::settings_window::controls::*;
use crate::settings_window::files::{Ask, Files};
use crate::settings_window::{Lists, Window};
use crate::voice;

#[derive(Default)]
pub struct State {
    /// The alert that shows its settings.
    open: Option<usize>,
}

impl Window {
    pub(super) fn alerts(&mut self, ui: &mut Ui) {
        heading(ui, "Colors");
        colors(ui, &mut self.settings);
        heading(ui, "Notifications");
        card(ui, |ui| {
            toggle(
                ui,
                "Alerts",
                "Windows shows a notification when something on the list happens.",
                &mut self.settings.alerts,
            );
        });
        if !self.settings.alerts {
            return;
        }
        ui.add_space(4.0);
        self.rules(ui);
        quiet(ui, &mut self.settings);
    }

    fn rules(&mut self, ui: &mut Ui) {
        // Each is a row of its own making, so there is nothing to search for.
        if is_searching() {
            return;
        }
        let units = self.settings.units();
        let mut remove = None;
        card(ui, |ui| {
            for index in 0..self.settings.rules.len() {
                let mut rule = self.settings.rules[index].clone();
                let mut open = self.pages.alerts.open == Some(index);
                let was_open = open;
                let title = rule.describe(&self.settings);
                let mut details = what_happens(&rule);
                if open {
                    let slot = rule.slot();
                    let now = describe(self.preview.latest(), &slot, units);
                    self.pages.wanted.insert(slot);
                    let now = now.unwrap_or_else(|missing| missing.why());
                    details = format!("{details}\n{}", fill(tr("Now: {}"), &[&now]));
                }
                ui.push_id(index, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    opening(ui, title.clone(), details, &mut open, 48.0, |ui| {
                        switch(ui, &title, &mut rule.on);
                    });
                    if open && self.rule(ui, &mut rule) {
                        remove = Some(index);
                    }
                });
                if open != was_open {
                    self.pages.alerts.open = open.then_some(index);
                }
                if rule != self.settings.rules[index] {
                    rule.sanitize();
                    self.settings.rules[index] = rule;
                }
            }
            let details = "For anything barometer can read, such as a full disk.";
            row(ui, "Another alert", details, CONTROL_WIDTH, |ui| {
                if ui.button(tr("Add an alert")).clicked() {
                    self.settings.rules.push(Rule::default());
                    self.pages.alerts.open = Some(self.settings.rules.len() - 1);
                }
            });
        });
        if let Some(index) = remove {
            self.settings.rules.remove(index);
            self.pages.alerts.open = None;
        }
    }

    /// The settings of one alert. Returns whether it should go.
    fn rule(&mut self, ui: &mut Ui, rule: &mut Rule) -> bool {
        let (lists, files) = (&self.lists, &mut self.files);
        condition(ui, rule, lists, files);
        toggle(
            ui,
            "Show a notification",
            "With the reading in it.",
            &mut rule.notify,
        );
        sound(ui, &mut rule.sound, files);
        action(
            ui,
            files,
            "Also do this",
            "Such as changing the power mode, or closing a program with a command.",
            &mut rule.action,
        );
        let details = "The page can be put back to its first list at the top.";
        button(ui, "Remove this alert", details, "Remove")
    }
}

/// Such as `Notification, sound, Next power mode`.
fn what_happens(rule: &Rule) -> String {
    let mut parts = Vec::new();
    if rule.notify {
        parts.push(tr("Notification").to_owned());
    }
    if !rule.sound.is_empty() {
        parts.push(tr("Sound").into());
    }
    if rule.action != Action::Nothing {
        parts.push(rule.action.title());
    }
    if parts.is_empty() {
        tr("Nothing happens yet").into()
    } else {
        parts.join(", ")
    }
}

/// What the limit of an alert is in, and the most it can be.
fn unit(reading: Reading) -> (&'static str, i32) {
    match reading.kind() {
        Kind::Percent | Kind::Memory => ("%", 100),
        Kind::Temperature => (" \u{B0}C", 150),
        Kind::Frequency => (" MHz", 10_000),
        Kind::Power => (" W", 2_000),
        Kind::Size => (" GB", 100_000),
        Kind::Rate => (" MB/s", 20_000),
        Kind::Fan => (" RPM", 20_000),
        Kind::Frames => (" FPS", 1_000),
        Kind::Delay => (" ms", 10_000),
        Kind::Duration => (tr(" min"), 100_000),
        Kind::Flag | Kind::Text | Kind::Other | Kind::Extra => ("", 1_000_000),
    }
}

/// What has to be the case for it.
fn condition(ui: &mut Ui, rule: &mut Rule, lists: &Lists, files: &mut Files) {
    let title = "Reading";
    let details = "What it watches.";
    row(ui, title, details, CONTROL_WIDTH, |ui| {
        let before = rule.reading;
        let fits = |reading: Reading| !matches!(reading.kind(), Kind::Extra | Kind::Text);
        reading_box(ui, CONTROL_WIDTH, tr(title), &mut rule.reading, fits);
        if rule.reading != before {
            rule.source.clear();
            rule.value = rule.value.min(unit(rule.reading).1);
            rule.sanitize();
        }
    });
    source_of(ui, rule.reading, &mut rule.source, lists, files);
    if rule.reading.kind() == Kind::Flag {
        let options = [(When::On, "On, or happening"), (When::Off, "Off, or over")];
        choice(ui, "When it is", "", &mut rule.when, &options);
    } else {
        let options = [(When::Above, "Above"), (When::Below, "Below")];
        choice(ui, "When it is", "", &mut rule.when, &options);
        let (unit, most) = unit(rule.reading);
        number(ui, "This much", "", &mut rule.value, 0..=most, unit);
    }
    number(
        ui,
        "For at least",
        "Short peaks are normal, so give it some time.",
        &mut rule.seconds,
        0..=3600,
        tr(" s"),
    );
}

#[derive(Clone, Copy, PartialEq)]
enum Sound {
    Nothing,
    Usual,
    File,
}

fn sound(ui: &mut Ui, value: &mut String, files: &mut Files) {
    let title = tr("Sound");
    let id = ui.make_persistent_id("sound");
    if let Some(file) = files.answer(id) {
        *value = file.display().to_string();
    }
    let before = match value.as_str() {
        "" => Sound::Nothing,
        USUAL_SOUND => Sound::Usual,
        _ => Sound::File,
    };
    let name = Path::new(value.as_str()).file_name();
    let details = match (before, name) {
        (Sound::File, Some(name)) => name.to_string_lossy().into_owned(),
        _ => tr("Any WAV file can be used.").into(),
    };
    let mut chosen = before;
    row(ui, title.to_owned(), details, CONTROL_WIDTH, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.add_enabled_ui(before != Sound::Nothing, |ui| {
            if icon_button(ui, "\u{E768}", tr("Play the sound")).clicked() {
                voice::play(value);
            }
        });
        let name = |sound| match sound {
            Sound::Nothing => tr("None"),
            Sound::Usual => tr("Windows' usual one"),
            Sound::File => tr("A file"),
        };
        let width = ui.available_width();
        drop_down(ui, width, title, name(before), |ui| {
            for sound in [Sound::Nothing, Sound::Usual, Sound::File] {
                if ui.selectable_label(before == sound, name(sound)).clicked() {
                    chosen = sound;
                    // A file can be changed for another one.
                    if sound == Sound::File {
                        files.ask(ui.ctx(), id, Ask::Open("Sounds", "*.wav"));
                    }
                    ui.close();
                }
            }
        });
    });
    match chosen {
        Sound::Nothing => value.clear(),
        Sound::Usual => *value = USUAL_SOUND.into(),
        // Until one is chosen, it stays as it was.
        Sound::File => {}
    }
}

/// The levels at which a reading changes its colour.
fn colors(ui: &mut Ui, s: &mut Settings) {
    let celsius = " \u{B0}C";
    let temperatures = s.shows_temperatures();
    card(ui, |ui| {
        if temperatures {
            levels(
                ui,
                "CPU temperature",
                "Warnings from 40 to 95 \u{B0}C.",
                &limits::CPU_TEMPERATURE,
                (&mut s.cpu_warning_temp, &mut s.cpu_critical_temp),
                celsius,
            );
            levels(
                ui,
                "GPU temperature",
                "Warnings from 40 to 105 \u{B0}C.",
                &limits::GPU_TEMPERATURE,
                (&mut s.gpu_warning_temp, &mut s.gpu_critical_temp),
                celsius,
            );
        }
        levels(
            ui,
            "RAM, VRAM and disk space",
            "Warnings from 50 to 98% in use.",
            &limits::MEMORY_USE,
            (
                &mut s.memory_warning_percent,
                &mut s.memory_critical_percent,
            ),
            "%",
        );
    });
    hint(
        ui,
        if temperatures {
            "Critical is always above the warning, and moves up with it if needed."
        } else {
            "Temperatures are hidden. Turn them on under What to show to set their alerts."
        },
    );
}

fn quiet(ui: &mut Ui, s: &mut Settings) {
    heading(ui, "Quiet times");
    card(ui, |ui| {
        toggle(
            ui,
            "Quiet during games",
            "While something fills the screen. The widget still changes its colors.",
            &mut s.quiet_in_games,
        );
        hours(
            ui,
            "Quiet hours",
            "No notifications and no sounds then. Leave them empty for none.",
            &mut s.quiet_from,
            &mut s.quiet_to,
        );
        number(
            ui,
            "Length of a snooze",
            "Snoozing is in the menu of the widget and of the icon beside the clock.",
            &mut s.snooze_minutes,
            limits::SNOOZE,
            tr(" min"),
        );
    });
}
