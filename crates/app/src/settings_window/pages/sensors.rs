//! Sensors: where readings come from, what each of them says right now, and why
//! some are missing.

use std::time::{Duration, Instant};

use eframe::egui::*;

use barometer_core::explain::Missing;
use barometer_core::format::{self, Units};
use barometer_core::lang::{fill, tr};
use barometer_core::limits;
use barometer_core::metrics::{Snapshot, TemperatureProvider};
use barometer_core::programs::{AFTERBURNER, AIDA64, CORE_TEMP, HWINFO, LIBRE, RIVATUNER};
use barometer_core::reading::{Reading, Slot};
use barometer_core::settings::{
    GpuMemoryMode, Settings, TemperatureSource, ThermalZoneAggregation,
};

use super::items::{describe, is_ready, tile, TILE_HEIGHT};
use crate::settings_window::controls::*;
use crate::settings_window::{files, Lists, Window};

/// Programs that share what they know, and where to get them.
const PROGRAMS: [(&str, &str); 6] = [
    (HWINFO, "https://www.hwinfo.com/"),
    (
        LIBRE,
        "https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/releases",
    ),
    (CORE_TEMP, "https://www.alcpu.com/CoreTemp/"),
    (AIDA64, "https://www.aida64.com/"),
    (
        AFTERBURNER,
        "https://www.msi.com/Landing/afterburner/graphics-cards",
    ),
    (
        RIVATUNER,
        "https://www.guru3d.com/download/rtss-rivatuner-statistics-server-download/",
    ),
];

/// How often to look whether one of them was started.
const LOOK_AGAIN: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct State {
    looked: Option<Instant>,
    /// What was typed to find a sensor of another program.
    filter: String,
}

/// The temperature source without its details.
#[derive(Clone, Copy, PartialEq)]
enum Program {
    Any,
    Hwinfo,
    Libre,
    CoreTemp,
    Aida64,
    Afterburner,
    Windows,
}

impl Program {
    const ALL: [(Self, &'static str); 7] = [
        (Self::Any, "Automatic"),
        (Self::Hwinfo, "HWiNFO"),
        (Self::Libre, "LibreHardwareMonitor"),
        (Self::CoreTemp, "Core Temp"),
        (Self::Aida64, "AIDA64"),
        (Self::Afterburner, "MSI Afterburner"),
        (Self::Windows, "Windows"),
    ];

    /// `None` when temperatures are hidden.
    fn of(source: TemperatureSource) -> Option<Self> {
        use TemperatureSource as S;
        match source {
            S::Auto => Some(Self::Any),
            S::HwinfoAuto | S::SharedMemory | S::GadgetRegistry => Some(Self::Hwinfo),
            S::LibreHardwareMonitor => Some(Self::Libre),
            S::CoreTemp => Some(Self::CoreTemp),
            S::Aida64 => Some(Self::Aida64),
            S::Afterburner => Some(Self::Afterburner),
            S::WindowsNative => Some(Self::Windows),
            S::Disabled => None,
        }
    }

    fn source(self) -> TemperatureSource {
        match self {
            Self::Any => TemperatureSource::Auto,
            Self::Hwinfo => TemperatureSource::HwinfoAuto,
            Self::Libre => TemperatureSource::LibreHardwareMonitor,
            Self::CoreTemp => TemperatureSource::CoreTemp,
            Self::Aida64 => TemperatureSource::Aida64,
            Self::Afterburner => TemperatureSource::Afterburner,
            Self::Windows => TemperatureSource::WindowsNative,
        }
    }
}

impl Window {
    pub(super) fn sensors(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let state = &mut self.pages.sensors;
        if state.looked.is_none_or(|time| time.elapsed() > LOOK_AGAIN) {
            state.looked = Some(Instant::now());
            self.collect_lists(&ctx);
        }
        ctx.request_repaint_after(LOOK_AGAIN);
        let units = self.settings.units();
        for reading in [Reading::CpuTemp, Reading::GpuTemp] {
            self.pages.wanted.insert(reading.into());
        }
        let latest = self.preview.latest();
        let s = &mut self.settings;

        heading(ui, "Graphics card");
        card(ui, |ui| {
            let help = tr("Automatic picks the one with the most memory of its own.");
            let details = match latest.map(|latest| latest.card.as_str()) {
                Some(card) if !card.is_empty() => {
                    format!("{help}\n{}", fill(tr("Now: {}"), &[card]))
                }
                _ => help.to_owned(),
            };
            pick(
                ui,
                "Graphics card",
                details,
                &mut s.gpu_adapter,
                &self.lists.graphics_cards,
                Some("Automatic"),
            );
            toggle(
                ui,
                "Wake a sleeping card",
                "Laptops put their graphics card to sleep when nothing uses it. Reading it anyway \
                 keeps it awake, and the battery lasts less long.",
                &mut s.wake_cards,
            );
        });
        temperatures(ui, s, latest, units);
        programs(ui, &self.lists);
        network(ui, s, &self.lists);
        heading(ui, "Advanced");
        card(ui, |ui| {
            folded(
                ui,
                "Memory type, filters and scripts",
                "Only needed when a reading is wrong.",
                |ui| advanced(ui, s),
            );
        });
        self.everything(ui, units);
        self.other_sensors(ui, units);
    }

