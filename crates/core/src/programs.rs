//! Sensors that other programs share, and how to read what they share.
//!
//! Every layout here comes from the documentation or the headers that the
//! programs' makers published.

use crate::hwinfo::{adapter_score, parse_number, Picker};
use crate::reading::{Kind, Value};

pub const HWINFO: &str = "HWiNFO";
pub const LIBRE: &str = "LibreHardwareMonitor";
pub const CORE_TEMP: &str = "Core Temp";
pub const AIDA64: &str = "AIDA64";
pub const AFTERBURNER: &str = "MSI Afterburner";
pub const RIVATUNER: &str = "RivaTuner Statistics Server";

/// One sensor of another program.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub program: &'static str,
    /// The device, such as `CPU [#0]: Intel Core i9-14900HX`.
    pub sensor: String,
    pub label: String,
    pub kind: Kind,
    /// As the program writes it.
    pub unit: String,
    pub number: f64,
}

impl Found {
    pub fn new(program: &'static str, sensor: &str, label: &str, unit: &str, number: f64) -> Self {
        let unit = unit.trim();
        let (kind, unit, factor, shift) = match unit.to_lowercase().as_str() {
            "%" => (Kind::Percent, "%", 1.0, 0.0),
            "°c" | "c" | "℃" => (Kind::Temperature, "°C", 1.0, 0.0),
            "°f" | "f" | "℉" => (Kind::Temperature, "°C", 5.0 / 9.0, -32.0),
            "mhz" => (Kind::Frequency, "MHz", 1.0, 0.0),
            "ghz" => (Kind::Frequency, "MHz", 1000.0, 0.0),
            "w" => (Kind::Power, "W", 1.0, 0.0),
            "mw" => (Kind::Power, "W", 0.001, 0.0),
            "rpm" => (Kind::Fan, "RPM", 1.0, 0.0),
            "fps" => (Kind::Frames, "FPS", 1.0, 0.0),
            _ => (Kind::Other, unit, 1.0, 0.0),
        };
        Self {
            program,
            sensor: sensor.trim().into(),
            label: label.trim().into(),
            kind,
            unit: unit.into(),
            number: (number + shift) * factor,
        }
    }

    /// From a value written with its unit, such as `46,9 °C`.
    pub fn read(program: &'static str, sensor: &str, label: &str, value: &str) -> Option<Self> {
        let number = parse_number(value)?;
        let unit = value.trim_start_matches(|c: char| {
            c.is_ascii_digit() || c.is_whitespace() || "+-.,".contains(c)
        });
        Some(Self::new(program, sensor, label, unit, number))
    }

    /// How the settings name it.
    pub fn id(&self) -> String {
        let device = if self.sensor.is_empty() {
            String::new()
        } else {
            format!("{} / ", self.sensor)
        };
        let unit = if self.unit.is_empty() {
            String::new()
        } else {
            format!(" ({})", self.unit)
        };
        format!("{} / {device}{}{unit}", self.program, self.label)
    }

    pub fn value(&self) -> Value {
        Value {
            number: self.number,
            text: self.label.clone(),
            kind: Some(self.kind),
            unit: self.unit.clone(),
            ..Value::default()
        }
    }
}

/// The sensor with this name, or the first one that contains every part of it.
pub fn pick<'a>(found: &'a [Found], wanted: &str, kind: Option<Kind>) -> Option<&'a Found> {
    let suits = |f: &&Found| kind.is_none_or(|kind| kind == f.kind);
    if let Some(exact) = found.iter().filter(suits).find(|f| f.id() == wanted) {
        return Some(exact);
    }
    let words: Vec<String> = wanted
        .to_lowercase()
        .split_whitespace()
        .filter(|word| *word != "/")
        .map(str::to_owned)
        .collect();
    found.iter().filter(suits).find(|f| {
        let id = f.id().to_lowercase();
        !words.is_empty() && words.iter().all(|word| id.contains(word))
    })
}

/// Offers every temperature, for the usual processor and graphics card ones.
pub fn offer(found: &[Found], picker: &mut Picker) {
    for f in found.iter().filter(|f| f.kind == Kind::Temperature) {
        // Core Temp and others leave zero where they have no reading.
        if f.number > 0.0 && f.number <= 200.0 {
            picker.offer(&f.sensor, &f.label, f.number);
        }
    }
}

