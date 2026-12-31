//! Picks the right CPU and GPU temperature out of HWiNFO's sensor list.

use std::time::{Duration, Instant};

use crate::programs::{Found, HWINFO};

/// Which HWiNFO readings to use. Empty filters choose automatically.
#[derive(Clone, Copy, Debug)]
pub struct Choice<'a> {
    pub cpu_filter: &'a str,
    pub gpu_filter: &'a str,
    /// The selected graphics card. `Some("")` accepts any card; `None` means it
    /// couldn't be identified, so guessing might pick the wrong one.
    pub adapter: Option<&'a str>,
}

/// Higher is better; `None` means the reading isn't a CPU temperature.
pub fn cpu_score(sensor: &str, label: &str, filter: &str) -> Option<i32> {
    let sensor = sensor.to_lowercase();
    let label = label.to_lowercase();
    if !filter.is_empty() {
        return matches_filter(&sensor, &label, filter);
    }
    let has = |text: &str, words: &[&str]| words.iter().any(|word| text.contains(word));
    let is_gpu = has(&sensor, &["gpu", "nvidia", "radeon"]);
    let is_cpu = has(
        &sensor,
        &["cpu", "processor", "ryzen", "threadripper", "epyc", "xeon"],
    ) || (sensor.contains("intel") && sensor.contains("core") && !is_gpu);
    if !is_cpu || has(&sensor, &["pch", "chipset"]) {
        return None;
    }
    if has(
        &label,
        &["vrm", "ccd", "iod", "soc", "l3 cache", "distance to"],
    ) {
        return None;
    }
    let ranked = [
        ("tctl/tdie", 1000),
        ("cpu die (average)", 950),
        ("cpu package", 900),
        ("package temperature", 850),
        ("cpu temperature", 800),
        ("hottest core", 750),
        ("core temperatures", 700),
        ("temperature", 400),
    ];
    // Labels can be translated, so any temperature on a CPU sensor still counts.
    Some(
        ranked
            .iter()
            .find(|(name, _)| label.contains(name))
            .map_or(100, |(_, score)| *score),
    )
}

/// Higher is better; `None` means the reading isn't this card's temperature.
pub fn gpu_score(sensor: &str, label: &str, filter: &str, adapter: Option<&str>) -> Option<i32> {
    let lower = sensor.to_lowercase();
    let label = label.to_lowercase();
    if !filter.is_empty() {
        return matches_filter(&lower, &label, filter);
    }
    let adapter_score = adapter_score(sensor, adapter?)?;
    if !["gpu", "nvidia", "radeon"]
        .iter()
        .any(|w| lower.contains(w))
    {
        return None;
    }
    if ["hot spot", "hotspot", "memory", "vram"]
        .iter()
        .any(|w| label.contains(w))
    {
        return None;
    }
    Some(
        adapter_score
            + if label == "gpu temperature" {
                1000
            } else if label.contains("gpu temperature") {
                950
            } else if label.contains("gpu core") {
                900
            } else if label.contains("temperature") {
                500
            } else if label.contains("gpu") {
                // Short translated labels are the main reading; longer ones
                // tend to be hot spot or memory.
                400 - label.encode_utf16().count().min(200) as i32
            } else {
                100
            },
    )
}

fn matches_filter(sensor: &str, label: &str, filter: &str) -> Option<i32> {
    format!("{sensor} {label}")
        .contains(&filter.to_lowercase())
        .then_some(10_000)
}

/// Lower case words, without punctuation or trademark markers.
fn identity(value: &str) -> Vec<String> {
    value
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty() && *word != "r" && *word != "tm")
        .map(str::to_owned)
        .collect()
}

pub(crate) fn adapter_score(sensor: &str, adapter: &str) -> Option<i32> {
    let adapter = identity(adapter);
    if adapter.is_empty() {
        return Some(0);
    }
    let sensor = identity(sensor);
    if sensor.join(" ").contains(&adapter.join(" ")) {
        return Some(5000);
    }
    let generic = ["graphics", "radeon", "geforce", "nvidia", "intel"];
    let (mut numeric, mut distinctive) = (0, 0);
    for word in adapter.iter().filter(|word| sensor.contains(word)) {
        if word.chars().any(|c| c.is_ascii_digit()) {
            numeric += 1;
        } else if word.chars().count() >= 4 && !generic.contains(&word.as_str()) {
            distinctive += 1;
        }
    }
    if numeric > 0 {
        Some(4000 + numeric * 100 + distinctive * 10)
    } else if distinctive >= 2 {
        Some(3000 + distinctive * 10)
    } else {
        None
    }
}

