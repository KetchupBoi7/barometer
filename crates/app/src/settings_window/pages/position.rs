//! Position: where the widget is, how much room it takes and when it hides.

use std::time::{Duration, Instant};

use eframe::egui::*;

use barometer_core::action::Action;
use barometer_core::config::Scope;
use barometer_core::hotkey::Hotkey;
use barometer_core::lang::{fill, tr};
use barometer_core::limits;
use barometer_core::positions::Places;
use barometer_core::settings::*;

use crate::monitors::{self, Monitor};
use crate::settings_window::controls::*;
use crate::settings_window::Window;
use crate::widget::{self, Status};
use crate::{store, taskbar};

const PLACES: [(Place, &str); 4] = [
    (Place::Offset, "At a fixed distance"),
    (Place::BeforeStart, "Before the Start button"),
    (Place::AfterApps, "After the app buttons"),
    (Place::BesideTray, "Beside the notification area"),
];

const WIDTHS: [(WidthMode, &str); 3] = [
    (WidthMode::Custom, "Set it here"),
    (WidthMode::Content, "Fit what it shows"),
    (WidthMode::MatchTray, "Match the clock and tray icons"),
];

/// What this page shows that other programs decide.
#[derive(Default)]
pub struct Surroundings {
    checked: Option<Instant>,
    /// `None` when no widget is running.
    pub widget: Option<Status>,
    pub monitors: Vec<Monitor>,
    places: Places,
    vertical: bool,
}

