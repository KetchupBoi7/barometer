//! Position: where the widget is and how much room it takes.

use std::time::{Duration, Instant};

use eframe::egui::*;

use barometer_core::hotkey::Hotkey;
use barometer_core::limits;
use barometer_core::positions::Positions;
use barometer_core::settings::{LayoutMode, Place, Settings, WidthMode};

use crate::monitors::{self, Monitor};
use crate::settings_window::controls::{
    card, choice, hint, hotkey, notice, number, row, slider, toggle, CONTROL_WIDTH,
};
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
    widget: Option<Status>,
    monitors: Vec<Monitor>,
    positions: Positions,
    vertical: bool,
}

impl Window {
    /// Looks again now and then, since the widget can be moved meanwhile.
    fn look_around(&mut self, ctx: &Context) {
        const EVERY: Duration = Duration::from_millis(500);
        let around = &mut self.surroundings;
        if around.checked.is_none_or(|time| time.elapsed() >= EVERY) {
            around.widget = widget::status();
            around.monitors = monitors::all();
            around.vertical = taskbar::side_width().is_some();
            // While a change is unsaved, the file still belongs to the old one.
            if self.unsaved_since.is_none() {
                around.positions = store::load_positions(&self.config, &self.settings);
            }
            around.checked = Some(Instant::now());
        }
        ctx.request_repaint_after(EVERY);
    }

    pub fn position(&mut self, ui: &mut Ui) {
        self.look_around(ui.ctx());
        let around = &self.surroundings;
        let (status, vertical) = (around.widget, around.vertical);
        if self.preview.is_empty() {
            notice(
                ui,
                "The widget is too narrow to show anything, so it is hidden",
                &["Make it wider under Width.".into()],
            );
        } else if status.is_some_and(|status| status.no_room) {
            notice(
                ui,
                "There is no room for the widget, so it is hidden",
                &["Choose a smaller layout or another taskbar, or free some space.".into()],
            );
        }
        let own = around
            .monitors
            .iter()
            .find(|monitor| monitor.number == self.settings.monitor);
        let moved = around
            .positions
            .differ_from(own.map(|own| own.path.as_str()));
        let mut put_back = false;
        let s = &mut self.settings;
        card(ui, |ui| {
            let title = "Move the widget";
            let description = if status.is_some() {
                "Drag it anywhere on any taskbar, or use the arrow keys."
            } else {
                "Start barometer to move its widget."
            };
            row(ui, title, description, CONTROL_WIDTH, |ui| {
                let button = Button::new("Move it now").min_size(vec2(110.0, 32.0));
                if ui.add_enabled(status.is_some(), button).clicked() {
                    widget::start_moving();
                }
            });
            if moved {
                let title = "You moved it by hand";
                let description = "That replaces the settings below, until you change them.";
                row(ui, title, description, CONTROL_WIDTH, |ui| {
                    let button = Button::new("Put it back").min_size(vec2(110.0, 32.0));
                    put_back = ui.add(button).clicked();
                });
            }
            let taken = status.is_some_and(|status| status.hotkey_taken);
            let description = match Hotkey::parse(&s.move_hotkey) {
                Err(problem) => problem,
                Ok(Some(_)) if taken => "Another program uses this one. Choose another.",
                Ok(_) => "Press it anywhere to move the widget, and again when done.",
            };
            hotkey(ui, "Hotkey for moving", description, &mut s.move_hotkey);
        });
        ui.add_space(8.0);
        card(ui, |ui| {
            choice(
                ui,
                "Place",
                "Next to something, it follows when that moves. Without room there, it goes to \
                 the nearest gap that fits.",
                &mut s.place,
                &PLACES,
            );
            if s.place == Place::Offset {
                let (title, description) = if vertical {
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
                number(ui, title, description, &mut s.left_offset, range, "");
            }
            // With one monitor there is nothing to choose.
            if around.monitors.len() > 1 || s.monitor != 1 {
                toggle(
                    ui,
                    "Show on all monitors",
                    "Adds the widget to every taskbar. Each can have its own place.",
                    &mut s.all_monitors,
                );
                if !s.all_monitors {
                    let mut options: Vec<(i32, String)> = around
                        .monitors
                        .iter()
                        .map(|monitor| (monitor.number, describe(monitor)))
                        .collect();
                    if !options.iter().any(|(number, _)| *number == s.monitor) {
                        options.push((s.monitor, format!("{}: not connected", s.monitor)));
                    }
                    let options: Vec<(i32, &str)> = options
                        .iter()
                        .map(|(number, name)| (*number, name.as_str()))
                        .collect();
                    choice(
                        ui,
                        "Monitor",
                        "While it is not connected, the widget is on the main one.",
                        &mut s.monitor,
                        &options,
                    );
                }
            }
        });
        ui.add_space(8.0);
        if vertical {
            hint(
                ui,
                "Your taskbar is at the side of the screen. The widget is as wide as it is.",
            );
        } else {
            card(ui, |ui| width(ui, s));
        }
        if put_back {
            self.put_back();
        }
    }

    fn put_back(&mut self) {
        let mut positions = Positions::default();
        positions.clear(&self.settings);
        match store::save_positions(&self.config, &positions) {
            Ok(()) => widget::notify_saved(),
            Err(error) => self.save_error = Some(error.to_string()),
        }
        self.surroundings.checked = None;
    }
}

fn width(ui: &mut Ui, s: &mut Settings) {
    let full = s.preferred_layout == LayoutMode::Full;
    let graphs = full && (s.show_cpu_graph || s.show_gpu_graph);
    choice(
        ui,
        "Width",
        match s.width_mode {
            WidthMode::Custom => "In logical pixels, with the slider below.",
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

fn describe(monitor: &Monitor) -> String {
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
    format!("{}: {place}, {width} x {height}", monitor.number)
}