/// Converts to Celsius using a unit such as `°C`, `F` or a formatted `41.5 °C`.
pub fn to_celsius(value: f64, unit: &str) -> Option<f64> {
    let unit: String = unit
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    // Lower-casing keeps the single-character degree signs as they are.
    let celsius = unit.contains("°c") || unit.contains('℃') || unit == "c" || unit == "celsius";
    let fahrenheit =
        unit.contains("°f") || unit.contains('℉') || unit == "f" || unit == "fahrenheit";
    if celsius == fahrenheit {
        return None;
    }
    let value = if fahrenheit {
        (value - 32.0) * 5.0 / 9.0
    } else {
        value
    };
    (-50.0..=200.0).contains(&value).then_some(value)
}

/// Reads the unit letter from raw bytes: the degree sign's encoding varies.
pub fn raw_unit(unit: &[u8]) -> Option<&'static str> {
    let mut found = None;
    for byte in unit.iter().take_while(|b| **b != 0) {
        let letter = match byte.to_ascii_uppercase() {
            b'C' => "C",
            b'F' => "F",
            _ => continue,
        };
        if found.is_some_and(|before| before != letter) {
            return None;
        }
        found = Some(letter);
    }
    found
}

/// Parses the leading number of `41,5` or ` +41.5 °C`.
pub fn parse_number(text: &str) -> Option<f64> {
    let text = text.trim_start().replace(',', ".");
    let text = text.strip_prefix('+').unwrap_or(&text);
    let mut end = 0;
    let mut seen_dot = false;
    for (index, c) in text.char_indices() {
        match c {
            '-' if index == 0 => {}
            '0'..='9' => {}
            '.' if !seen_dot => seen_dot = true,
            _ => break,
        }
        end = index + 1;
    }
    text[..end].parse().ok().filter(|v: &f64| v.is_finite())
}

/// How long shared memory may go without an update, from its polling period.
pub fn poll_grace_ms(revision: u32, polling_period_ms: u32) -> i64 {
    let period = if revision >= 1 && polling_period_ms > 0 {
        polling_period_ms
    } else {
        2000
    };
    (i64::from(period) * 3 + 2000).max(5000)
}

/// Keeps the best CPU and GPU temperature seen so far.
pub struct Picker<'a> {
    choice: Choice<'a>,
    cpu: Option<(i32, f64)>,
    gpu: Option<(i32, f64)>,
}

impl<'a> Picker<'a> {
    pub fn new(choice: Choice<'a>) -> Self {
        Self {
            choice,
            cpu: None,
            gpu: None,
        }
    }

    pub fn offer(&mut self, sensor: &str, label: &str, celsius: f64) {
        let keep = |best: &mut Option<(i32, f64)>, score: Option<i32>| {
            if let Some(score) = score {
                // The first of two equal readings wins.
                if best.is_none_or(|(before, _)| score > before) {
                    *best = Some((score, celsius));
                }
            }
        };
        let choice = self.choice;
        keep(&mut self.cpu, cpu_score(sensor, label, choice.cpu_filter));
        keep(
            &mut self.gpu,
            gpu_score(sensor, label, choice.gpu_filter, choice.adapter),
        );
    }

    /// The chosen CPU and GPU temperatures.
    pub fn finish(self) -> (Option<f64>, Option<f64>) {
        (self.cpu.map(|(_, v)| v), self.gpu.map(|(_, v)| v))
    }
}

/// Notices when a source stops updating, even if its clock looks recent.
#[derive(Clone, Copy, Debug, Default)]
pub struct Heartbeat {
    last: Option<(i64, Instant)>,
}

impl Heartbeat {
    /// `stamp` and `wall_now` share a unit, `per_second` of them per second.
    pub fn is_fresh(
        &mut self,
        stamp: i64,
        wall_now: i64,
        per_second: i64,
        grace: Duration,
        now: Instant,
    ) -> bool {
        let grace_units = (grace.as_millis() as i64 * per_second + 999) / 1000;
        if stamp <= 0 || stamp > wall_now + 2 * per_second || stamp < wall_now - grace_units {
            return false;
        }
        match self.last {
            Some((last, since)) if last == stamp => now.saturating_duration_since(since) <= grace,
            _ => {
                self.last = Some((stamp, now));
                true
            }
        }
    }
}