/// What a hotkey is for, or what is wrong with it.
pub fn hotkey_help(value: &str, taken: bool, help: &'static str) -> &'static str {
    match Hotkey::parse(value) {
        Err(problem) => problem,
        Ok(Some(_)) if taken => "Another program uses this one, or another of these does.",
        Ok(_) => help,
    }
}

impl Window {
    /// Looks again now and then, since the widget can be moved meanwhile.
    pub(super) fn look_around(&mut self, ctx: &Context) {
        const EVERY: Duration = Duration::from_millis(500);
        let around = &mut self.pages.around;
        if around.checked.is_none_or(|time| time.elapsed() >= EVERY) {
            around.widget = widget::status(&self.path);
            around.monitors = monitors::all();
            around.vertical = taskbar::side_width().is_some();
            // While a change is unsaved, the file still belongs to the old one.
            if self.unsaved_since.is_none() {
                around.places = store::load_places(&self.path, &self.config);
            }
            around.checked = Some(Instant::now());
        }
        ctx.request_repaint_after(EVERY);
    }

    /// Everything there are settings for: all widgets, one monitor and so on.
    pub(super) fn possible_scopes(&mut self) -> Vec<(Scope, String)> {
        if self.pages.around.checked.is_none() {
            self.pages.around.monitors = monitors::all();
        }
        let mut scopes = vec![(Scope::Everything, tr("Everything").to_owned())];
        let monitors = &self.pages.around.monitors;
        // With one monitor, they would be the same twice.
        if monitors.len() > 1 {
            for monitor in monitors {
                let name = fill(tr("Monitor {}"), &[&describe(monitor)]);
                scopes.push((Scope::Monitor(monitor.path.clone()), name));
            }
        }
        for widget in &self.config.widgets {
            let name = fill(tr("Widget {}"), &[&widget.name]);
            scopes.push((Scope::Widget(widget.name.clone()), name));
        }
        for profile in &self.config.profiles {
            let name = fill(tr("Profile {}"), &[&profile.name]);
            scopes.push((Scope::Profile(profile.name.clone()), name));
        }
        scopes
    }

    pub(super) fn position(&mut self, ui: &mut Ui) {
        self.look_around(ui.ctx());
        if !is_searching() {
            self.room(ui);
        }
        self.moving(ui);
        self.place(ui);
        if self.pages.around.vertical && !self.settings.floating {
            hint(
                ui,
                "Your taskbar is at the side of the screen. The widget is as wide as it is.",
            );
        } else {
            heading(ui, "Width");
            card(ui, |ui| width(ui, &mut self.settings));
        }
        self.hiding(ui);
    }

    /// Says why there is nothing to see.
    fn room(&self, ui: &mut Ui) {
        let status = self.pages.around.widget.unwrap_or_default();
        let (title, advice) = if self.preview.is_empty() {
            (
                "The widget is too narrow to show anything, so it is hidden",
                "Make it wider under Width.",
            )
        } else if status.no_room {
            (
                "There is no room for the widget, so it is hidden",
                "Choose a smaller layout or another taskbar, or free some space.",
            )
        } else if status.fallback {
            (
                "The taskbar can't be used, so the widget floats",
                "It goes back by itself as soon as it can. Updates of Windows or programs that \
                 change the taskbar can be the reason.",
            )
        } else {
            return;
        };
        notice(ui, Tone::Bad, title, &[tr(advice).to_owned()]);
    }

    fn moving(&mut self, ui: &mut Ui) {
        let extra = match self.part() {
            Scope::Widget(name) => name,
            _ => String::new(),
        };
        let around = &self.pages.around;
        let status = around.widget;
        let number = self.settings.monitor;
        let own = around.monitors.iter().find(|m| m.number == number);
        let places = around.places.of(&extra);
        let moved = places.differ_from(own.map(|own| own.path.as_str()));
        let hotkeys = self.may_set("moveHotkey");
        let mut put_back = false;
        heading(ui, "Moving");
        card(ui, |ui| {
            if extra.is_empty() {
                let details = if status.is_some() {
                    "Drag it anywhere on any taskbar, or use the arrow keys."
                } else {
                    "Start barometer to move its widget."
                };
                row(ui, "Move the widget", details, CONTROL_WIDTH, |ui| {
                    let button = Button::new(tr("Move it now")).min_size(vec2(110.0, 32.0));
                    if ui.add_enabled(status.is_some(), button).clicked() {
                        widget::send_command(&self.path, Action::Move);
                    }
                });
            } else {
                row(
                    ui,
                    "Move this widget",
                    "Click it with the right mouse button and choose Move.",
                    0.0,
                    |_| {},
                );
            }
            if moved {
                put_back = button(
                    ui,
                    "You moved it by hand",
                    "That replaces the settings below, until you change them.",
                    "Put it back",
                );
            }
            if hotkeys {
                let taken = status.is_some_and(|status| status.hotkey_taken);
                let value = &mut self.settings.move_hotkey;
                let help = "Press it anywhere to move the widget, and again when done.";
                let help = hotkey_help(value, taken, help);
                hotkey(ui, "Hotkey for moving", help, value);
            }
        });
        if put_back {
            self.put_back(&extra);
        }
    }

    fn place(&mut self, ui: &mut Ui) {
        let anywhere = self.may_set("monitor");
        let around = &self.pages.around;
        let s = &mut self.settings;
        heading(ui, "Place");
        card(ui, |ui| {
            toggle(
                ui,
                "Float above other windows",
                "A window of its own that can be anywhere, also over a game. Some games with \
                 anti-cheat may not like that.",
                &mut s.floating,
            );
            if s.floating {
                toggle(
                    ui,
                    "Always on top",
                    "Off, it lies on the desktop, behind other windows.",
                    &mut s.floating_on_top,
                );
                return;
            }
            choice(
                ui,
                "Place on the taskbar",
                "Next to something, it follows when that moves. Without room there, it goes to \
                 the nearest gap that fits.",
                &mut s.place,
                &PLACES,
            );
            if s.place == Place::Offset {
                let (title, details) = if around.vertical {
                    (
                        "Distance from the top",
                        "From the top of the taskbar, in logical pixels.",
                    )
                } else {
                    (
                        "Distance from the left",
                        "From the left edge of the taskbar, in logical pixels.",
                    )
                };
                let range = limits::LEFT_OFFSET;
                number(ui, title, details, &mut s.left_offset, range, "");
            }
            // With one monitor there is nothing to choose.
            if anywhere && (around.monitors.len() > 1 || s.monitor != 1) {
                toggle(
                    ui,
                    "Show on all monitors",
                    "Adds the widget to every taskbar. Each can have its own place and settings.",
                    &mut s.all_monitors,
                );
                if !s.all_monitors {
                    monitor(ui, &mut s.monitor, &around.monitors);
                }
            }
            toggle(
                ui,
                "Float if the taskbar can't be used",
                "Such as after an update of Windows that changes it.",
                &mut s.float_fallback,
            );
        });
    }

    fn hiding(&mut self, ui: &mut Ui) {
        let s = &mut self.settings;
        heading(ui, "Hiding");
        card(ui, |ui| {
            number(
                ui,
                "Hide when you are away",
                "Minutes without the mouse or the keyboard. 0 never hides it.",
                &mut s.hide_idle_minutes,
                limits::HIDE_IDLE,
                "",
            );
            toggle(
                ui,
                "Hide while the screen is shared",
                "In a call or a presentation, for apps that tell Windows about it.",
                &mut s.hide_when_sharing,
            );
        });
    }

    fn put_back(&mut self, widget: &str) {
        let mut places = store::load_places(&self.path, &self.config);
        let scope = if widget.is_empty() {
            Scope::Everything
        } else {
            Scope::Widget(widget.into())
        };
        let settings = self.config.settings(&[scope], None);
        places.of_mut(widget).clear(&settings);
        match store::save_places(&self.path, &places) {
            Ok(()) => widget::notify_saved(&self.path),
            Err(error) => self.save_error = Some(error.to_string()),
        }
        self.pages.around.checked = None;
    }
}

fn monitor(ui: &mut Ui, value: &mut i32, monitors: &[Monitor]) {
    let mut options: Vec<(i32, String)> = monitors
        .iter()
        .map(|monitor| (monitor.number, describe(monitor)))
        .collect();
    if !options.iter().any(|(number, _)| number == value) {
        let text = fill(tr("{}: not connected"), &[&value.to_string()]);
        options.push((*value, text));
    }
    let title = "Monitor";
    let details = "While it is not connected, the widget is on the main one.";
    row(ui, title, details, CONTROL_WIDTH, |ui| {
        let shown = options.iter().find(|(number, _)| number == value);
        let shown = shown.map_or("", |(_, name)| name.as_str());
        drop_down(ui, CONTROL_WIDTH, tr(title), shown, |ui| {
            for (number, name) in &options {
                entry(ui, value, *number, name);
            }
        });
    });
}

fn width(ui: &mut Ui, s: &mut Settings) {
    let full = s.preferred_layout == LayoutMode::Full;
    let own = s.preferred_layout == LayoutMode::Custom;
    let graphs = (full && (s.show_cpu_graph || s.show_gpu_graph))
        || (own && s.items.iter().any(|item| item.look.has_history()));
    choice(
        ui,
        "Width",
        match s.width_mode {
            WidthMode::Custom => {
                "In logical pixels, with the slider below. You can also drag its edges on the \
                 taskbar."
            }
            WidthMode::Content => "No wider than its text and graphs need.",
            WidthMode::MatchTray => {
                "Makes both ends of the taskbar look even. Details that don't fit are left out. \
                 A clock alone leaves room for CPU and GPU."
            }
        },
        &mut s.width_mode,
        &WIDTHS,
    );
    match s.width_mode {
        WidthMode::Custom => slider(
            ui,
            "Widget width",
            if graphs {
                "Narrower than about 300 it leaves out details, and at 0 it is hidden. Hidden \
                 temperatures reduce it."
            } else {
                "The most it may take. Below what it needs it leaves out details, and at 0 it \
                 is hidden."
            },
            &mut s.width,
            limits::WIDTH,
            "",
        ),
        WidthMode::Content if graphs => slider(
            ui,
            "Graph length",
            "How wide each graph is.",
            &mut s.graph_width,
            limits::GRAPH_WIDTH,
            "",
        ),
        WidthMode::Content => {}
        WidthMode::MatchTray => number(
            ui,
            "Wider or narrower",
            "Added to the width of the clock and tray icons. Below zero makes it narrower.",
            &mut s.match_adjust,
            limits::MATCH_ADJUST,
            "",
        ),
    }
    slider(
        ui,
        "Space between columns",
        if graphs && s.width_mode != WidthMode::Content {
            "The graphs get longer or shorter to make up for it."
        } else {
            "Between the readings that are next to each other."
        },
        &mut s.column_gap,
        limits::COLUMN_GAP,
        "",
    );
    slider(
        ui,
        "Space at the ends",
        "Before the first reading and after the last.",
        &mut s.side_padding,
        limits::SIDE_PADDING,
        "",
    );
}

pub fn describe(monitor: &Monitor) -> String {
    let bounds = monitor.bounds;
    let (width, height) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
    let place = if monitor.number == 1 {
        "main"
    } else if bounds.right <= 0 {
        "left"
    } else if bounds.left > 0 {
        "right"
    } else if bounds.top < 0 {
        "above"
    } else {
        "below"
    };
    format!("{}: {}, {width} x {height}", monitor.number, tr(place))
}