/// The hottest spot of a graphics card. An empty name accepts any card.
pub fn hot_spot<'a>(found: &'a [Found], card: &str) -> Option<&'a Found> {
    found
        .iter()
        .filter(|f| f.kind == Kind::Temperature)
        .find(|f| {
            let label = f.label.to_lowercase();
            let hot = label.contains("hot spot") || label.contains("hotspot");
            hot && f.number > 0.0 && adapter_score(&f.sensor, card).is_some()
        })
}

/// What a graphics card uses, for drivers that don't tell Windows.
pub fn card_power<'a>(found: &'a [Found], card: &str) -> Option<&'a Found> {
    let labels = ["board", "gpu power", "package", "power"];
    power(found, &labels, |f| adapter_score(&f.sensor, card).is_some())
}

/// What the processor uses.
pub fn processor_power(found: &[Found]) -> Option<&Found> {
    let labels = ["cpu package", "cpu ppt", "package", "cpu power", "power"];
    power(found, &labels, |f| {
        let text = format!("{} {}", f.sensor, f.label).to_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
        has(&["cpu", "intel core", "ryzen", "processor"]) && !has(&["gpu", "radeon", "limit"])
    })
}

fn power<'a>(
    found: &'a [Found],
    labels: &[&str],
    suits: impl Fn(&Found) -> bool,
) -> Option<&'a Found> {
    labels.iter().find_map(|label| {
        let mut watts = found.iter().filter(|f| f.kind == Kind::Power && suits(f));
        watts.find(|f| f.label.to_lowercase().contains(label))
    })
}

/// The fan to show when none was chosen: the processor's, or the first that
/// turns.
pub fn usual_fan(found: &[Found]) -> Option<&Found> {
    let fans = || found.iter().filter(|f| f.kind == Kind::Fan);
    let of_processor = |f: &&Found| f.label.to_lowercase().contains("cpu");
    fans()
        .find(of_processor)
        .or_else(|| fans().find(|f| f.number > 0.0))
        .or_else(|| fans().next())
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(bytes: &[u8], at: usize) -> Option<f64> {
    let number = f32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?);
    // The largest number stands for "no reading".
    (number.is_finite() && number < f32::MAX).then_some(f64::from(number))
}

/// The text up to the first zero.
fn text_at(bytes: &[u8], at: usize, length: usize) -> Option<&[u8]> {
    let text = bytes.get(at..at + length)?;
    let end = text.iter().position(|b| *b == 0).unwrap_or(length);
    Some(&text[..end])
}

pub mod core_temp {
    use super::*;

    const LOAD: usize = 0;
    const MAXIMUM: usize = LOAD + 256 * 4;
    const CORES: usize = MAXIMUM + 128 * 4;
    const PROCESSORS: usize = CORES + 4;
    const TEMPERATURE: usize = PROCESSORS + 4;
    const SPEED: usize = TEMPERATURE + 256 * 4 + 4;
    const NAME: usize = SPEED + 12;
    const FLAGS: usize = NAME + 100;
    const VERSION: usize = FLAGS + 4;
    const POWER: usize = VERSION + 4 + 128 * 4;

    /// The shared memory `CoreTempMappingObjectEx`.
    pub fn parse(bytes: &[u8], decode: impl Fn(&[u8]) -> String) -> Vec<Found> {
        read(bytes, decode).unwrap_or_default()
    }

