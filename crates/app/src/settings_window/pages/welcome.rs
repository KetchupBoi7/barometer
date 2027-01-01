//! What someone sees at the first start: how it looks, where it is, and what
//! it may do.

use eframe::egui::*;

use barometer_core::action::Action;
use barometer_core::explain::Missing;
use barometer_core::lang::tr;
use barometer_core::reading::{Reading, Slot};
use barometer_core::settings::Place;

use super::sensors::explain;
use super::Page;
use crate::settings_window::controls::*;
use crate::settings_window::Window;
use crate::{store, widget};

impl Window {
    pub(super) fn welcome(&mut self, ui: &mut Ui) {
        hint(
            ui,
            "barometer shows what your PC is doing on the taskbar. Choose how it should look. \
             All of this can be changed later.",
        );
        block(ui, "Layout", |ui| self.layouts(ui));

        heading(ui, "Place");
        card(ui, |ui| {
            choice(
                ui,
                "Place on the taskbar",
                "Next to something, it follows when that moves.",
                &mut self.settings.place,
                &[
                    (Place::Offset, "At the left"),
                    (Place::BeforeStart, "Before the Start button"),
                    (Place::AfterApps, "After the app buttons"),
                    (Place::BesideTray, "Beside the notification area"),
                ],
            );
            if widget::status(&self.path).is_some() {
                let title = "Or anywhere else";
                let details = "Drag it to where you want it, and press Enter.";
                if button(ui, title, details, "Move it now") {
                    widget::send_command(&self.path, Action::Move);
                }
            }
        });

        heading(ui, "barometer itself");
        card(ui, |ui| {
            self.starting(ui);
            toggle(
                ui,
                "Look for new versions",
                "Asks GitHub once a day and tells you with a notification. Without it, barometer \
                 never goes online by itself.",
                &mut self.settings.check_updates,
            );
            self.language(ui);
        });
        self.temperature_hint(ui);

        ui.add_space(16.0);
        ui.horizontal(|ui| {
            let done =
                Button::new(RichText::new(tr("Done")).color(ui.visuals().selection.stroke.color))
                    .fill(ui.visuals().selection.bg_fill)
                    .min_size(vec2(140.0, 36.0));
            if ui.add(done).clicked() {
                self.finish_welcome();
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
            let more = Button::new(tr("All settings")).min_size(vec2(140.0, 36.0));
            if ui.add(more).clicked() {
                self.finish_welcome();
                self.go_to(Page::Content);
            }
        });
        hint(
            ui,
            "Click the widget for details, scroll over it for more readings, and use the right \
             mouse button for its menu.",
        );
    }

    fn finish_welcome(&mut self) {
        let result = store::change_notes(&self.path, |notes| notes.welcomed = true);
        self.save_error = result.err().map(|error| error.to_string());
    }

    /// Many PCs keep this one to themselves, so better say so right away.
    fn temperature_hint(&mut self, ui: &mut Ui) {
        let slot = Slot::from(Reading::CpuTemp);
        self.pages.wanted.insert(slot.clone());
        let Some(latest) = self.preview.latest() else {
            return;
        };
        let missing = match latest.value(&slot) {
            Err(Missing::Waiting) | Ok(_) => return,
            Err(missing) => missing,
        };
        ui.add_space(12.0);
        let title = "The processor's temperature is missing";
        notice(ui, Tone::Good, title, &[explain(&missing)]);
    }
}
