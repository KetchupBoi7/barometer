//! Sensors: where readings come from.

use eframe::egui::Ui;

use barometer_core::format;
use barometer_core::metrics::{Snapshot, TemperatureProvider};
use barometer_core::settings::{
    GpuMemoryMode, Settings, TemperatureSource, ThermalZoneAggregation,
};

use crate::settings_window::controls::{card, choice, folded, hint, pick, text};

/// The temperature source without its details.
#[derive(Clone, Copy, PartialEq)]
enum Program {
    Any,
    Hwinfo,
    Windows,
}

impl Program {
    /// `None` when temperatures are hidden.
    fn of(source: TemperatureSource) -> Option<Self> {
        use TemperatureSource::*;
        match source {
            Auto => Some(Self::Any),
            HwinfoAuto | SharedMemory | GadgetRegistry => Some(Self::Hwinfo),
            WindowsNative => Some(Self::Windows),
            Disabled => None,
        }
    }

    fn source(self) -> TemperatureSource {
        match self {
            Self::Any => TemperatureSource::Auto,
            Self::Hwinfo => TemperatureSource::HwinfoAuto,
            Self::Windows => TemperatureSource::WindowsNative,
        }
    }
}

pub fn show(ui: &mut Ui, s: &mut Settings, graphics_cards: &[String], latest: Option<&Snapshot>) {
    card(ui, |ui| {
        pick(
            ui,
            "Graphics card",
            "For GPU usage, VRAM and temperature. Automatic picks the one with the most memory \
             of its own.",
            &mut s.gpu_adapter,
            graphics_cards,
            Some("Automatic"),
        );
    });
    if let Some(program) = Program::of(s.temperature_source) {
        let mut chosen = program;
        card(ui, |ui| {
            choice(
                ui,
                "Temperature source",
                &format!(
                    "Automatic tries HWiNFO, which is optional and must be running, then Windows \
                     for whatever is missing.\n{}",
                    status(latest)
                ),
                &mut chosen,
                &[
                    (Program::Any, "Automatic"),
                    (Program::Hwinfo, "HWiNFO"),
                    (Program::Windows, "Windows"),
                ],
            );
        });
        if chosen != program {
            s.temperature_source = chosen.source();
        }
    } else {
        hint(
            ui,
            "Temperatures are hidden. Turn them on under What to show to choose their source.",
        );
    }
    card(ui, |ui| {
        folded(
            ui,
            "Advanced",
            "Memory type and sensor filters. Only needed when a reading is wrong.",
            |ui| advanced(ui, s),
        );
    });
}

/// Where the temperatures on display come from.
fn status(latest: Option<&Snapshot>) -> String {
    let Some(latest) = latest else {
        return "Now: waiting for readings.".into();
    };
    let describe = |name: &str, value: Option<f64>, provider| {
        let from = match provider {
            TemperatureProvider::None => return format!("{name} not found"),
            TemperatureProvider::HwInfoSharedMemory | TemperatureProvider::HwInfoGadgetRegistry => {
                "HWiNFO"
            }
            TemperatureProvider::WindowsD3dkmt | TemperatureProvider::WindowsThermalZones => {
                "Windows"
            }
        };
        format!("{name} {} from {from}", format::temperature(value))
    };
    format!(
        "Now: {}, {}.",
        describe("CPU", latest.cpu_temp, latest.cpu_temp_provider),
        describe("GPU", latest.gpu_temp, latest.gpu_temp_provider)
    )
}

fn advanced(ui: &mut Ui, s: &mut Settings) {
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
    let program = Program::of(s.temperature_source);
    if program == Some(Program::Hwinfo) {
        choice(
            ui,
            "HWiNFO connection",
            "Automatic tries Shared Memory first, then the Gadget Registry.",
            &mut s.temperature_source,
            &[
                (TemperatureSource::HwinfoAuto, "Automatic"),
                (TemperatureSource::SharedMemory, "Shared Memory"),
                (TemperatureSource::GadgetRegistry, "Gadget Registry"),
            ],
        );
    }
    if matches!(program, Some(Program::Any | Program::Hwinfo)) {
        for (title, filter) in [
            ("CPU temperature sensor filter", &mut s.cpu_temp_sensor),
            ("GPU temperature sensor filter", &mut s.gpu_temp_sensor),
        ] {
            let description = "Part of an HWiNFO sensor's name.";
            text(ui, title, description, filter, "Automatic");
        }
    }
    if matches!(program, Some(Program::Any | Program::Windows)) {
        text(
            ui,
            "Windows thermal zone filter",
            "Part of a thermal zone's name, for the CPU temperature.",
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
    }
}