    /// All readings: those that work here, and what the others need.
    fn everything(&mut self, ui: &mut Ui, units: Units) {
        let ready = Reading::ALL.iter().copied().filter(|r| is_ready(*r));
        self.pages.wanted.extend(ready.clone().map(Slot::from));
        let latest = self.preview.latest();
        let asked = |reading: Reading| {
            let slot = reading.into();
            latest.is_some_and(|all| all.value(&slot).is_ok() || all.more.contains_key(&slot))
        };
        // They take a moment after the page opens.
        let all_asked = ready.clone().all(asked);
        let (mut working, mut missing) = (Vec::new(), Vec::new());
        for reading in ready {
            match describe(latest, &reading.into(), units) {
                Ok(text) => working.push((reading, text)),
                Err(why) => missing.push((reading, why)),
            }
        }
        let mut add = None;
        heading(ui, "All readings");
        card(ui, |ui| {
            let count = |text: &str, readings: usize| {
                if all_asked {
                    fill(text, &[&readings.to_string()])
                } else {
                    tr("Reading them now.").into()
                }
            };
            let details = count(
                tr("{} of them. Click one to add it to your own layout."),
                working.len(),
            );
            folded(ui, "What works on this PC", details, |ui| {
                for (reading, text) in &working {
                    let about = reading.about();
                    let name = tr(about.title);
                    if is_searching() {
                        row(ui, name.to_owned(), text.clone(), 0.0, |_| {});
                    } else if tile(ui, about.icon, name, text).clicked() {
                        add = Some(*reading);
                    }
                }
            });
            let details = count(tr("{} of them, and why they are missing."), missing.len());
            folded(ui, "What doesn't", details, |ui| {
                for (reading, why) in &missing {
                    let name = tr(reading.about().title).to_owned();
                    row(ui, name, explain(why), 0.0, |_| {});
                }
            });
        });
        if let Some(reading) = add {
            self.add_item(reading, "");
        }
    }

