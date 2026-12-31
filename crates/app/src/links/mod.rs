//! What other programs can get from barometer. All of it is off until someone
//! turns it on.

mod discord;
mod lights;
mod server;

use barometer_core::color::{Color, Palette, Theme};
use barometer_core::format;
use barometer_core::metrics::Snapshot;
use barometer_core::reading::{Kind, Reading};
use barometer_core::settings::{ColorBy, Settings};

use crate::{clock, json, update};

pub use server::{address_of_this_pc, new_key};

/// Belongs to the thread with the sensors, so nothing here may take long.
#[derive(Default)]
pub struct Links {
    server: Option<server::Server>,
    lights: Option<lights::Lights>,
    discord: Option<discord::Discord>,
}

impl Links {
    pub fn follow(&mut self, snapshot: &Snapshot, settings: &Settings) {
        let place = settings.server.then(|| server::Place::from(settings));
        if self.server.as_ref().map(server::Server::place) != place.as_ref() {
            // The old one goes first, because both could want the same port.
            self.server = None;
            self.server = place.map(server::Server::start);
        }
        if let Some(server) = &self.server {
            server.publish(snapshot, settings);
        }

        if settings.open_rgb {
            let lights = self.lights.get_or_insert_with(lights::Lights::start);
            lights.show(heat_color(snapshot, settings));
        } else {
            self.lights = None;
        }

        let app = settings.discord_app.trim();
        if settings.discord && !app.is_empty() {
            if self.discord.as_ref().is_none_or(|d| d.app() != app) {
                self.discord = Some(discord::Discord::start(app.into()));
            }
            if let Some(discord) = &self.discord {
                discord.show(discord_lines(snapshot, settings));
            }
        } else {
            self.discord = None;
        }
    }
}

/// How hot the PC is as a colour, from blue to red.
fn heat_color(snapshot: &Snapshot, settings: &Settings) -> Color {
    const COOL: f64 = 35.0;
    const HOT: f64 = 90.0;
    let hottest = snapshot.cpu_temp.into_iter().chain(snapshot.gpu_temp);
    let hottest = hottest.reduce(f64::max);
    let share = match hottest {
        Some(celsius) => (celsius - COOL) / (HOT - COOL),
        // Without any temperature, it shows how busy the PC is.
        None => {
            let busiest = snapshot.cpu.into_iter().chain(snapshot.gpu);
            busiest.fold(0.0, f64::max) / 100.0
        }
    };
    let settings = Settings {
        color_by: ColorBy::Heat,
        adaptive_colors: true,
        color_blind: settings.color_blind,
        ..Settings::default()
    };
    Palette::resolve(&settings, Theme::default()).graph_at(share)
}

/// The two lines that Discord shows.
fn discord_lines(snapshot: &Snapshot, settings: &Settings) -> [String; 2] {
    let units = settings.units();
    let line = |name: &str, readings: &[Reading]| {
        let values: Vec<String> = readings
            .iter()
            .filter_map(|reading| {
                let value = snapshot.value(&(*reading).into()).ok()?;
                Some(format::value(*reading, Some(&value), units))
            })
            .collect();
        (!values.is_empty()).then(|| format!("{name} {}", values.join(" ")))
    };
    let join = |parts: [Option<String>; 2]| {
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        parts.join(" · ")
    };
    [
        join([
            line("CPU", &[Reading::CpuUse, Reading::CpuTemp]),
            line("GPU", &[Reading::GpuUse, Reading::GpuTemp]),
        ]),
        join([line("RAM", &[Reading::Ram]), line("VRAM", &[Reading::Vram])]),
    ]
}

/// All readings with a value. Another barometer reads this too.
pub fn as_json(snapshot: &Snapshot, settings: &Settings) -> String {
    let units = settings.units();
    let readings: Vec<String> = snapshot
        .values()
        .iter()
        .map(|(slot, value)| {
            let about = slot.reading.about();
            let kind = value.kind.unwrap_or(about.kind);
            let text = format::value(slot.reading, Some(value), units);
            let mut parts = vec![("title", json::quote(about.title))];
            if value.number.is_finite() && kind != Kind::Text {
                parts.push(("number", value.number.to_string()));
            }
            parts.push(("text", json::quote(&text)));
            parts.push(("kind", json::quote(kind.key())));
            if !value.unit.is_empty() {
                parts.push(("unit", json::quote(&value.unit)));
            }
            if !value.text.is_empty() && value.text != text {
                parts.push(("name", json::quote(&value.text)));
            }
            if let Some(memory) = value.amount {
                parts.push(("used", memory.used_gib.to_string()));
                parts.push(("total", memory.total_gib.to_string()));
            }
            let parts = parts
                .iter()
                .map(|(name, value)| format!("\"{name}\": {value}"));
            let parts: Vec<String> = parts.collect();
            format!(
                "    {}: {{{}}}",
                json::quote(&slot.to_string()),
                parts.join(", ")
            )
        })
        .collect();
    format!(
        "{{\n  \"program\": \"barometer\",\n  \"version\": {},\n  \"time\": {},\n  \"readings\": {{\n{}\n  }}\n}}\n",
        json::quote(update::VERSION),
        json::quote(&clock::now().to_string()),
        readings.join(",\n")
    )
}

