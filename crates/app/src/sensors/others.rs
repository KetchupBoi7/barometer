//! The sensors of other programs that happen to run: HWiNFO,
//! LibreHardwareMonitor, Core Temp, AIDA64 and MSI Afterburner.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Data::Json::JsonObject;

use barometer_core::explain::Missing;
use barometer_core::hwinfo::{Choice, Heartbeat, Picker};
use barometer_core::metrics::TemperatureProvider;
use barometer_core::programs::{self, Found, AFTERBURNER, AIDA64, CORE_TEMP, HWINFO, LIBRE};

use super::hwinfo::HwInfo;
use super::jobs::Job;
use super::shared::{self, decode, unix_time};
use super::{apps, Temperatures};
use crate::{http, json};

/// Each way to get at them, the best ones first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    HwInfoMemory,
    HwInfoRegistry,
    Libre,
    CoreTemp,
    Aida64,
    Afterburner,
}

impl Origin {
    pub const ALL: [Self; 6] = [
        Self::HwInfoMemory,
        Self::HwInfoRegistry,
        Self::Libre,
        Self::CoreTemp,
        Self::Aida64,
        Self::Afterburner,
    ];

    pub fn provider(self) -> TemperatureProvider {
        match self {
            Self::HwInfoMemory => TemperatureProvider::HwInfoSharedMemory,
            Self::HwInfoRegistry => TemperatureProvider::HwInfoGadgetRegistry,
            Self::Libre => TemperatureProvider::LibreHardwareMonitor,
            Self::CoreTemp => TemperatureProvider::CoreTemp,
            Self::Aida64 => TemperatureProvider::Aida64,
            Self::Afterburner => TemperatureProvider::Afterburner,
        }
    }

    pub fn program(self) -> &'static str {
        match self {
            Self::HwInfoMemory | Self::HwInfoRegistry => HWINFO,
            Self::Libre => LIBRE,
            Self::CoreTemp => CORE_TEMP,
            Self::Aida64 => AIDA64,
            Self::Afterburner => AFTERBURNER,
        }
    }
}

/// How the files of these programs are called.
const FILES: [(&str, &str); 6] = [
    ("HWiNFO", HWINFO),
    ("LibreHardwareMonitor", LIBRE),
    ("OpenHardwareMonitor", LIBRE),
    ("Core Temp", CORE_TEMP),
    ("AIDA64", AIDA64),
    ("MSIAfterburner", AFTERBURNER),
];

const LOOK_AGAIN: Duration = Duration::from_secs(10);
const LIBRE_EVERY: Duration = Duration::from_secs(1);
/// LibreHardwareMonitor's own web server, unless someone changed the port.
const LIBRE_URL: &str = "http://localhost:8085/data.json";

#[derive(Default)]
pub struct Others {
    hwinfo: HwInfo,
    afterburner: Heartbeat,
    libre: Option<Job<Vec<Found>>>,
    running: Option<(Instant, Vec<&'static str>)>,
    /// What was read for this sample already.
    lists: BTreeMap<Origin, Vec<Found>>,
    now: Option<Instant>,
}

impl Others {
    /// Forgets the last sample.
    pub fn begin(&mut self, now: Instant) {
        self.lists.clear();
        self.now = Some(now);
    }

    pub fn list(&mut self, origin: Origin) -> &[Found] {
        let now = self.now.unwrap_or_else(Instant::now);
        if !self.lists.contains_key(&origin) {
            let list = self.read(origin, now);
            self.lists.insert(origin, list);
        }
        &self.lists[&origin]
    }

    /// Everything from every program. HWiNFO's two ways hold the same.
    pub fn all(&mut self) -> Vec<Found> {
        let mut all = Vec::new();
        for origin in Origin::ALL {
            if origin != Origin::HwInfoRegistry || all.is_empty() {
                all.extend_from_slice(self.list(origin));
            }
        }
        all
    }

    pub fn temperatures(&mut self, origin: Origin, choice: Choice) -> Temperatures {
        let mut picker = Picker::new(choice);
        programs::offer(self.list(origin), &mut picker);
        picker.finish()
    }

    fn read(&mut self, origin: Origin, now: Instant) -> Vec<Found> {
        match origin {
            Origin::HwInfoMemory => self.hwinfo.read_memory(now),
            Origin::HwInfoRegistry => self.hwinfo.read_registry(now),
            Origin::Libre => {
                if !self.runs(LIBRE, now) {
                    self.libre = None;
                    return Vec::new();
                }
                let job = self.libre.get_or_insert_with(|| Job::new(read_libre));
                job.get(LIBRE_EVERY, now).unwrap_or_default()
            }
            Origin::CoreTemp => {
                let names = (w!("CoreTempMappingObjectEx"), w!("CoreTempMutexObject"));
                let bytes = shared::copy(names.0, Some(names.1)).unwrap_or_default();
                programs::core_temp::parse(&bytes, decode)
            }
            Origin::Aida64 => read_aida64(),
            Origin::Afterburner => self.read_afterburner(now).unwrap_or_default(),
        }
    }

    fn read_afterburner(&mut self, now: Instant) -> Option<Vec<Found>> {
        // It may poll only once a minute.
        const GRACE: Duration = Duration::from_secs(65);
        let bytes = shared::copy(w!("MAHMSharedMemory"), None)?;
        let (time, found) = programs::afterburner::parse(&bytes, decode)?;
        let fresh = self.afterburner.is_fresh(time, unix_time(), 1, GRACE, now);
        fresh.then_some(found)
    }

