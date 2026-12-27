//! The navigation, and what every page has in common. Each page is a file.
//!
//! Settings that would do nothing at the moment are left out rather than shown
//! greyed out. Limits come from `barometer_core::limits`.

mod alerts;
mod app;
mod appearance;
mod content;
mod position;
mod sensors;

use eframe::egui::*;

pub use position::Surroundings;

use super::controls::{focus_ring, notice};
use super::{look, Window};
use crate::update;

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Content,
    Position,
    Appearance,
    Alerts,
    Sensors,
    App,
}

const PAGES: [(Page, &str, &str); 6] = [
    (Page::Content, "What to show", "\u{ECA5}"),
    (Page::Position, "Position", "\u{E7C2}"),
    (Page::Appearance, "Appearance", "\u{E790}"),
    (Page::Alerts, "Alerts", "\u{EA8F}"),
    (Page::Sensors, "Sensors", "\u{E9D9}"),
    (Page::App, "App", "\u{E713}"),
];

impl Window {
    pub fn navigation(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 4.0;
        for (page, name, symbol) in PAGES {
            let selected = self.page == page;
            let size = vec2(ui.available_width(), 36.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            response.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, name));
            if response.clicked() {
                self.page = page;
                self.confirm_reset = false;
            }
            let visuals = ui.visuals();
            let painter = ui.painter();
            if selected || response.hovered() {
                painter.rect_filled(rect, 4.0, visuals.faint_bg_color);
            }
            if selected {
                let bar = Rect::from_center_size(
                    pos2(rect.left() + 1.5, rect.center().y),
                    vec2(3.0, 16.0),
                );
                painter.rect_filled(bar, 1.5, visuals.selection.bg_fill);
            }
            let color = visuals.text_color();
            let middle = rect.left_center();
            let left = Align2::LEFT_CENTER;
            painter.text(
                middle + vec2(14.0, 0.0),
                left,
                symbol,
                look::icon(16.0),
                color,
            );
            let font = TextStyle::Body.resolve(ui.style());
            painter.text(middle + vec2(44.0, 0.0), left, name, font, color);
            focus_ring(ui, &response, 6.0);
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            let version = RichText::new(format!("Version {}", update::VERSION));
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label(version.small().weak());
            });
        });
    }

    pub fn page(&mut self, ui: &mut Ui) {
        let name = PAGES
            .iter()
            .find(|(page, ..)| *page == self.page)
            .map_or("", |(_, name, _)| name);
        ui.add_space(12.0);
        ui.heading(name);
        ui.add_space(12.0);
        column(ui, 8, |ui| self.preview.show(ui, &self.settings));
        ScrollArea::vertical()
            .id_salt(name)
            .auto_shrink(false)
            .show(ui, |ui| {
                column(ui, 20, |ui| {
                    self.notices(ui);
                    match self.page {
                        Page::Content => self.content(ui),
                        Page::Position => self.position(ui),
                        Page::Appearance => {
                            appearance::show(ui, &mut self.settings, &self.lists.fonts);
                        }
                        Page::Alerts => alerts::show(ui, &mut self.settings),
                        Page::Sensors => sensors::show(
                            ui,
                            &mut self.settings,
                            &self.lists.graphics_cards,
                            self.preview.latest(),
                        ),
                        Page::App => self.app(ui),
                    }
                });
            });
    }

    fn notices(&self, ui: &mut Ui) {
        if let Some(error) = &self.save_error {
            notice(
                ui,
                "Your changes could not be saved",
                std::slice::from_ref(error),
            );
        }
        if !self.problems.is_empty() {
            let title = if self.needs_backup {
                "Parts of the settings file could not be used"
            } else {
                "The settings file was repaired"
            };
            notice(ui, title, &self.problems);
        }
    }
}

/// Cards and the preview have the same edges, and stay readable in a wide
/// window.
fn column(ui: &mut Ui, bottom: i8, contents: impl FnOnce(&mut Ui)) {
    let margin = Margin {
        right: 20,
        bottom,
        ..Margin::ZERO
    };
    Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(1000.0));
        contents(ui);
    });
}