/// The same for Prometheus and programs that read its format.
pub fn as_metrics(snapshot: &Snapshot) -> String {
    let mut text = String::new();
    let mut last = None;
    for (slot, value) in snapshot.values() {
        let about = slot.reading.about();
        if !value.number.is_finite() || value.kind.unwrap_or(about.kind) == Kind::Text {
            continue;
        }
        let name = snake_case(about.key);
        if last != Some(slot.reading) {
            text += &format!("# HELP barometer_{name} {}\n", about.title);
            text += &format!("# TYPE barometer_{name} gauge\n");
            last = Some(slot.reading);
        }
        let source = slot.source.replace('\\', "\\\\").replace('"', "\\\"");
        let source = source.replace('\n', "\\n");
        let labels = if source.is_empty() {
            String::new()
        } else {
            format!("{{source=\"{source}\"}}")
        };
        text += &format!("barometer_{name}{labels} {}\n", value.number);
    }
    text
}

fn snake_case(key: &str) -> String {
    let mut name = String::new();
    for letter in key.chars() {
        if letter.is_ascii_uppercase() {
            name.push('_');
        }
        name.push(letter.to_ascii_lowercase());
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use barometer_core::metrics::Memory;
    use barometer_core::reading::{Slot, Value};
    use std::time::Instant;

    fn snapshot() -> Snapshot {
        let mut snapshot = Snapshot::empty(Instant::now());
        snapshot.cpu = Some(45.0);
        snapshot.gpu = Some(7.5);
        snapshot.card = "A \"fast\" card".into();
        snapshot.ram = Some(Memory {
            percent: 50.0,
            used_gib: 16.0,
            total_gib: 32.0,
        });
        let song = Value::text("A song");
        snapshot.more.insert(Reading::Song.into(), Ok(song));
        let other = Slot::new(Reading::GpuUse, "Intel");
        snapshot.more.insert(other, Ok(Value::number(3.0)));
        snapshot
    }

    #[test]
    fn writes_json() {
        let text = as_json(&snapshot(), &Settings::default());
        let object = json::object(text.as_bytes()).expect("valid JSON");
        let readings = json::inside(&object, "readings").unwrap();
        let of = |name: &str| json::inside(&readings, name).unwrap();
        let cpu = of("cpuUse");
        assert_eq!(json::number(&cpu, "number"), Some(45.0));
        assert_eq!(json::text(&cpu, "text").as_deref(), Some("45%"));
        assert_eq!(json::text(&cpu, "kind").as_deref(), Some("percent"));
        let name = json::text(&of("gpuUse"), "name");
        assert_eq!(name.as_deref(), Some("A \"fast\" card"));
        assert_eq!(json::number(&of("gpuUse:Intel"), "number"), Some(3.0));
        assert_eq!(json::number(&of("ram"), "total"), Some(32.0));
        assert_eq!(json::text(&of("song"), "text").as_deref(), Some("A song"));
        assert_eq!(json::number(&of("song"), "number"), None);
        assert!(json::inside(&readings, "cpuTemp").is_none());
        let version = json::text(&object, "version");
        assert_eq!(version.as_deref(), Some(update::VERSION));
    }

    #[test]
    fn writes_metrics() {
        let text = as_metrics(&snapshot());
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.contains(&"barometer_cpu_use 45"));
        assert!(lines.contains(&"barometer_gpu_use{source=\"Intel\"} 3"));
        assert!(!text.contains("song"));
        let types = lines
            .iter()
            .filter(|line| line.contains("# TYPE barometer_gpu_use "));
        assert_eq!(types.count(), 1);
    }

    #[test]
    fn colours_and_lines_follow_the_readings() {
        let settings = Settings::default();
        let mut snapshot = snapshot();
        let busy = heat_color(&snapshot, &settings);
        snapshot.cpu_temp = Some(95.0);
        let hot = heat_color(&snapshot, &settings);
        assert!(hot.r > 200 && hot.r > busy.r && hot != busy);
        let [first, second] = discord_lines(&snapshot, &settings);
        assert_eq!(first, "CPU 45% 95°C · GPU 8%");
        assert_eq!(second, "RAM 50%");
    }
}
