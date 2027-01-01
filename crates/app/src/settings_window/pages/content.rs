//! What to show: the layout, and which readings are in it.

use eframe::egui::*;

use barometer_core::item::{ready_made_views, View};
use barometer_core::lang::{fill, tr};
use barometer_core::limits;
use barometer_core::settings::*;

use crate::settings_window::controls::*;
use crate::settings_window::Window;

const LAYOUTS: [(LayoutMode, &str); 5] = [
    (LayoutMode::Full, "Full, two rows"),
    (LayoutMode::NoGraphs, "Without graphs, two rows"),
    (LayoutMode::CompactTwoRows, "Compact, two rows"),
    (LayoutMode::CompactOneRow, "Compact, one row"),
    (LayoutMode::Custom, "Your own"),
];

impl Window {
    /// What the preview shows, which can be a view that is being edited.
    pub(super) fn shown_settings(&self) -> Settings {
        match self.pages.items.view {
            Some(view) => self.settings.for_view(view + 1),
            None => self.settings.clone(),
        }
    }

    pub(super) fn content(&mut self, ui: &mut Ui) {
        if self.pages.items.view.is_some() && !is_searching() {
            self.view_header(ui);
            self.items(ui);
            return;
        }
        block(ui, "Layout", |ui| self.layouts(ui));
        let layout = self.settings.preferred_layout;
        if layout == LayoutMode::Custom {
            self.items(ui);
        } else {
            self.ready_made(ui);
        }
        self.graphs_and_units(ui);
        self.views(ui);
    }

    pub(super) fn layouts(&mut self, ui: &mut Ui) {
        const NARROWEST: f32 = 290.0;
        let choices = LAYOUTS.map(|(layout, name)| {
            let settings = Settings {
                preferred_layout: layout,
                // So that every picture has room for all of it.
                width_mode: WidthMode::Content,
                graph_width: 40,
                ..self.settings.clone()
            };
            (name, settings)
        });
        let current = self.settings.preferred_layout;
        let chosen = LAYOUTS.iter().position(|(layout, _)| *layout == current);
        let theme = self.preview.theme();
        let clicked = self.gallery.choose(ui, NARROWEST, &choices, chosen, theme);
        if let Some(index) = clicked {
            self.settings.preferred_layout = LAYOUTS[index].0;
        }
        hint(
            ui,
            "It shrinks by itself when space is short, and returns when there is room again. \
             Your own layout has any readings you like, in any order.",
        );
    }

    fn ready_made(&mut self, ui: &mut Ui) {
        let s = &mut self.settings;
        heading(ui, "Readings");
        card(ui, |ui| {
            if s.preferred_layout == LayoutMode::Full {
                toggle(
                    ui,
                    "CPU graph",
                    "CPU usage stays visible without it.",
                    &mut s.show_cpu_graph,
                );
                toggle(
                    ui,
                    "GPU graph",
                    "GPU usage stays visible without it.",
                    &mut s.show_gpu_graph,
                );
            }
            if s.shows_temperatures() {
                self.last_source = s.temperature_source;
            }
            let mut on = s.shows_temperatures();
            let changed = toggle(
                ui,
                "Temperatures",
                "CPU and GPU. The Sensors page has their source. Hiding them frees their space.",
                &mut on,
            );
            if changed {
                s.temperature_source = if on {
                    self.last_source
                } else {
                    TemperatureSource::Disabled
                };
            }
            toggle(
                ui,
                "Network speed",
                "Download and upload rates after RAM and VRAM. Makes the widget wider.",
                &mut s.show_network,
            );
        });
    }

    fn graphs_and_units(&mut self, ui: &mut Ui) {
        let interval = self.may_set("updateInterval");
        let s = &mut self.settings;
        heading(ui, "Graphs and units");
        card(ui, |ui| {
            let graphs = match s.preferred_layout {
                LayoutMode::Full => s.show_cpu_graph || s.show_gpu_graph,
                LayoutMode::Custom => s.items.iter().any(|item| item.look.has_history()),
                _ => false,
            };
            if graphs {
                slider(
                    ui,
                    "Graph history",
                    "How far back the graphs go.",
                    &mut s.history_seconds,
                    limits::HISTORY_SECONDS,
                    tr(" s"),
                );
            }
            if interval {
                number(
                    ui,
                    "Update interval",
                    "From 1 to 10 seconds. Longer ones save a little power.",
                    &mut s.update_interval,
                    limits::UPDATE_INTERVAL,
                    tr(" s"),
                );
            }
            choice(
                ui,
                "Temperature unit",
                "Everywhere, except for the levels on the Alerts page.",
                &mut s.temperature_unit,
                &[
                    (TemperatureUnit::Celsius, "Celsius (\u{B0}C)"),
                    (TemperatureUnit::Fahrenheit, "Fahrenheit (\u{B0}F)"),
                ],
            );
            toggle(
                ui,
                "One decimal place",
                "Shows 23.4% instead of 23%.",
                &mut s.decimals,
            );
            choice(
                ui,
                "Network speed unit",
                "Bytes count in steps of 1024, bits in steps of 1000.",
                &mut s.network_unit,
                &[
                    (NetworkUnit::Bytes, "Bytes per second (MB/s)"),
                    (NetworkUnit::Bits, "Bits per second (Mbps)"),
                ],
            );
        });
    }

