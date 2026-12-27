//! App: updating, starting, refreshing and resetting.

use eframe::egui::*;

use barometer_core::limits;
use barometer_core::settings::Settings;

use crate::settings_window::controls::{card, number, row, toggle, CONTROL_WIDTH};
use crate::settings_window::updater::Stage;
use crate::settings_window::Window;
use crate::{startup, update};

impl Window {
    pub(super) fn app(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            self.version(ui);
            let title = "All versions";
            let description = "What changed in each one, and the file to download yourself.";
            row(ui, title, description, CONTROL_WIDTH, |ui| {
                if ui.button("Open on GitHub").clicked() {
                    update::open_page();
                }
            });
        });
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
            "A port of the Windhawk mod Taskbar System Info by Yevhenii Starychenko. \
             Free software under the GPL-3.0 license."
                .into(),
            format!("Settings are stored in {}", self.config.display()),
        ];
        for line in about {
            ui.label(RichText::new(line).small().weak());
        }
    }

    fn version(&mut self, ui: &mut Ui) {
        let title = format!("Version {}", update::VERSION);
        let (description, action) = match &self.updater.stage {
            Stage::Idle => (
                "barometer only goes online when you check.".into(),
                "Check for updates",
            ),
            Stage::Checking => ("Asking GitHub for the newest version.".into(), "Checking"),
            Stage::Newest => ("This is the newest version.".into(), "Check again"),
            Stage::Available(release) => (
                format!(
                    "Version {} is available. barometer restarts to use it, and keeps your \
                     settings.",
                    release.version
                ),
                "Update now",
            ),
            Stage::Installing(done) => (format!("Downloading: {:.0}%", done * 100.0), "Updating"),
            Stage::Installed => ("Restarting barometer.".into(), "Updating"),
            Stage::Failed(problem) => (problem.clone(), "Try again"),
        };
        let busy = matches!(
            self.updater.stage,
            Stage::Checking | Stage::Installing(_) | Stage::Installed
        );
        let ctx = ui.ctx().clone();
        row(ui, &title, &description, CONTROL_WIDTH, |ui| {
            let accent = ui.visuals().selection;
            let button = match self.updater.stage {
                Stage::Available(_) => {
                    let label = RichText::new(action).color(accent.stroke.color);
                    Button::new(label).fill(accent.bg_fill)
                }
                _ => Button::new(action),
            };
            if !ui.add_enabled(!busy, button).clicked() {
                return;
            }
            match self.updater.stage.clone() {
                Stage::Available(release) => self.updater.install(&ctx, release),
                _ => self.updater.check(&ctx),
            }
        });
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
