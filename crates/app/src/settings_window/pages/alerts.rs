//! Alerts: when a reading changes colour.

use eframe::egui::Ui;

use barometer_core::limits;
use barometer_core::settings::Settings;

use crate::settings_window::controls::{card, hint, levels};

pub fn show(ui: &mut Ui, s: &mut Settings) {
    let celsius = "\u{B0}C";
    let temperatures = s.shows_temperatures();
    card(ui, |ui| {
        if temperatures {
            levels(
                ui,
                "CPU temperature",
                "Warnings from 40 to 95 \u{B0}C.",
                &limits::CPU_TEMPERATURE,
                &mut s.cpu_warning_temp,
                &mut s.cpu_critical_temp,
                celsius,
            );
            levels(
                ui,
                "GPU temperature",
                "Warnings from 40 to 105 \u{B0}C.",
                &limits::GPU_TEMPERATURE,
                &mut s.gpu_warning_temp,
                &mut s.gpu_critical_temp,
                celsius,
            );
        }
        levels(
            ui,
            "RAM and VRAM",
            "Warnings from 50 to 98% in use.",
            &limits::MEMORY_USE,
            &mut s.memory_warning_percent,
            &mut s.memory_critical_percent,
            "%",
        );
    });
    hint(
        ui,
        "Critical is always above the warning, and moves up with it if needed.",
    );
    if !temperatures {
        hint(
            ui,
            "Temperatures are hidden. Turn them on under What to show to set their alerts.",
        );
    }
}
