//! Appearance: text and colours.

use eframe::egui::Ui;

use barometer_core::limits;
use barometer_core::settings::Settings;

use crate::settings_window::controls::{card, color, number, pick, slider, toggle};

const COLOR_HELP: &str = "#RRGGBB or #AARRGGBB.";

pub fn show(ui: &mut Ui, s: &mut Settings, fonts: &[String]) {
    card(ui, |ui| {
        pick(
            ui,
            "Font family",
            "The default is tuned for the taskbar.",
            &mut s.font_family,
            fonts,
            None,
        );
        number(
            ui,
            "Font size",
            "From 9 to 13 pixels.",
            &mut s.font_size,
            limits::FONT_SIZE,
            "",
        );
        slider(
            ui,
            "Text opacity",
            "Labels are slightly dimmer on purpose.",
            &mut s.text_opacity,
            limits::TEXT_OPACITY,
            "%",
        );
    });
    card(ui, |ui| {
        toggle(
            ui,
            "Match the taskbar's colors",
            "Follows light, dark and high-contrast mode. Turn off to choose your own.",
            &mut s.adaptive_colors,
        );
        if s.adaptive_colors {
            return;
        }
        color(
            ui,
            "Text color",
            "#RRGGBB or #AARRGGBB. Empty uses the taskbar's color.",
            &mut s.text_color,
            Some("System color"),
        );
        color(
            ui,
            "Graph and bar color",
            COLOR_HELP,
            &mut s.graph_color,
            None,
        );
        color(ui, "Warning color", COLOR_HELP, &mut s.warning_color, None);
        color(
            ui,
            "Critical color",
            COLOR_HELP,
            &mut s.critical_color,
            None,
        );
    });
}
