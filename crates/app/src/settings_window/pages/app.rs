//! App: starting, refreshing and resetting.

use eframe::egui::*;

use barometer_core::limits;
use barometer_core::settings::Settings;

use crate::settings_window::controls::{card, number, row, toggle, CONTROL_WIDTH};
use crate::settings_window::Window;
use crate::startup;

impl Window {
    pub(super) fn app(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            let mut starts = self.starts_with_windows;
            toggle(
                ui,
                "Start with Windows",
                "Show the widget when you sign in.",
                &mut starts,
            );
            if starts != self.starts_with_windows {
                self.save_error = startup::set(&self.config, starts)
                    .err()
                    .map(|error| format!("Start with Windows: {error}"));
                self.starts_with_windows = startup::enabled(&self.config);
            }
        });
        card(ui, |ui| {
            number(
                ui,
                "Update interval",
                "From 1 to 10 seconds. One second is recommended for quick monitoring; a longer \
                 interval reduces wakeups.",
                &mut self.settings.update_interval,
                limits::UPDATE_INTERVAL,
                " s",
            );
        });
        card(ui, |ui| self.reset(ui));
        ui.add_space(12.0);
        let about = [
            format!("barometer {}", env!("CARGO_PKG_VERSION")),
            "A port of the Windhawk mod Taskbar System Info by Yevhenii Starychenko. \
             Free software under the GPL-3.0 license."
                .into(),
            format!("Settings are stored in {}", self.config.display()),
        ];
        for line in about {
            ui.label(RichText::new(line).small().weak());
        }
    }

    fn reset(&mut self, ui: &mut Ui) {
        let title = "Reset settings";
        let description = "Puts every setting back to its default. Start with Windows is kept.";
        row(ui, title, description, CONTROL_WIDTH, |ui| {
            if !self.confirm_reset {
                self.confirm_reset = ui.button("Reset").clicked();
                return;
            }
            if ui.button("Cancel").clicked() {
                self.confirm_reset = false;
            }
            let accent = ui.visuals().selection;
            let label = RichText::new("Reset everything").color(accent.stroke.color);
            if ui.add(Button::new(label).fill(accent.bg_fill)).clicked() {
                self.confirm_reset = false;
                self.settings = Settings::default();
                // Half-typed colours would otherwise stay on screen.
                ui.data_mut(|data| data.remove_by_type::<String>());
            }
        });
    }
}