    /// What scrolling over the widget switches to.
    fn views(&mut self, ui: &mut Ui) {
        const BUTTONS: f32 = 4.0 * 36.0;
        let s = &mut self.settings;
        let mut edit = None;
        heading(ui, "Views");
        card(ui, |ui| {
            if s.views.is_empty() {
                let names = ready_made_views();
                let names: Vec<&str> = names.iter().map(|view| tr(&view.name)).collect();
                let shown = fill(
                    tr("Scroll over the widget to see more: {}."),
                    &[&names.join(", ")],
                );
                row(ui, "Ready-made views", shown, CONTROL_WIDTH, |ui| {
                    if ui.button(tr("Make your own")).clicked() {
                        s.views = ready_made_views();
                        for view in &mut s.views {
                            view.name = tr(&view.name).into();
                        }
                    }
                });
            }
            let count = s.views.len();
            let (mut swap, mut remove) = (None, None);
            for (index, view) in s.views.iter().enumerate() {
                let readings: Vec<&str> = view
                    .items
                    .iter()
                    .map(|item| tr(item.reading.about().title))
                    .collect();
                let name = view_name(&view.name, index);
                row(ui, name.clone(), readings.join(", "), BUTTONS, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let button = |ui: &mut Ui, on, symbol, action| {
                        let name = format!("{action}: {name}");
                        ui.add_enabled_ui(on, |ui| icon_button(ui, symbol, &name).clicked())
                            .inner
                    };
                    if button(ui, true, "\u{E74D}", tr("Remove")) {
                        remove = Some(index);
                    }
                    if button(ui, index + 1 < count, "\u{E74B}", tr("Later")) {
                        swap = Some((index, index + 1));
                    }
                    if button(ui, index > 0, "\u{E74A}", tr("Earlier")) {
                        swap = Some((index - 1, index));
                    }
                    if button(ui, true, "\u{E70F}", tr("Change")) {
                        edit = Some(index);
                    }
                });
            }
            if let Some((a, b)) = swap {
                s.views.swap(a, b);
            }
            if let Some(index) = remove {
                s.views.remove(index);
            }
            if count > 0 {
                let title = "Another view";
                let details = "Without any of your own, the ready-made ones are back.";
                row(ui, title, details, CONTROL_WIDTH, |ui| {
                    if ui.button(tr("Add a view")).clicked() {
                        s.views.push(View::default());
                        edit = Some(s.views.len() - 1);
                    }
                });
            }
            number(
                ui,
                "Back to the first view",
                "Seconds after the last scroll. 0 stays where you left it.",
                &mut s.view_reset,
                limits::VIEW_RESET,
                tr(" s"),
            );
        });
        if s.scroll != Scroll::Views {
            hint(
                ui,
                "Scrolling does something else now. Mouse and keys has that setting.",
            );
        }
        if let Some(view) = edit {
            self.pages.items.edit_view(view);
        }
    }

    fn view_header(&mut self, ui: &mut Ui) {
        let Some(index) = self.pages.items.view else {
            return;
        };
        let mut done = false;
        if let Some(view) = self.settings.views.get_mut(index) {
            card(ui, |ui| {
                let title = fill(tr("View {}"), &[&(index + 2).to_string()]);
                let details = "Scrolling over the widget shows it.";
                row(ui, title.clone(), details, CONTROL_WIDTH + 80.0, |ui| {
                    done = ui.add(main_button(tr("Done"), ui)).clicked();
                    let width = ui.available_width();
                    text_box(ui, &mut view.name, tr("Name"), width).accessible_name(&title);
                });
            });
        }
        if done || index >= self.settings.views.len() {
            self.pages.items = Default::default();
        }
    }
}

/// Views may stay without a name.
fn view_name(name: &str, index: usize) -> String {
    if name.is_empty() {
        fill(tr("View {}"), &[&(index + 2).to_string()])
    } else {
        tr(name).into()
    }
}
