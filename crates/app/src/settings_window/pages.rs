//! What is on each page. Names and explanations follow the original mod.

use eframe::egui::*;

use barometer_core::settings::{
    GpuMemoryMode, LayoutMode, NetworkUnit, Settings, TemperatureSource, ThermalZoneAggregation,
};

use super::controls::{
    card, choice, color, focus_ring, notice, number, pick, slider, text, toggle,
};
use super::{look, Window};
use crate::startup;

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    General,
    Layout,
    Appearance,
    Alerts,
    Sensors,
}

const PAGES: [(Page, &str, &str); 5] = [
    (Page::General, "General", "\u{E713}"),
    (Page::Layout, "Layout", "\u{ECA5}"),
    (Page::Appearance, "Appearance", "\u{E790}"),
    (Page::Alerts, "Alerts", "\u{EA8F}"),
    (Page::Sensors, "Sensors", "\u{E9D9}"),
];

const COLOR_HELP: &str = "#RRGGBB or #AARRGGBB. Used when adaptive colors are off.";
const LATER: &str = "Not available yet. It arrives together with moving the widget by mouse.";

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
    }

    pub fn page(&mut self, ui: &mut Ui) {
        let name = PAGES
            .iter()
            .find(|(page, ..)| *page == self.page)
            .map_or("", |(_, name, _)| name);
        ui.add_space(12.0);
        ui.heading(name);
        ui.add_space(12.0);
        ScrollArea::vertical()
            .id_salt(name)
            .auto_shrink(false)
            .show(ui, |ui| {
                Frame::new()
                    .inner_margin(Margin {
                        right: 20,
                        bottom: 20,
                        ..Margin::ZERO
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width().min(1000.0));
                        self.notices(ui);
                        match self.page {
                            Page::General => self.general(ui),
                            Page::Layout => layout(ui, &mut self.settings),
                            Page::Appearance => {
                                appearance(ui, &mut self.settings, &self.lists.fonts);
                            }
                            Page::Alerts => alerts(ui, &mut self.settings),
                            Page::Sensors => {
                                sensors(ui, &mut self.settings, &self.lists.graphics_cards);
                            }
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

    fn general(&mut self, ui: &mut Ui) {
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
        number(
            ui,
            "Update interval",
            "From 1 to 10 seconds. One second is recommended for quick monitoring; a longer \
             interval reduces wakeups.",
            &mut self.settings.update_interval,
            1..=10,
            " s",
        );
        card(
            ui,
            "Reset settings",
            "Puts every setting back to its default. Start with Windows is kept.",
            |ui| {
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
            },
        );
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
}

fn layout(ui: &mut Ui, s: &mut Settings) {
    choice(
        ui,
        "Preferred layout",
        "Starts with this layout and fits a more compact one if needed. Restores your choice when \
         space returns. Compact layouts keep percentages but hide memory capacities and bars.",
        &mut s.preferred_layout,
        &[
            (LayoutMode::Full, "Full, two rows"),
            (LayoutMode::NoGraphs, "Without graphs, two rows"),
            (LayoutMode::CompactTwoRows, "Compact, two rows"),
            (LayoutMode::CompactOneRow, "Compact, one row"),
        ],
    );
    slider(
        ui,
        "Widget width",
        "Full-layout width with all fields shown, in logical pixels. Hidden temperatures reduce \
         it. The other layouts are as wide as their content.",
        &mut s.width,
        330..=800,
        "",
    );
    number(
        ui,
        "Left offset",
        "Preferred distance from the left edge of the taskbar in logical pixels. The nearest \
         readable gap is chosen automatically.",
        &mut s.left_offset,
        0..=10_000,
        "",
    );
    toggle(
        ui,
        "Show CPU graph",
        "Show CPU history in the Full layout when it fits. CPU usage stays visible.",
        &mut s.show_cpu_graph,
    );
    toggle(
        ui,
        "Show GPU graph",
        "Show GPU history in the Full layout when it fits. GPU usage stays visible. Hiding both \
         graphs narrows their shared column.",
        &mut s.show_gpu_graph,
    );
    slider(
        ui,
        "Graph history",
        "How far back the CPU and GPU graphs go.",
        &mut s.history_seconds,
        15..=180,
        " s",
    );
    toggle(
        ui,
        "Show network speed",
        "Adds download and upload rates after RAM and VRAM. The widget grows by the width of this \
         column.",
        &mut s.show_network,
    );
    ui.add_enabled_ui(s.show_network, |ui| {
        choice(
            ui,
            "Network speed unit",
            "Bytes use 1024-based KB/s, MB/s and GB/s. Bits use 1000-based Kbps, Mbps and Gbps.",
            &mut s.network_unit,
            &[
                (NetworkUnit::Bytes, "Bytes per second (MB/s)"),
                (NetworkUnit::Bits, "Bits per second (Mbps)"),
            ],
        );
    });
    // Shown so that nobody looks for them, but they would do nothing yet.
    ui.add_enabled_ui(false, |ui| {
        number(ui, "Taskbar monitor", LATER, &mut s.monitor, 1..=32, "");
        toggle(ui, "Show on all monitors", LATER, &mut s.all_monitors);
        text(ui, "Move widget hotkey", LATER, &mut s.move_hotkey, "None");
    });
}

fn appearance(ui: &mut Ui, s: &mut Settings, fonts: &[String]) {
    pick(
        ui,
        "Font family",
        "The default is tuned for the compact taskbar layout.",
        &mut s.font_family,
        fonts,
        None,
    );
    number(
        ui,
        "Font size",
        "From 9 to 13 pixels.",
        &mut s.font_size,
        9..=13,
        "",
    );
    slider(
        ui,
        "Text opacity",
        "Labels are slightly dimmer on purpose. Windows high-contrast mode keeps important \
         content fully visible.",
        &mut s.text_opacity,
        0..=100,
        "%",
    );
    toggle(
        ui,
        "Adapt colors to the taskbar theme",
        "Uses contrasting light, dark or high-contrast colors for text, graphs and alerts. Turn \
         off to use exactly the colors below.",
        &mut s.adaptive_colors,
    );
    ui.add_enabled_ui(!s.adaptive_colors, |ui| {
        color(
            ui,
            "Text color",
            "#RRGGBB or #AARRGGBB. Leave empty for the system color. Used when adaptive colors \
             are off.",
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

fn alerts(ui: &mut Ui, s: &mut Settings) {
    const ABOVE: &str = "At least one above the warning, which moves it up if needed.";
    number(
        ui,
        "CPU temperature warning",
        "From 40 to 95 degrees Celsius.",
        &mut s.cpu_warning_temp,
        40..=95,
        "\u{B0}C",
    );
    number(
        ui,
        "CPU critical temperature",
        ABOVE,
        &mut s.cpu_critical_temp,
        s.cpu_warning_temp + 1..=105,
        "\u{B0}C",
    );
    ui.add_space(8.0);
    number(
        ui,
        "GPU temperature warning",
        "From 40 to 105 degrees Celsius.",
        &mut s.gpu_warning_temp,
        40..=105,
        "\u{B0}C",
    );
    number(
        ui,
        "GPU critical temperature",
        ABOVE,
        &mut s.gpu_critical_temp,
        s.gpu_warning_temp + 1..=115,
        "\u{B0}C",
    );
    ui.add_space(8.0);
    number(
        ui,
        "Memory usage warning",
        "From 50 to 98 percent. Applies to RAM and VRAM.",
        &mut s.memory_warning_percent,
        50..=98,
        "%",
    );
    number(
        ui,
        "Critical memory usage",
        ABOVE,
        &mut s.memory_critical_percent,
        s.memory_warning_percent + 1..=100,
        "%",
    );
}

fn sensors(ui: &mut Ui, s: &mut Settings, graphics_cards: &[String]) {
    use TemperatureSource::*;
    pick(
        ui,
        "Graphics card",
        "GPU usage, VRAM and temperature follow this card. Automatic picks the one with the most \
         memory of its own.",
        &mut s.gpu_adapter,
        graphics_cards,
        Some("Automatic"),
    );
    choice(
        ui,
        "GPU memory type",
        "Automatic uses shared memory for integrated graphics and dedicated VRAM for a separate \
         card.",
        &mut s.gpu_memory_mode,
        &[
            (GpuMemoryMode::Auto, "Automatic"),
            (GpuMemoryMode::Dedicated, "Dedicated VRAM"),
            (GpuMemoryMode::Shared, "Shared GPU memory"),
        ],
    );
    ui.add_space(8.0);
    choice(
        ui,
        "Temperature source",
        "Automatic is recommended: it tries HWiNFO, then Windows' own sensors for whatever is \
         missing. HWiNFO is optional and must be running. Disabled hides both temperatures and \
         frees their space.",
        &mut s.temperature_source,
        &[
            (Auto, "Automatic"),
            (HwinfoAuto, "HWiNFO automatic"),
            (SharedMemory, "HWiNFO Shared Memory"),
            (GadgetRegistry, "HWiNFO Gadget Registry"),
            (WindowsNative, "Windows native"),
            (Disabled, "Disabled"),
        ],
    );
    let source = s.temperature_source;
    let hwinfo = matches!(source, Auto | HwinfoAuto | SharedMemory | GadgetRegistry);
    ui.add_enabled_ui(hwinfo, |ui| {
        text(
            ui,
            "CPU temperature sensor filter",
            "Part of an HWiNFO sensor name. Only needed when the wrong sensor is chosen.",
            &mut s.cpu_temp_sensor,
            "Automatic",
        );
        text(
            ui,
            "GPU temperature sensor filter",
            "Part of an HWiNFO sensor name. Only needed when the wrong sensor is chosen.",
            &mut s.gpu_temp_sensor,
            "Automatic",
        );
    });
    ui.add_enabled_ui(matches!(source, Auto | WindowsNative), |ui| {
        text(
            ui,
            "Windows thermal zone filter",
            "Part of a thermal zone's name, for the CPU temperature. Empty uses every valid zone.",
            &mut s.windows_thermal_zone_filter,
            "All zones",
        );
        choice(
            ui,
            "Windows thermal zone aggregation",
            "How several zones become one temperature. Hottest is safer for alerts.",
            &mut s.windows_thermal_zone_aggregation,
            &[
                (ThermalZoneAggregation::Average, "Average"),
                (ThermalZoneAggregation::Hottest, "Hottest"),
            ],
        );
    });
}