const SIGNATURE: u32 = 0x5369_5748;
const HEADER_SIZE: usize = 48;
const SENSOR_SIZE: usize = 264;
const READING_SIZE: usize = 292;
const TEMPERATURE: u32 = 1;

/// A copy of HWiNFO's shared memory, checked before use.
pub struct SharedMemory<'a> {
    bytes: &'a [u8],
    pub poll_time: i64,
    pub grace: Duration,
    sensors: Table,
    readings: Table,
}

#[derive(Clone, Copy)]
struct Table {
    offset: usize,
    stride: usize,
    count: usize,
}

impl Table {
    fn read(bytes: &[u8], at: usize, minimum_stride: usize) -> Option<Self> {
        let table = Self {
            offset: u32_at(bytes, at)? as usize,
            stride: u32_at(bytes, at + 4)? as usize,
            count: u32_at(bytes, at + 8)? as usize,
        };
        let end = table
            .stride
            .checked_mul(table.count)?
            .checked_add(table.offset)?;
        (table.stride >= minimum_stride && end <= bytes.len()).then_some(table)
    }

    fn row<'a>(&self, bytes: &'a [u8], index: usize) -> Option<&'a [u8]> {
        if index >= self.count {
            return None;
        }
        bytes
            .get(self.offset + index * self.stride..)?
            .get(..self.stride)
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn text_at(row: &[u8], at: usize, length: usize) -> &[u8] {
    let text = &row[at..at + length];
    let end = text.iter().position(|b| *b == 0).unwrap_or(length);
    &text[..end]
}