    fn read(bytes: &[u8], decode: impl Fn(&[u8]) -> String) -> Option<Vec<Found>> {
        let cores = u32_at(bytes, CORES)? as usize;
        let processors = (u32_at(bytes, PROCESSORS)? as usize).max(1);
        if cores == 0 || cores.checked_mul(processors)? > 256 {
            return None;
        }
        let flags = bytes.get(FLAGS..FLAGS + 4)?;
        let (fahrenheit, to_maximum) = (flags[0] != 0, flags[1] != 0);
        let name = format!("CPU: {}", decode(text_at(bytes, NAME, 100)?));
        let unit = if fahrenheit { "°F" } else { "°C" };
        let new = |label: &str, unit, number| Found::new(CORE_TEMP, &name, label, unit, number);
        let mut found = Vec::new();
        let mut hottest = f64::MIN;
        for core in 0..cores * processors {
            let mut degrees = f32_at(bytes, TEMPERATURE + core * 4)?;
            if to_maximum {
                let maximum = u32_at(bytes, MAXIMUM + (core / cores).min(127) * 4)?;
                degrees = f64::from(maximum) - degrees;
            }
            hottest = hottest.max(degrees);
            found.push(new(
                &format!("Core {} temperature", core + 1),
                unit,
                degrees,
            ));
            let load = f64::from(u32_at(bytes, LOAD + core * 4)?);
            found.push(new(&format!("Core {} load", core + 1), "%", load));
        }
        found.insert(0, new("Hottest core", unit, hottest));
        if let Some(speed) = f32_at(bytes, SPEED).filter(|speed| *speed > 0.0) {
            found.push(new("Speed", "MHz", speed));
        }
        if u32_at(bytes, VERSION).is_some_and(|version| version >= 2) && flags[3] != 0 {
            if let Some(power) = f32_at(bytes, POWER) {
                found.push(new("Power", "W", power));
            }
        }
        Some(found)
    }
}

pub mod aida64 {
    use super::*;

    /// The shared memory `AIDA64_SensorValues`: tags without an outer one.
    pub fn parse(text: &str) -> Vec<Found> {
        let mut found = Vec::new();
        for (kind, unit) in [
            ("temp", "°C"),
            ("fan", "RPM"),
            ("duty", "%"),
            ("volt", "V"),
            ("curr", "A"),
            ("pwr", "W"),
            ("sys", ""),
        ] {
            let (open, close) = (format!("<{kind}>"), format!("</{kind}>"));
            for part in text.split(&open).skip(1) {
                let part = part.split(&close).next().unwrap_or_default();
                let (Some(id), Some(label), Some(value)) =
                    (tag(part, "id"), tag(part, "label"), tag(part, "value"))
                else {
                    continue;
                };
                // Also dates and names, which aren't numbers.
                let Some(number) = parse_number(value) else {
                    continue;
                };
                let unit = match (kind, id) {
                    ("sys", id) if id.ends_with("CLK") => "MHz",
                    ("sys", id) if id.ends_with("UTI") => "%",
                    _ => unit,
                };
                // The first letter says what is measured.
                let device = id.get(1..).unwrap_or_default();
                let sensor = ["CPU", "GPU"].into_iter().find(|d| device.starts_with(d));
                let label = label.replace("&amp;", "&");
                found.push(Found::new(
                    AIDA64,
                    sensor.unwrap_or_default(),
                    &label,
                    unit,
                    number,
                ));
            }
        }
        found
    }

    fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
        let start = text.split_once(&format!("<{name}>"))?.1;
        Some(start.split_once(&format!("</{name}>"))?.0)
    }
}

pub mod afterburner {
    use super::*;

    const SIGNATURE: u32 = 0x4D41_484D;
    const NAME: usize = 260;
    const VALUE: usize = 5 * NAME;
    const CARD: usize = VALUE + 16;
    const DEVICE: usize = 2 * NAME;

