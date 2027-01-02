//! Keeping the PC awake, and turning its screens black.

use eframe::egui::*;

use barometer_core::action::Action;

use super::position::hotkey_help;
use crate::settings_window::controls::*;
use crate::settings_window::Window;
use crate::widget;

impl Window {
    pub(super) fn sleep(&mut self, ui: &mut Ui) {
        self.look_around(ui.ctx());
        let hotkeys = self.may_set("awakeHotkey");
        let status = self.pages.around.widget;
        let taken = status.is_some_and(|status| status.hotkey_taken);
        let s = &mut self.settings;
        heading(ui, "Keep awake");
        card(ui, |ui| {
            toggle(
                ui,
                "Keep the PC awake",
                "It never falls asleep by itself, also on battery, until you turn this off.",
                &mut s.keep_awake,
            );
            if s.keep_awake {
                toggle(
                    ui,
                    "Keep the screens on too",
                    "Off, they go dark when Windows wants to, and the PC goes on working.",
                    &mut s.keep_screens_on,
                );
            }
            if hotkeys {
                let help = "Press it anywhere, also in a game.";
                let help = hotkey_help(&s.awake_hotkey, taken, help);
                let title = "Hotkey for keeping awake";
                hotkey(ui, title, help, &mut s.awake_hotkey);
            }
        });
        hint(
            ui,
            "Choosing Sleep yourself, closing the lid, the power button and an empty battery \
             still work as before. Windows decides about those.",
        );

        heading(ui, "Black screens");
        card(ui, |ui| {
            let title = "Turn the screens black";
            if status.is_some() {
                let details = "The PC goes on working. Any key, click or movement of the mouse \
                               brings them back.";
                if button(ui, title, details, "Turn black") {
                    widget::send_command(&self.path, Action::BlackScreens);
                }
            } else {
                let details = "Start barometer to do that.";
                row(ui, title, details, CONTROL_WIDTH, |_| {});
            }
            toggle(
                ui,
                "Switch them off too",
                "Saves power. Some screens take a few seconds to return, and windows can move.",
                &mut s.black_off,
            );
            if hotkeys {
                let help = "Press it anywhere, also in a game.";
                let help = hotkey_help(&s.black_hotkey, taken, help);
                hotkey(ui, "Hotkey for black screens", help, &mut s.black_hotkey);
            }
        });
        hint(
            ui,
            "Both are in the menu of the widget too, and can be what a click, a button or an \
             alert does.",
        );
    }
}
