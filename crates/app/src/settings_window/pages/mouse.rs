//! What the mouse does on the widget, and hotkeys.

use eframe::egui::*;

use barometer_core::settings::Scroll;

use super::position::hotkey_help;
use crate::settings_window::controls::*;
use crate::settings_window::Window;

impl Window {
    pub(super) fn mouse(&mut self, ui: &mut Ui) {
        self.look_around(ui.ctx());
        let hotkeys = self.may_set("hideHotkey");
        let files = &mut self.files;
        let s = &mut self.settings;
        heading(ui, "Mouse");
        card(ui, |ui| {
            toggle(
                ui,
                "React to the mouse",
                "Off, clicks go through the widget to the taskbar.",
                &mut s.mouse,
            );
            if !s.mouse {
                return;
            }
            toggle(
                ui,
                "Show details under the mouse",
                "After resting on the widget for a moment.",
                &mut s.hover_details,
            );
            toggle(
                ui,
                "Drag the edges",
                "Makes the widget wider or narrower.",
                &mut s.drag_edges,
            );
        });
        if s.mouse {
            heading(ui, "Clicks");
            card(ui, |ui| {
                action(
                    ui,
                    files,
                    "Left click",
                    "Details have bigger graphs and the apps that use the most.",
                    &mut s.left_click,
                );
                action(
                    ui,
                    files,
                    "Double click",
                    "With this, a single click waits a moment to see if a second one comes.",
                    &mut s.double_click,
                );
                action(ui, files, "Middle click", "", &mut s.middle_click);
                action(
                    ui,
                    files,
                    "Right click",
                    "Without the menu here, its place is the icon beside the clock.",
                    &mut s.right_click,
                );
                choice(
                    ui,
                    "Scrolling",
                    "What to show has the views to switch between.",
                    &mut s.scroll,
                    &[
                        (Scroll::Views, "Switches between views"),
                        (Scroll::Volume, "Changes the volume"),
                        (Scroll::Nothing, "Does nothing"),
                    ],
                );
            });
            hint(
                ui,
                "Buttons on the widget itself are items: choose your own layout under What to \
                 show and add one.",
            );
        }
        if hotkeys {
            let status = self.pages.around.widget;
            let taken = status.is_some_and(|status| status.hotkey_taken);
            heading(ui, "Hotkeys");
            card(ui, |ui| {
                let help = "Press it anywhere, also in a game.";
                let help = hotkey_help(&s.hide_hotkey, taken, help);
                hotkey(ui, "Hide or show the widget", help, &mut s.hide_hotkey);
                let help = "Does the same as scrolling to the next view.";
                let help = hotkey_help(&s.view_hotkey, taken, help);
                hotkey(ui, "Next view", help, &mut s.view_hotkey);
            });
        }
    }
}