    /// The shared memory `MAHMSharedMemory`, with the time of its last update
    /// in seconds since 1970.
    pub fn parse(bytes: &[u8], decode: impl Fn(&[u8]) -> String) -> Option<(i64, Vec<Found>)> {
        if u32_at(bytes, 0)? != SIGNATURE || u32_at(bytes, 4)? >> 16 != 2 {
            return None;
        }
        let word = |at: usize| u32_at(bytes, at).map(|n| n as usize);
        let (header, count, size) = (word(8)?, word(12)?, word(16)?);
        let (cards, card_size) = (word(24)?, word(28)?);
        if count > 4096 || size < CARD + 8 || header < 32 {
            return None;
        }
        let entries = bytes.get(header..header.checked_add(count.checked_mul(size)?)?)?;
        let devices = header + count * size;
        let card_name = |index: usize| {
            let at = devices + index * card_size + DEVICE;
            (index < cards)
                .then(|| text_at(bytes, at, NAME).map(&decode))
                .flatten()
        };
        let mut found = Vec::new();
        for entry in entries.chunks_exact(size) {
            let Some(number) = f32_at(entry, VALUE) else {
                continue;
            };
            let label = decode(text_at(entry, 0, NAME)?);
            let unit = decode(text_at(entry, NAME, NAME)?);
            let of_card = label.starts_with("GPU") || label.starts_with("FB");
            let sensor = match u32_at(entry, CARD)? as usize {
                index if of_card => card_name(index).unwrap_or_default(),
                _ if label.starts_with("CPU") => "CPU".into(),
                _ => String::new(),
            };
            // The degree sign gets lost in some languages.
            let unit = match unit.as_str() {
                unit if unit.ends_with('C') && unit.chars().count() <= 3 => "°C",
                unit if unit.ends_with('F') && unit.chars().count() <= 3 => "°F",
                unit => unit,
            };
            found.push(Found::new(AFTERBURNER, &sensor, &label, unit, number));
        }
        Some((i64::from(u32_at(bytes, 20)?), found))
    }
}

pub mod rivatuner {
    use super::*;

    const SIGNATURE: u32 = 0x5254_5353;
    const NAME: usize = 260;
    /// Longer ago than this, a game doesn't draw any more.
    const RECENT_MS: u32 = 2000;

    /// A program that draws frames.
    #[derive(Clone, Debug, PartialEq)]
    pub struct App {
        pub process: u32,
        pub name: String,
        pub frames: f64,
    }

