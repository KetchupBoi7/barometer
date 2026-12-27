//! Position: where the widget is and how much room it takes.

use eframe::egui::Ui;

use barometer_core::limits;
use barometer_core::settings::{LayoutMode, Settings};

use crate::settings_window::controls::{card, hint, number, slider};

pub fn show(ui: &mut Ui, s: &mut Settings) {
    let full = s.preferred_layout == LayoutMode::Full;
    card(ui, |ui| {
        if full {
            slider(
                ui,
                "Widget width",
                "With every field shown, in logical pixels. Hidden temperatures reduce it.",
                &mut s.width,
                limits::WIDTH,
                "",
            );
        }
        number(
            ui,
            "Distance from the left",
            "From the left edge of the taskbar, in logical pixels. The widget moves to the \
             nearest gap that fits.",
            &mut s.left_offset,
            limits::LEFT_OFFSET,
            "",
        );
    });
    if !full {
        hint(
            ui,
            "This layout is as wide as its content. Only the full layout has a width setting.",
        );
    }
    hint(
        ui,
        "Moving the widget with the mouse, its hotkey and other monitors are not available yet.",
    );
}