    /// The sensors of other programs, of which there can be hundreds.
    fn other_sensors(&mut self, ui: &mut Ui, units: Units) {
        if is_searching() || self.lists.sensors.is_empty() {
            return;
        }
        heading(ui, "Sensors of other programs");
        let mut add = None;
        let filter = &mut self.pages.sensors.filter;
        card(ui, |ui| {
            text(
                ui,
                "Find a sensor",
                "Click one to add it to your own layout.",
                filter,
                "",
            );
            let words = filter.to_lowercase();
            let fits = |id: &str| {
                let id = id.to_lowercase();
                words.split_whitespace().all(|word| id.contains(word))
            };
            let shown: Vec<_> = self
                .lists
                .sensors
                .iter()
                .map(|found| (found.id(), found))
                .filter(|(id, _)| fits(id))
                .collect();
            ScrollArea::vertical()
                .id_salt("sensors of others")
                .max_height(8.0 * TILE_HEIGHT)
                .auto_shrink([false, true])
                .show_rows(ui, TILE_HEIGHT, shown.len(), |ui, range| {
                    for (id, found) in &shown[range] {
                        let value = found.value();
                        let text = format::value(Reading::Sensor, Some(&value), units);
                        if tile(ui, Reading::Sensor.about().icon, id, &text).clicked() {
                            add = Some(id.clone());
                        }
                    }
                });
            ui.add_space(8.0);
        });
        if let Some(id) = add {
            self.add_item(Reading::Sensor, &id);
        }
    }
}

/// Why a reading is missing, and what to do about it.
pub fn explain(missing: &Missing) -> String {
    match missing.fix() {
        Some(fix) => format!("{} {fix}", missing.why()),
        None => missing.why(),
    }
}

/// A temperature and where it comes from, or why there is none.
fn temperature(latest: Option<&Snapshot>, reading: Reading, units: Units) -> String {
    let Some(latest) = latest else {
        return tr("Reading it now.").into();
    };
    let provider = match reading {
        Reading::CpuTemp => latest.cpu_temp_provider,
        _ => latest.gpu_temp_provider,
    };
    match describe(Some(latest), &reading.into(), units) {
        Ok(value) => {
            let from = match provider {
                TemperatureProvider::HwInfoSharedMemory
                | TemperatureProvider::HwInfoGadgetRegistry => HWINFO,
                TemperatureProvider::WindowsD3dkmt | TemperatureProvider::WindowsThermalZones => {
                    "Windows"
                }
                other => other.name(),
            };
            fill(tr("{} from {}"), &[&value, from])
        }
        Err(missing) => explain(&missing),
    }
}

fn temperatures(ui: &mut Ui, s: &mut Settings, latest: Option<&Snapshot>, units: Units) {
    heading(ui, "Temperatures");
    let Some(program) = Program::of(s.temperature_source) else {
        hint(
            ui,
            "Temperatures are hidden. Turn them on under What to show to choose their source.",
        );
        return;
    };
    let mut chosen = program;
    card(ui, |ui| {
        choice(
            ui,
            "Temperature source",
            "Automatic asks the programs below that run, and then Windows.",
            &mut chosen,
            &Program::ALL,
        );
        for reading in [Reading::CpuTemp, Reading::GpuTemp] {
            let details = temperature(latest, reading, units);
            row(ui, reading.about().title, details, 0.0, |_| {});
        }
    });
    if chosen != program {
        s.temperature_source = chosen.source();
    }
}

/// Which of the programs that know more than Windows are there.
fn programs(ui: &mut Ui, lists: &Lists) {
    heading(ui, "Programs that know more");
    hint(
        ui,
        "Windows tells apps little about temperatures and fans. One of these fills the gaps, if \
         you like. barometer finds it by itself once it runs.",
    );
    if !is_searching() {
        ui.add_space(4.0);
    }
    card(ui, |ui| {
        for (name, address) in PROGRAMS {
            let count = lists.sensors.iter().filter(|s| s.program == name).count();
            let runs = lists.programs.iter().any(|program| program == name);
            let missing = if runs {
                Missing::SharesNothing(name)
            } else {
                Missing::NeedsProgram(name)
            };
            let details = if count > 0 {
                fill(tr("Running, with {} sensors."), &[&count.to_string()])
            } else if runs && name == RIVATUNER {
                tr("Running. It tells the frames per second of a game.").into()
            } else {
                explain(&missing)
            };
            row(ui, name.to_owned(), details, CONTROL_WIDTH / 2.0, |ui| {
                let label = tr("Website");
                let button = ui.add(Button::new(label).min_size(vec2(0.0, 32.0)));
                let button = button.accessible_name(format!("{label}: {name}"));
                if button.on_hover_text(address).clicked() {
                    files::open(address);
                }
            });
        }
    });
}

fn network(ui: &mut Ui, s: &mut Settings, lists: &Lists) {
    heading(ui, "Network");
    card(ui, |ui| {
        pick(
            ui,
            "Network adapter",
            "For the speeds and the amount of data.",
            &mut s.network_adapter,
            &lists.adapters,
            Some("All of them"),
        );
        text(
            ui,
            "Address to ping",
            "Such as 1.1.1.1 or example.com. It is asked every few seconds while a ping is \
             shown, which goes online. Empty turns it off.",
            &mut s.ping_host,
            tr("Off"),
        );
    });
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
    if !matches!(program, None | Some(Program::Windows)) {
        for (title, filter) in [
            ("CPU temperature sensor filter", &mut s.cpu_temp_sensor),
            ("GPU temperature sensor filter", &mut s.gpu_temp_sensor),
        ] {
            let description = "Part of the sensor's name in the other program.";
            text(ui, title, description, filter, tr("Automatic"));
        }
    }
    if matches!(program, Some(Program::Any | Program::Windows)) {
        text(
            ui,
            "Windows thermal zone filter",
            "Part of a thermal zone's name, for the CPU temperature.",
            &mut s.windows_thermal_zone_filter,
            tr("All zones"),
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
    number(
        ui,
        "Run scripts every",
        "For items that show what a command of yours writes.",
        &mut s.script_seconds,
        limits::SCRIPT_SECONDS,
        tr(" s"),
    );
}