    /// The shared memory `RTSSSharedMemoryV2`. `now` is the system's tick
    /// count. The one that drew last comes first.
    pub fn parse(bytes: &[u8], now: u32, decode: impl Fn(&[u8]) -> String) -> Option<Vec<App>> {
        if u32_at(bytes, 0)? != SIGNATURE || u32_at(bytes, 4)? >> 16 != 2 {
            return None;
        }
        let word = |at: usize| u32_at(bytes, at).map(|n| n as usize);
        let (size, offset, count) = (word(8)?, word(12)?, word(16)?);
        if size < NAME + 24 || count > 1024 {
            return None;
        }
        let entries = bytes.get(offset..offset.checked_add(count.checked_mul(size)?)?)?;
        let mut apps = Vec::new();
        for entry in entries.chunks_exact(size) {
            let process = u32_at(entry, 0)?;
            let time = |index: usize| u32_at(entry, 8 + NAME + index * 4);
            let (from, to, frames) = (time(0)?, time(1)?, time(2)?);
            // Both wrap around after 49 days.
            let (taken, age) = (to.wrapping_sub(from), now.wrapping_sub(to));
            if process == 0 || frames == 0 || !(1..=60_000).contains(&taken) || age > RECENT_MS {
                continue;
            }
            let path = decode(text_at(entry, 4, NAME)?);
            let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
            let app = App {
                process,
                name: name.into(),
                frames: 1000.0 * f64::from(frames) / f64::from(taken),
            };
            apps.push((age, app));
        }
        apps.sort_by_key(|(age, _)| *age);
        Some(apps.into_iter().map(|(_, app)| app).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hwinfo::Choice;

    fn decode(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }

    fn put(bytes: &mut [u8], at: usize, data: &[u8]) {
        bytes[at..at + data.len()].copy_from_slice(data);
    }

    fn temperatures(found: &[Found], adapter: &str) -> (Option<f64>, Option<f64>) {
        let mut picker = Picker::new(Choice {
            cpu_filter: "",
            gpu_filter: "",
            adapter: Some(adapter),
        });
        offer(found, &mut picker);
        picker.finish()
    }

    #[test]
    fn reads_values_written_with_a_unit() {
        let read = |value: &str| {
            let found = Found::read(LIBRE, "CPU", "Package", value)?;
            Some((found.number, found.unit, found.kind))
        };
        let degrees = (46.9, "°C".into(), Kind::Temperature);
        assert_eq!(read("46.9 °C"), Some(degrees.clone()));
        assert_eq!(read("46,9 °C"), Some(degrees));
        assert_eq!(read("-3 RPM"), Some((-3.0, "RPM".into(), Kind::Fan)));
        assert_eq!(read("-"), None);
    }

    #[test]
    fn finds_hot_spots_fans_and_power() {
        let new = |sensor, label, unit, number| Found::new(LIBRE, sensor, label, unit, number);
        let found = [
            new("Intel Core i9", "CPU Package", "W", 30.0),
            new("NVIDIA GeForce RTX 5070", "GPU Hot Spot", "°C", 71.0),
            new("AMD Radeon RX 7800", "GPU Hot Spot", "°C", 82.0),
            new("AMD Radeon RX 7800", "GPU Package", "W", 210.0),
            new("Nuvoton", "Fan #1", "RPM", 0.0),
            new("Nuvoton", "Fan #2", "RPM", 900.0),
        ];
        let hot = |card| hot_spot(&found, card).map(|f| f.number);
        assert_eq!(hot("AMD Radeon RX 7800"), Some(82.0));
        assert_eq!(hot(""), Some(71.0));
        assert_eq!(hot("Intel UHD Graphics"), None);
        assert_eq!(usual_fan(&found).unwrap().number, 900.0);
        let watts = card_power(&found, "AMD Radeon RX 7800");
        assert_eq!(watts.unwrap().number, 210.0);
        assert_eq!(processor_power(&found).unwrap().number, 30.0);
    }

    #[test]
    fn reads_core_temp() {
        let mut bytes = vec![0; 0x1000];
        for (core, (load, below)) in [(10_u32, 52.0_f32), (80, 21.0)].iter().enumerate() {
            put(&mut bytes, core * 4, &load.to_le_bytes());
            put(&mut bytes, 1544 + core * 4, &below.to_le_bytes());
        }
        put(&mut bytes, 1024, &100_u32.to_le_bytes());
        put(&mut bytes, 1536, &2_u32.to_le_bytes());
        put(&mut bytes, 1540, &1_u32.to_le_bytes());
        put(&mut bytes, 1544 + 1024 + 4, &4350.5_f32.to_le_bytes());
        put(&mut bytes, 1544 + 1024 + 16, b"Intel Core i7");
        // Degrees below the maximum, with power, as structure version 2.
        put(&mut bytes, 2684, &[0, 1, 0, 1]);
        put(&mut bytes, 2688, &2_u32.to_le_bytes());
        put(&mut bytes, 2692 + 512, &33.5_f32.to_le_bytes());
        let found = core_temp::parse(&bytes, decode);
        assert_eq!(found[0].label, "Hottest core");
        assert_eq!(found[0].number, 79.0);
        assert_eq!(found[1].number, 48.0);
        let number = |label: &str| found.iter().find(|f| f.label == label).unwrap().number;
        assert_eq!(number("Speed"), 4350.5);
        assert_eq!(number("Power"), 33.5);
        assert_eq!(temperatures(&found, ""), (Some(79.0), None));
        assert_eq!(
            found[0].id(),
            "Core Temp / CPU: Intel Core i7 / Hottest core (°C)"
        );
        assert!(core_temp::parse(&bytes[..100], decode).is_empty());
        assert!(core_temp::parse(&[], decode).is_empty());
    }

    #[test]
    fn reads_aida64() {
        let text = "<sys><id>SDATE</id><label>Date</label><value>January</value></sys>\
            <sys><id>SCPUCLK</id><label>CPU Clock</label><value>3600</value></sys>\
            <temp><id>TCPU</id><label>CPU</label><value>45</value></temp>\
            <temp><id>TCPUPKG</id><label>CPU Package</label><value>51</value></temp>\
            <temp><id>TGPU1DIO</id><label>GPU Diode</label><value>40</value></temp>\
            <volt><id>VCPU</id><label>CPU Core</label><value>1.236</value></volt>\
            <pwr><id>PCPUPKG</id><label>CPU Package</label><value>15.25</value></pwr>";
        let found = aida64::parse(text);
        assert_eq!(found.len(), 6);
        assert_eq!(
            temperatures(&found, "NVIDIA GeForce RTX 5070"),
            (Some(51.0), None)
        );
        let volts = pick(&found, "AIDA64 / CPU / CPU Core (V)", None).unwrap();
        assert_eq!((volts.kind, volts.number), (Kind::Other, 1.236));
        let clock = pick(&found, "clock", None).unwrap();
        assert_eq!((clock.kind, clock.number), (Kind::Frequency, 3600.0));
        assert!(aida64::parse("<temp><id>TCPU").is_empty());
    }

    #[test]
    fn reads_afterburner() {
        const SIZE: usize = 1324;
        let entries: [(&str, &str, f32, u32); 4] = [
            ("GPU temperature", "\u{fffd}C", 61.0, 0),
            ("CPU temperature", "°C", 72.0, u32::MAX),
            ("Framerate", "FPS", f32::MAX, u32::MAX),
            ("RAM usage", "MB", 9000.0, u32::MAX),
        ];
        let mut bytes = vec![0; 32 + SIZE * entries.len() + 1304];
        let header = [0x4D41_484D, 0x20000, 32, 4, SIZE as u32, 77, 1, 1304_u32];
        for (index, word) in header.iter().enumerate() {
            put(&mut bytes, index * 4, &word.to_le_bytes());
        }
        for (index, (name, unit, value, card)) in entries.iter().enumerate() {
            let at = 32 + index * SIZE;
            put(&mut bytes, at, name.as_bytes());
            put(&mut bytes, at + 260, unit.as_bytes());
            put(&mut bytes, at + 1300, &value.to_le_bytes());
            put(&mut bytes, at + 1316, &card.to_le_bytes());
        }
        put(&mut bytes, 32 + 4 * SIZE + 520, b"NVIDIA GeForce RTX 5070");
        let (time, found) = afterburner::parse(&bytes, decode).unwrap();
        assert_eq!((time, found.len()), (77, 3));
        let both = temperatures(&found, "NVIDIA GeForce RTX 5070");
        assert_eq!(both, (Some(72.0), Some(61.0)));
        assert_eq!(found[2].unit, "MB");
        assert!(afterburner::parse(&bytes[..400], decode).is_none());
        // Marked for removal.
        put(&mut bytes, 0, &0xDEAD_u32.to_le_bytes());
        assert!(afterburner::parse(&bytes, decode).is_none());
    }

    #[test]
    fn reads_frames_from_rivatuner() {
        const SIZE: usize = 300;
        let mut bytes = vec![0; 64 + SIZE * 3];
        let header = [0x5254_5353, 0x20015, SIZE as u32, 64, 3];
        for (index, word) in header.iter().enumerate() {
            put(&mut bytes, index * 4, &word.to_le_bytes());
        }
        // One that stopped, one that draws, and one that drew a moment ago.
        for (index, (process, name, to)) in [
            (5_u32, "C:\\old.exe", 100_u32),
            (6, "C:\\Games\\game.exe", 9900),
            (7, "video.exe", 9000),
        ]
        .iter()
        .enumerate()
        {
            let at = 64 + index * SIZE;
            put(&mut bytes, at, &process.to_le_bytes());
            put(&mut bytes, at + 4, name.as_bytes());
            for (word, number) in [to.wrapping_sub(500), *to, 72].iter().enumerate() {
                put(&mut bytes, at + 268 + word * 4, &number.to_le_bytes());
            }
        }
        let apps = rivatuner::parse(&bytes, 10_000, decode).unwrap();
        let names: Vec<&str> = apps.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, ["game.exe", "video.exe"]);
        assert_eq!(apps[0].frames, 144.0);
        assert!(rivatuner::parse(&bytes[..200], 10_000, decode).is_none());
    }

    #[test]
    fn finds_a_sensor_by_name_or_by_words() {
        let found = [
            Found::new(HWINFO, "CPU [#0]: Intel", "CPU Package", "W", 30.0),
            Found::new(HWINFO, "CPU [#0]: Intel", "CPU Package", "°F", 122.0),
        ];
        assert_eq!(found[1].number, 50.0);
        for f in &found {
            assert_eq!(pick(&found, &f.id(), None), Some(f));
        }
        assert_eq!(pick(&found, "package °c", None), Some(&found[1]));
        assert_eq!(
            pick(&found, "package", Some(Kind::Temperature)),
            Some(&found[1])
        );
        assert!(pick(&found, "", None).is_none());
        assert!(pick(&found, "ram", None).is_none());
    }
}