impl<'a> SharedMemory<'a> {
    /// `None` when the contents aren't a layout this code knows.
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() < HEADER_SIZE || u32_at(bytes, 0)? != SIGNATURE {
            return None;
        }
        let grace = poll_grace_ms(u32_at(bytes, 8)?, u32_at(bytes, 44)?);
        Some(Self {
            bytes,
            poll_time: i64::from_le_bytes(bytes[12..20].try_into().ok()?),
            grace: Duration::from_millis(grace as u64),
            sensors: Table::read(bytes, 20, SENSOR_SIZE)?,
            readings: Table::read(bytes, 32, READING_SIZE)?,
        })
    }

    /// Calls `each` with every reading: whether it is a temperature, the names
    /// of its sensor and of itself, its unit, and its value. The names are the
    /// original ones, so renaming a sensor in HWiNFO is harmless.
    fn each(&self, mut each: impl FnMut(bool, &[u8], &[u8], &[u8], f64)) {
        for index in 0..self.readings.count {
            let Some(row) = self.readings.row(self.bytes, index) else {
                return;
            };
            let sensor = u32_at(row, 4)
                .and_then(|sensor| self.sensors.row(self.bytes, sensor as usize))
                .map(|sensor| text_at(sensor, 8, 128));
            let value = row[284..292].try_into().map(f64::from_le_bytes);
            if let (Some(kind @ 1..), Some(sensor), Ok(value)) = (u32_at(row, 0), sensor, value) {
                let (label, unit) = (text_at(row, 12, 128), text_at(row, 268, 16));
                each(kind == TEMPERATURE, sensor, label, unit, value);
            }
        }
    }

    /// Offers every temperature to `picker`. `decode` turns names into text,
    /// because their encoding depends on the system.
    pub fn pick(&self, picker: &mut Picker, decode: impl Fn(&[u8]) -> String) {
        self.each(|temperature, sensor, label, unit, value| {
            let celsius = raw_unit(unit).and_then(|unit| to_celsius(value, unit));
            if let Some(celsius) = celsius.filter(|_| temperature) {
                picker.offer(&decode(sensor), &decode(label), celsius);
            }
        });
    }

    /// Everything HWiNFO shares.
    pub fn found(&self, decode: impl Fn(&[u8]) -> String) -> Vec<Found> {
        let mut found = Vec::new();
        self.each(|temperature, sensor, label, unit, value| {
            let text = decode(unit);
            let unit = match raw_unit(unit) {
                Some(unit) if temperature => unit,
                _ => &text,
            };
            if value.is_finite() {
                let (sensor, label) = (decode(sensor), decode(label));
                found.push(Found::new(HWINFO, &sensor, &label, unit, value));
            }
        });
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_the_package_or_die_reading() {
        let score = |sensor, label| cpu_score(sensor, label, "");
        let ryzen = "CPU [#0]: AMD Ryzen 9 5900X";
        let intel = "CPU [#0]: Intel Core i9-14900HX: DTS";
        assert_eq!(score(ryzen, "CPU (Tctl/Tdie)"), Some(1000));
        assert_eq!(score(intel, "CPU Package"), Some(900));
        assert!(score(intel, "Core Temperatures") < score(intel, "CPU Package"));
        assert_eq!(score(ryzen, "CPU CCD1 (Tdie)"), None);
        assert_eq!(score("Intel PCH", "PCH Temperature"), None);
        assert_eq!(score("GPU [#0]: NVIDIA GeForce", "GPU Temperature"), None);
        // A translated label is still usable, but ranks last.
        assert_eq!(score(intel, "Teplota jádra"), Some(100));
    }

    #[test]
    fn matches_only_the_selected_card() {
        let nvidia = "GPU [#1]: NVIDIA GeForce RTX 5070 Laptop";
        let card = Some("NVIDIA GeForce RTX 5070 Laptop GPU");
        let score = |sensor, label, card| gpu_score(sensor, label, "", card);
        assert!(score(nvidia, "GPU Temperature", card) > Some(4000));
        assert_eq!(
            score("GPU [#0]: Intel UHD Graphics", "GPU Temperature", card),
            None
        );
        assert_eq!(score(nvidia, "GPU Hot Spot Temperature", card), None);
        assert_eq!(score(nvidia, "GPU Memory Junction Temperature", card), None);
        assert_eq!(score(nvidia, "GPU Temperature", None), None);
        assert_eq!(score(nvidia, "GPU Temperature", Some("")), Some(1000));
        // Trademark markers don't matter.
        assert_eq!(
            score(
                "GPU [#0]: Intel UHD Graphics",
                "GPU Temperature",
                Some("Intel(R) UHD Graphics")
            ),
            Some(6000)
        );
    }

    #[test]
    fn filters_override_the_automatic_choice() {
        assert_eq!(
            cpu_score("Motherboard", "CPU Socket", "socket"),
            Some(10_000)
        );
        assert_eq!(cpu_score("CPU", "CPU Package", "socket"), None);
        assert_eq!(gpu_score("GPU", "Hot Spot", "HOT", None), Some(10_000));
    }

    #[test]
    fn converts_units() {
        assert_eq!(to_celsius(41.5, "°C"), Some(41.5));
        assert_eq!(to_celsius(212.0, "212.0 °F"), Some(100.0));
        assert_eq!(to_celsius(50.0, "℃"), Some(50.0));
        assert_eq!(to_celsius(1.2, "V"), None);
        assert_eq!(to_celsius(900.0, "C"), None);
        assert_eq!(to_celsius(f64::NAN, "C"), None);
        assert_eq!(raw_unit(b"\xB0C\0F"), Some("C"));
        assert_eq!(raw_unit(b"\xB0F\0\0"), Some("F"));
        assert_eq!(raw_unit(b"RPM\0"), None);
        assert_eq!(raw_unit(b"CF\0"), None);
    }

    #[test]
    fn parses_localised_numbers() {
        assert_eq!(parse_number("41,5"), Some(41.5));
        assert_eq!(parse_number("  +41.5 °C"), Some(41.5));
        assert_eq!(parse_number("-3"), Some(-3.0));
        assert_eq!(parse_number("1.234.5"), Some(1.234));
        assert_eq!(parse_number("N/A"), None);
        assert_eq!(parse_number(""), None);
        assert_eq!(parse_number("°"), None);
    }

    #[test]
    fn grace_is_three_polls_and_two_seconds() {
        assert_eq!(poll_grace_ms(1, 2000), 8000);
        assert_eq!(poll_grace_ms(1, 100), 5000);
        assert_eq!(poll_grace_ms(0, 9000), 8000);
    }

    /// Builds shared memory holding `(sensor, label, unit, value)` readings.
    fn shared_memory(readings: &[(&str, &str, &str, f64)]) -> Vec<u8> {
        let count = readings.len();
        let mut bytes = vec![0; HEADER_SIZE + count * (SENSOR_SIZE + READING_SIZE)];
        let mut put = |at: usize, value: &[u8]| bytes[at..at + value.len()].copy_from_slice(value);
        let readings_at = HEADER_SIZE + count * SENSOR_SIZE;
        for (at, value) in [
            (0, SIGNATURE),
            (4, 2),
            (8, 1),
            (20, HEADER_SIZE as u32),
            (24, SENSOR_SIZE as u32),
            (28, count as u32),
            (32, readings_at as u32),
            (36, READING_SIZE as u32),
            (40, count as u32),
            (44, 2000),
        ] {
            put(at, &value.to_le_bytes());
        }
        put(12, &1_700_000_000_i64.to_le_bytes());
        for (index, (sensor, label, unit, value)) in readings.iter().enumerate() {
            put(HEADER_SIZE + index * SENSOR_SIZE + 8, sensor.as_bytes());
            let row = readings_at + index * READING_SIZE;
            put(row, &TEMPERATURE.to_le_bytes());
            put(row + 4, &(index as u32).to_le_bytes());
            put(row + 12, label.as_bytes());
            put(row + 268, unit.as_bytes());
            put(row + 284, &value.to_le_bytes());
        }
        bytes
    }

    fn pick(bytes: &[u8]) -> (Option<f64>, Option<f64>) {
        let mut picker = Picker::new(Choice {
            cpu_filter: "",
            gpu_filter: "",
            adapter: Some("NVIDIA GeForce RTX 5070 Laptop GPU"),
        });
        SharedMemory::parse(bytes)
            .unwrap()
            .pick(&mut picker, |b| String::from_utf8_lossy(b).into_owned());
        picker.finish()
    }

    #[test]
    fn reads_shared_memory() {
        let bytes = shared_memory(&[
            ("GPU [#0]: Intel UHD Graphics", "GPU Temperature", "C", 40.0),
            (
                "CPU [#0]: Intel Core i9-14900HX",
                "Core Temperatures",
                "C",
                60.0,
            ),
            ("CPU [#0]: Intel Core i9-14900HX", "CPU Package", "F", 149.0),
            (
                "GPU [#1]: NVIDIA GeForce RTX 5070",
                "GPU Temperature",
                "C",
                45.5,
            ),
        ]);
        let memory = SharedMemory::parse(&bytes).unwrap();
        assert_eq!(memory.poll_time, 1_700_000_000);
        assert_eq!(memory.grace, Duration::from_secs(8));
        assert_eq!(pick(&bytes), (Some(65.0), Some(45.5)));
    }

    #[test]
    fn rejects_damaged_shared_memory() {
        let good = shared_memory(&[("CPU", "CPU Package", "C", 50.0)]);
        assert!(SharedMemory::parse(&good[..good.len() - 1]).is_none());
        assert!(SharedMemory::parse(&good[..20]).is_none());
        for (at, value) in [(0, 0), (24, 8), (28, u32::MAX), (32, u32::MAX), (40, 9999)] {
            let mut bad = good.clone();
            bad[at..at + 4].copy_from_slice(&u32::to_le_bytes(value));
            assert!(SharedMemory::parse(&bad).is_none(), "offset {at}");
        }
        // A reading that points at a missing sensor is skipped.
        let mut orphan = good.clone();
        let row = HEADER_SIZE + SENSOR_SIZE;
        orphan[row + 4] = 7;
        assert_eq!(pick(&orphan), (None, None));
    }

    #[test]
    fn heartbeat_expires_frozen_sources() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let grace = Duration::from_secs(8);
        let mut beat = Heartbeat::default();
        assert!(beat.is_fresh(1000, 1000, 1, grace, start));
        assert!(beat.is_fresh(1000, 1008, 1, grace, after(8)));
        // Too old by the clock, too old by elapsed time, and in the future.
        assert!(!beat.is_fresh(1000, 1009, 1, grace, after(8)));
        assert!(!beat.is_fresh(1000, 1001, 1, grace, after(9)));
        assert!(!beat.is_fresh(1010, 1001, 1, grace, after(9)));
        assert!(beat.is_fresh(1002, 1002, 1, grace, after(10)));
    }
}