    /// The programs that are running, whether they share something or not.
    fn running(&mut self, now: Instant) -> &[&'static str] {
        if self.running.as_ref().is_none_or(|(next, _)| now >= *next) {
            let files = apps::running(&FILES.map(|(file, _)| file));
            let programs = FILES
                .iter()
                .filter(|(file, _)| files.contains(file))
                .map(|(_, program)| *program)
                .collect();
            self.running = Some((now + LOOK_AGAIN, programs));
        }
        self.running.as_ref().map_or(&[], |(_, list)| list)
    }

    pub fn runs(&mut self, program: &str, now: Instant) -> bool {
        self.running(now).contains(&program)
    }

    /// Why none of these had what was asked for. `filter` is the sensor that
    /// the user chose, if any.
    pub fn why(&mut self, origins: &[Origin], filter: &str, now: Instant) -> Option<Missing> {
        let shares = origins.iter().any(|origin| !self.list(*origin).is_empty());
        if shares {
            return (!filter.is_empty()).then(|| Missing::NoSensor(filter.into()));
        }
        let silent = origins
            .iter()
            .map(|origin| origin.program())
            .find(|program| self.runs(program, now))?;
        // Its web server answers a moment later than the rest.
        let waits = silent == LIBRE && self.libre.as_ref().is_some_and(|job| !job.has_answered());
        Some(if waits {
            Missing::Waiting
        } else {
            Missing::SharesNothing(silent)
        })
    }
}

/// The names of these programs that are running.
pub fn running() -> Vec<String> {
    let names = FILES.map(|(file, _)| file);
    let running = apps::running(&names);
    let programs = FILES.iter().filter(|(file, _)| running.contains(file));
    let mut programs: Vec<String> = programs.map(|(_, name)| (*name).to_owned()).collect();
    programs.dedup();
    programs
}

fn read_aida64() -> Vec<Found> {
    let bytes = shared::copy(w!("AIDA64_SensorValues"), None).unwrap_or_default();
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    programs::aida64::parse(&decode(&bytes[..end]))
}

fn read_libre() -> Vec<Found> {
    let answer = http::fetch_near(LIBRE_URL).and_then(|body| json::object(&body));
    let mut found = Vec::new();
    if let Some(root) = answer {
        walk(&root, &mut Vec::new(), &mut found);
    }
    found
}

/// Sensors are inside a group such as "Temperatures", which is inside a device.
fn walk(node: &JsonObject, above: &mut Vec<String>, found: &mut Vec<Found>) {
    const DEEPEST: usize = 8;
    let name = json::text(node, "Text").unwrap_or_default();
    let children = json::list(node, "Children");
    let children = children
        .map(|list| json::objects(&list))
        .unwrap_or_default();
    if children.is_empty() {
        let value = json::text(node, "Value").unwrap_or_default();
        if let Some(device) = above.len().checked_sub(2).map(|index| &above[index]) {
            found.extend(Found::read(LIBRE, device, &name, &value));
        }
    } else if above.len() < DEEPEST {
        above.push(name);
        for child in children {
            walk(&child, above, found);
        }
        above.pop();
    }
}

/// For the settings: every sensor there is to choose from. Can take a while.
pub fn every_sensor() -> Vec<Found> {
    let mut others = Others::default();
    others.begin(Instant::now());
    let mut all = Vec::new();
    for origin in Origin::ALL {
        let list = match origin {
            Origin::Libre if others.runs(LIBRE, Instant::now()) => read_libre(),
            Origin::Libre => Vec::new(),
            Origin::HwInfoRegistry if !all.is_empty() => Vec::new(),
            _ => others.list(origin).to_vec(),
        };
        all.extend(list);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use barometer_core::reading::Kind;

    #[test]
    fn reads_the_tree_of_libre_hardware_monitor() {
        let text = r#"{"id":0,"Text":"Sensor","Children":[{"id":1,"Text":"MY-PC","Children":[
            {"id":2,"Text":"Intel Core i9-14900HX","Children":[
                {"id":3,"Text":"Temperatures","Children":[
                    {"id":4,"Text":"CPU Package","Children":[],"Min":"40.0 °C",
                     "Value":"61,5 °C","Max":"90.0 °C","SensorId":"/intelcpu/0/temperature/0"},
                    {"id":5,"Text":"Core Max","Children":[],"Value":"-"}]}]},
            {"id":6,"Text":"NVIDIA GeForce RTX 5070 Laptop GPU","Children":[
                {"id":7,"Text":"Temperatures","Children":[
                    {"id":8,"Text":"GPU Core","Children":[],"Value":"44.0 °C"},
                    {"id":9,"Text":"GPU Hot Spot","Children":[],"Value":"52.0 °C"}]}]}
        ]}]}"#;
        let mut found = Vec::new();
        let root = json::object(text.as_bytes()).unwrap();
        walk(&root, &mut Vec::new(), &mut found);
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].sensor, "Intel Core i9-14900HX");
        assert_eq!((found[0].kind, found[0].number), (Kind::Temperature, 61.5));
        let mut picker = Picker::new(Choice {
            cpu_filter: "",
            gpu_filter: "",
            adapter: Some("NVIDIA GeForce RTX 5070 Laptop GPU"),
        });
        programs::offer(&found, &mut picker);
        assert_eq!(picker.finish(), (Some(61.5), Some(44.0)));
    }

    #[test]
    fn asks_nobody_who_is_not_there() {
        // Whatever runs here, this must not fail or take long.
        let mut others = Others::default();
        let now = Instant::now();
        others.begin(now);
        let all = others.all();
        if all.is_empty() {
            let why = others.why(&Origin::ALL, "", now);
            assert!(!matches!(why, Some(Missing::NoSensor(_))));
        }
    }
}
