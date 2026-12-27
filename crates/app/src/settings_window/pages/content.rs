//! What to show: the layout and which readings are in it.

use eframe::egui::Ui;

use barometer_core::limits;
use barometer_core::settings::{LayoutMode, NetworkUnit, TemperatureSource};

use crate::settings_window::controls::{card, choice, slider, toggle};
use crate::settings_window::Window;

impl Window {
    pub(super) fn content(&mut self, ui: &mut Ui) {
        let s = &mut self.settings;
        card(ui, |ui| {
            choice(
                ui,
                "Layout",
                "Shrinks by itself when space is short, and returns when there is room again. \
                 Compact layouts keep percentages but hide memory capacities and bars.",
                &mut s.preferred_layout,
                &[
                    (LayoutMode::Full, "Full, two rows"),
                    (LayoutMode::NoGraphs, "Without graphs, two rows"),
                    (LayoutMode::CompactTwoRows, "Compact, two rows"),
                    (LayoutMode::CompactOneRow, "Compact, one row"),
                ],
            );
        });
        if s.preferred_layout == LayoutMode::Full {
            card(ui, |ui| {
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
                if s.show_cpu_graph || s.show_gpu_graph {
                    slider(
                        ui,
                        "Graph history",
                        "How far back the graphs go.",
                        &mut s.history_seconds,
                        limits::HISTORY_SECONDS,
                        " s",
                    );
                }
            });
        }
        card(ui, |ui| {
            if s.shows_temperatures() {
                self.last_source = s.temperature_source;
            }
            let mut on = s.shows_temperatures();
            toggle(
                ui,
                "Temperatures",
                "CPU and GPU. The Sensors page has their source. Hiding them frees their space.",
                &mut on,
            );
            if on != s.shows_temperatures() {
                s.temperature_source = if on {
                    self.last_source
                } else {
                    TemperatureSource::Disabled
                };
            }
        });
        card(ui, |ui| {
            toggle(
                ui,
                "Network speed",
                "Download and upload rates after RAM and VRAM. Makes the widget wider.",
                &mut s.show_network,
            );
            if s.show_network {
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
            }
        });
    }
}
