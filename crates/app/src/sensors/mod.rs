//! Collects every reading on one background thread.

mod adapter;
pub mod apps;
pub mod battery;
mod cpu;
pub mod disks;
mod driver;
mod fps;
mod gpu;
mod hwinfo;
mod jobs;
mod memory;
pub mod network;
mod online;
pub mod others;
pub mod pc;
mod pdh;
mod script;
mod shared;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

pub use adapter::names as graphics_cards;

use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use barometer_core::explain::Missing;
use barometer_core::hwinfo::Choice;
use barometer_core::metrics::{App, Snapshot, TemperatureProvider};
use barometer_core::notes::Notes;
use barometer_core::programs::{self, Found, HWINFO};
use barometer_core::reading::{Group, Kind, Reading, Slot, Value};
use barometer_core::settings::{Settings, TemperatureSource};

use crate::{clock, log, store};
use jobs::Job;
use online::Answer;
use others::Origin;

/// The processor's and the graphics card's.
type Temperatures = (Option<f64>, Option<f64>);

/// What has to be read, for all widgets together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Needs {
    pub settings: Settings,
    pub wanted: BTreeSet<Slot>,
    /// Someone looks at which apps are busy.
    pub apps: bool,
    /// Nobody can see anything.
    pub paused: bool,
}

impl Needs {
    pub fn new(settings: Settings) -> Self {
        Self {
            wanted: settings.wanted(),
            settings,
            ..Self::default()
        }
    }

    pub fn has(&self, reading: Reading) -> bool {
        self.of(reading).next().is_some()
    }

    pub fn of(&self, reading: Reading) -> impl Iterator<Item = &Slot> {
        self.wanted
            .iter()
            .filter(move |slot| slot.reading == reading)
    }
}

#[derive(Default)]
pub struct Sensors {
    cpu: cpu::Cpu,
    ram: memory::Ram,
    gpu: gpu::Gpu,
    selection: adapter::Selection,
    drivers: driver::Drivers,
    others: others::Others,
    network: network::Counters,
    disks: disks::Disks,
    pc: pc::Pc,
    apps: apps::Apps,
    jobs: BTreeMap<(Reading, String), Job<Answer>>,
    /// The settings file that the notes about graphics cards belong to.
    config: Option<PathBuf>,
    cards: Option<(Instant, Option<String>)>,
}

pub fn needs_thermal_zones(settings: &Settings) -> bool {
    matches!(
        settings.temperature_source,
        TemperatureSource::Auto | TemperatureSource::WindowsNative
    )
}

/// Which programs may be asked for temperatures.
fn origins(source: TemperatureSource) -> &'static [Origin] {
    use TemperatureSource::*;
    match source {
        Auto => &Origin::ALL,
        HwinfoAuto => &[Origin::HwInfoMemory, Origin::HwInfoRegistry],
        SharedMemory => &[Origin::HwInfoMemory],
        GadgetRegistry => &[Origin::HwInfoRegistry],
        LibreHardwareMonitor => &[Origin::Libre],
        CoreTemp => &[Origin::CoreTemp],
        Aida64 => &[Origin::Aida64],
        Afterburner => &[Origin::Afterburner],
        WindowsNative | Disabled => &[],
    }
}

impl Sensors {
    /// Takes the first readings. Rates only become available after the next.
    pub fn new(needs: &Needs, config: Option<PathBuf>) -> Self {
        let mut sensors = Self {
            config,
            ..Self::default()
        };
        sensors.prepare(needs);
        sensors
    }

    fn prepare(&mut self, needs: &Needs) {
        let now = Instant::now();
        self.cpu.prepare(needs, now);
        if needs_card(needs) {
            self.gpu.prime(now);
        }
    }

    /// Forgets what doesn't fit other settings.
    fn change(&mut self, old: &Settings, new: &Settings) {
        if old.gpu_adapter != new.gpu_adapter {
            self.selection = Default::default();
            self.gpu = Default::default();
        }
    }

    pub fn collect(&mut self, needs: &Needs) -> Snapshot {
        let now = Instant::now();
        let mut snapshot = Snapshot::empty(now);
        let mut steps = vec![("processor", Duration::ZERO)];
        let mut step = |name| steps.push((name, now.elapsed()));

        self.others.begin(now);
        self.cpu.read(&mut snapshot, needs, now);
        step("memory");
        self.ram.read(&mut snapshot, needs, now);
        step("network");
        self.network.read(&mut snapshot, needs, now);
        step("disks");
        self.disks.read(&mut snapshot, needs, now);
        step("battery");
        battery::read(&mut snapshot, needs);
        step("PC");
        self.pc.read(&mut snapshot, needs, now);
        step("apps");
        self.read_apps(&mut snapshot, needs, now);
        self.read_jobs(&mut snapshot, needs, now);
        step("graphics");
        if needs_card(needs) {
            self.gpu
                .read(&mut snapshot, needs, &mut self.selection, now);
        } else {
            self.gpu = Default::default();
        }
        step("temperatures");
        self.read_temperatures(&mut snapshot, needs, now);
        step("cards");
        self.read_cards(&mut snapshot, needs, now);
        self.look_for_lost_card(&mut snapshot, needs, now);
        step("others");
        self.read_others(&mut snapshot, needs, now);
        self.explain(&mut snapshot, needs, now);
        step("");
        if crate::journal::is_verbose() {
            let times = steps.windows(2).map(|pair| {
                let time = pair[1].1 - pair[0].1;
                format!("{} {:.1}", pair[0].0, time.as_secs_f64() * 1000.0)
            });
            log!("sample in ms: {}", times.collect::<Vec<_>>().join(", "));
        }
        snapshot
    }

    fn read_apps(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        const LISTED: usize = 8;
        let (cpu, memory) = (needs.has(Reading::TopApp), needs.has(Reading::TopMemoryApp));
        if !needs.apps && !cpu && !memory {
            self.apps = Default::default();
            return;
        }
        let ready = self.apps.has_baseline();
        let mut list = self.apps.read(now);
        let most = |list: &[App], what: fn(&App) -> f64| {
            let busiest = list.iter().max_by(|a, b| what(a).total_cmp(&what(b)));
            busiest.map(|app| (what(app), app.name.clone()))
        };
        if cpu {
            let value = most(&list, |app| app.cpu).filter(|_| ready);
            let value = value.map(|(percent, name)| Value::number(percent).named(name));
            let value = value.ok_or(Missing::Waiting);
            snapshot.more.insert(Reading::TopApp.into(), value);
        }
        if memory {
            let total = snapshot.ram.map(|ram| ram.total_gib);
            let value = most(&list, |app| app.memory)
                .zip(total)
                .map(|((used, name), total)| Value::number(used / total * 100.0).named(name));
            let value = value.ok_or(Missing::NotReported);
            snapshot.more.insert(Reading::TopMemoryApp.into(), value);
        }
        if needs.apps {
            // The ones at the top of either list.
            list.sort_by(|a, b| b.memory.total_cmp(&a.memory));
            let mut apps: Vec<App> = list.iter().take(LISTED).cloned().collect();
            list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
            for app in list.into_iter().take(LISTED) {
                if !apps.iter().any(|a| a.name == app.name) {
                    apps.push(app);
                }
            }
            snapshot.apps = apps;
        }
    }

    /// What takes a while, each on a thread of its own.
    fn read_jobs(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        let settings = &needs.settings;
        let mut kept = BTreeSet::new();
        for slot in &needs.wanted {
            let own = || slot.source.clone();
            let (input, seconds) = match slot.reading {
                Reading::Wifi => (String::new(), 5),
                Reading::Online => (String::new(), 5),
                Reading::DataUsed => (String::new(), 300),
                Reading::Ping if slot.source.is_empty() => (settings.ping_host.clone(), 5),
                Reading::Ping => (own(), 5),
                Reading::OtherPc => (own(), settings.update_interval.max(2)),
                Reading::Script => (own(), settings.script_seconds),
                Reading::Song => (String::new(), 2),
                Reading::DeviceBattery => (own(), 60),
                _ => continue,
            };
            let key = (slot.reading, input);
            let job = self.jobs.entry(key.clone()).or_insert_with(|| {
                let input = key.1.clone();
                match slot.reading {
                    Reading::Wifi => Job::new(online::wifi),
                    Reading::Online => Job::new(online::online),
                    Reading::DataUsed => Job::new(online::data_used),
                    Reading::Ping => Job::new(online::ping(input)),
                    Reading::OtherPc => Job::new(online::other_pc(&input)),
                    Reading::Song => Job::new(pc::song()),
                    Reading::DeviceBattery => Job::new(move || battery::device(&input)),
                    _ => Job::new(move || script::run(&input)),
                }
            });
            kept.insert(key);
            let every = Duration::from_secs(seconds.max(1) as u64);
            let value = job.get(every, now).unwrap_or(Err(Missing::Waiting));
            snapshot.more.insert(slot.clone(), value);
        }
        self.jobs.retain(|key, _| kept.contains(key));
    }

    fn read_temperatures(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        let settings = &needs.settings;
        let source = settings.temperature_source;
        let cpu = needs.has(Reading::CpuTemp);
        let gpu = needs.wanted.contains(&Reading::GpuTemp.into());
        if !cpu && !gpu {
            return;
        }
        if source == TemperatureSource::Disabled {
            for reading in [Reading::CpuTemp, Reading::GpuTemp] {
                snapshot
                    .more
                    .insert(reading.into(), Err(Missing::TurnedOff));
            }
            return;
        }
        let name = self.selection.name(settings, now);
        let choice = Choice {
            cpu_filter: &settings.cpu_temp_sensor,
            gpu_filter: &settings.gpu_temp_sensor,
            adapter: name.as_deref(),
        };
        let origins = origins(source);
        let windows = needs_thermal_zones(settings);
        let ask = |snapshot: &mut Snapshot, others: &mut others::Others, hwinfo: bool| {
            for origin in origins.iter().filter(|o| (o.program() == HWINFO) == hwinfo) {
                let complete =
                    (snapshot.cpu_temp.is_some() || !cpu) && (snapshot.gpu_temp.is_some() || !gpu);
                if !complete {
                    let found = others.temperatures(*origin, choice);
                    fill(snapshot, found, origin.provider());
                }
            }
        };

        // Windows knows better than most programs which card is which.
        ask(snapshot, &mut self.others, true);
        let mut card = Err(Missing::NoCard(settings.gpu_adapter.clone()));
        if windows && gpu && snapshot.gpu_temp.is_none() {
            card = match self.selection.get(settings, now) {
                Some(adapter) => {
                    let how = (is_detailed(needs), settings.wake_cards);
                    self.drivers.read(adapter, snapshot.gpu, how, now)
                }
                None => card,
            };
            let celsius = card.as_ref().ok().and_then(|card| card.temperature);
            fill(
                snapshot,
                (None, celsius),
                TemperatureProvider::WindowsD3dkmt,
            );
        }
        ask(snapshot, &mut self.others, false);
        if windows && cpu && snapshot.cpu_temp.is_none() {
            let celsius = self.cpu.thermal_zones(settings, now);
            fill(
                snapshot,
                (celsius, None),
                TemperatureProvider::WindowsThermalZones,
            );
        }

        let mut why = |filter: &str| {
            let program = origins.first().map(|origin| origin.program());
            self.others
                .why(origins, filter, now)
                .or_else(|| program.filter(|_| !windows).map(Missing::NeedsProgram))
        };
        if cpu && snapshot.cpu_temp.is_none() {
            let missing = why(&settings.cpu_temp_sensor).unwrap_or(Missing::NoCpuTemperature);
            snapshot.more.insert(Reading::CpuTemp.into(), Err(missing));
        }
        if gpu && snapshot.gpu_temp.is_none() {
            let missing = match card {
                Err(missing) if windows => missing,
                _ => why(&settings.gpu_temp_sensor).unwrap_or(Missing::NotReported),
            };
            snapshot.more.insert(Reading::GpuTemp.into(), Err(missing));
        }
    }

    /// Everything about graphics cards that only their drivers know.
    fn read_cards(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        let settings = &needs.settings;
        let how = (is_detailed(needs), settings.wake_cards);
        for reading in [
            Reading::GpuTemp,
            Reading::GpuSpeed,
            Reading::GpuPower,
            Reading::GpuFan,
        ] {
            for slot in needs.of(reading) {
                let usual = slot.source.is_empty();
                if usual && reading == Reading::GpuTemp {
                    continue;
                }
                let adapter = if usual {
                    self.selection.get(settings, now).cloned()
                } else {
                    self.selection.get(settings, now);
                    self.selection.other(&slot.source).cloned()
                };
                let Some(adapter) = adapter else {
                    let name = if usual {
                        &settings.gpu_adapter
                    } else {
                        &slot.source
                    };
                    let missing = Missing::NoCard(name.clone());
                    snapshot.more.insert(slot.clone(), Err(missing));
                    continue;
                };
                let busy = self.gpu.busy(&adapter);
                let card = self.drivers.read(&adapter, busy, how, now);
                let number = |number: Option<f64>| number.map(Value::number);
                let value = card.map(|card| match reading {
                    Reading::GpuTemp => number(card.temperature),
                    Reading::GpuSpeed => number(card.speed),
                    // The processor counts what the graphics inside it use.
                    Reading::GpuPower if adapter.looks_integrated() => {
                        number(card.power.or_else(|| self.cpu.meter("_pp1", now)))
                    }
                    Reading::GpuPower => number(card.power),
                    _ => number(card.fan)
                        .or_else(|| number(card.fan_share).map(|v| v.of(Kind::Percent))),
                });
                let value = match value {
                    Ok(None) if reading == Reading::GpuPower => {
                        let all = self.others.all();
                        let found = programs::card_power(&all, &adapter.name);
                        found.map(Found::value).ok_or(Missing::NotReported)
                    }
                    Ok(value) => value.ok_or(Missing::NotReported),
                    Err(missing) => Err(missing),
                };
                let value = value.map(|value| value.named(&adapter.name));
                snapshot.more.insert(slot.clone(), value);
            }
        }
        let known = self.selection.all();
        if !known.is_empty() {
            self.drivers.keep(known);
        }
        if needs.has(Reading::GpuHotSpot) {
            let card = self.selection.name(settings, now).unwrap_or_default();
            let all = self.others.all();
            let value = match programs::hot_spot(&all, &card) {
                Some(found) => Ok(found.value().named(card)),
                None => Err(self.why_no_sensor("", now)),
            };
            snapshot.more.insert(Reading::GpuHotSpot.into(), value);
        }
    }

    /// Why no program had a sensor that Windows doesn't offer at all.
    fn why_no_sensor(&mut self, name: &str, now: Instant) -> Missing {
        match self.others.why(&Origin::ALL, name, now) {
            Some(missing) => missing,
            None if self.others.all().is_empty() => Missing::NeedsProgram(HWINFO),
            None => Missing::NotReported,
        }
    }

    /// Notices a card that was there on another day.
    fn look_for_lost_card(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        const EVERY: Duration = Duration::from_secs(60);
        if !needs.has(Reading::CardLost) {
            return;
        }
        if self.cards.as_ref().is_none_or(|(next, _)| now >= *next) {
            let present = adapter::names();
            let mut lost = None;
            if let Some(config) = &self.config {
                let mut notes = store::load_notes(config);
                if notes.see_cards(&present, clock::now()) {
                    let _ = store::change_notes(config, |notes: &mut Notes| {
                        notes.see_cards(&present, clock::now());
                    });
                }
                lost = notes.lost_card(&present).map(str::to_owned);
            }
            self.cards = Some((now + EVERY, lost));
        }
        let lost = self.cards.as_ref().and_then(|(_, lost)| lost.clone());
        let value = match lost {
            Some(name) => Value::flag(true).named(name),
            None => Value::flag(false),
        };
        snapshot.more.insert(Reading::CardLost.into(), Ok(value));
    }

    /// Whatever the user picked from other programs, and frames per second.
    fn read_others(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        if needs.has(Reading::Fps) {
            snapshot.more.insert(Reading::Fps.into(), fps::read());
        }
        let power = Slot::from(Reading::CpuPower);
        if let Some(Err(Missing::NotReported)) = snapshot.more.get(&power) {
            let all = self.others.all();
            if let Some(found) = programs::processor_power(&all) {
                snapshot.more.insert(power, Ok(Value::number(found.number)));
            }
        }
        for reading in [Reading::Fan, Reading::Sensor] {
            for slot in needs.of(reading) {
                let all = self.others.all();
                let found = match (reading, slot.source.as_str()) {
                    (Reading::Fan, "") => programs::usual_fan(&all),
                    (_, "") => {
                        let missing = Missing::NotSet("a sensor");
                        snapshot.more.insert(slot.clone(), Err(missing));
                        continue;
                    }
                    (_, wanted) => programs::pick(&all, wanted, None),
                };
                let value = match found {
                    Some(found) => Ok(found.value()),
                    None => Err(self.why_no_sensor(&slot.source, now)),
                };
                snapshot.more.insert(slot.clone(), value);
            }
        }
    }

    /// Says why for whatever is still missing.
    fn explain(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        for slot in &needs.wanted {
            if snapshot.more.contains_key(slot) || snapshot.value(slot).is_ok() {
                continue;
            }
            let missing = match slot.reading {
                Reading::GpuUse | Reading::Vram
                    if self.selection.get(&needs.settings, now).is_none() =>
                {
                    Missing::NoCard(needs.settings.gpu_adapter.clone())
                }
                Reading::Ram => Missing::NotReported,
                _ => Missing::Waiting,
            };
            snapshot.more.insert(slot.clone(), Err(missing));
        }
    }
}

fn needs_card(needs: &Needs) -> bool {
    let graphics = |slot: &Slot| slot.reading.about().group == Group::Graphics;
    needs
        .wanted
        .iter()
        .any(|slot| graphics(slot) && slot.reading != Reading::CardLost)
}

/// Whether NVIDIA's own library has to be asked too.
fn is_detailed(needs: &Needs) -> bool {
    [Reading::GpuSpeed, Reading::GpuPower, Reading::GpuFan]
        .into_iter()
        .any(|reading| needs.has(reading))
}

/// Fills in missing temperatures, noting where they came from.
fn fill(snapshot: &mut Snapshot, (cpu, gpu): Temperatures, provider: TemperatureProvider) {
    if snapshot.cpu_temp.is_none() && cpu.is_some() {
        snapshot.cpu_temp = cpu;
        snapshot.cpu_temp_provider = provider;
    }
    if snapshot.gpu_temp.is_none() && gpu.is_some() {
        snapshot.gpu_temp = gpu;
        snapshot.gpu_temp_provider = provider;
    }
}

/// The next sample time. Missed ones are skipped, not made up for in a burst.
fn next_deadline(previous: Instant, now: Instant, interval: Duration) -> Instant {
    let Some(late) = now.checked_duration_since(previous) else {
        return previous;
    };
    previous + interval * (late.as_nanos() / interval.as_nanos() + 1) as u32
}

/// Runs until the returned handle is dropped.
pub struct Worker {
    needs: Sender<Needs>,
}

/// Enough for the first rates to mean something.
const FIRST: Duration = Duration::from_millis(300);

impl Worker {
    pub fn start(
        needs: Needs,
        config: Option<PathBuf>,
        mut publish: impl FnMut(Snapshot, &Needs) + Send + 'static,
    ) -> Self {
        let (sender, receiver) = mpsc::channel::<Needs>();
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let mut needs = needs;
            let mut sensors = Sensors::new(&needs, config.clone());
            let mut next = Instant::now() + FIRST;
            loop {
                let message = if needs.paused {
                    receiver.recv().map_err(|_| RecvTimeoutError::Disconnected)
                } else {
                    receiver.recv_timeout(next.saturating_duration_since(Instant::now()))
                };
                match message {
                    Ok(changed) => {
                        let resumed = needs.paused && !changed.paused;
                        let more = !changed.wanted.is_subset(&needs.wanted)
                            || changed.apps && !needs.apps
                            || !changed.settings.same_sensors(&needs.settings);
                        if resumed {
                            // Rates over the whole pause would mean nothing.
                            sensors = Sensors::new(&changed, config.clone());
                        } else if more {
                            sensors.change(&needs.settings, &changed.settings);
                            sensors.prepare(&changed);
                        }
                        needs = changed;
                        if resumed || more {
                            next = Instant::now() + FIRST;
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        publish(sensors.collect(&needs), &needs);
                        let interval = Duration::from_secs(needs.settings.update_interval as u64);
                        next = next_deadline(next, Instant::now(), interval);
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Self { needs: sender }
    }

    pub fn update(&self, needs: Needs) {
        // Fails only if the thread is gone, which leaves nothing to update.
        let _ = self.needs.send(needs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missed_deadlines_are_skipped() {
        let start = Instant::now();
        let second = Duration::from_secs(1);
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(next_deadline(at(1000), at(1010), second), at(2000));
        assert_eq!(next_deadline(at(1000), at(5300), second), at(6000));
        assert_eq!(next_deadline(at(1000), at(900), second), at(1000));
    }

    #[test]
    fn earlier_sources_win() {
        let mut snapshot = Snapshot::empty(Instant::now());
        fill(
            &mut snapshot,
            (Some(50.0), None),
            TemperatureProvider::HwInfoSharedMemory,
        );
        fill(
            &mut snapshot,
            (Some(60.0), Some(70.0)),
            TemperatureProvider::HwInfoGadgetRegistry,
        );
        assert_eq!(snapshot.cpu_temp, Some(50.0));
        assert_eq!(snapshot.gpu_temp, Some(70.0));
        assert_eq!(
            snapshot.cpu_temp_provider,
            TemperatureProvider::HwInfoSharedMemory
        );
    }

    /// Every reading gives a value or a reason, whatever this PC has.
    #[test]
    fn answers_everything() {
        let wanted = Reading::ALL.iter().map(|reading| Slot::from(*reading));
        let needs = Needs {
            wanted: wanted.filter(|s| s.reading.kind() != Kind::Extra).collect(),
            apps: true,
            ..Needs::new(Settings::default())
        };
        let mut sensors = Sensors::new(&needs, None);
        std::thread::sleep(FIRST);
        sensors.collect(&needs);
        std::thread::sleep(FIRST);
        let snapshot = sensors.collect(&needs);
        for slot in &needs.wanted {
            match snapshot.value(slot) {
                Ok(value) => assert!(value.number.is_finite(), "{slot}"),
                Err(missing) => assert!(!missing.why().is_empty(), "{slot}"),
            }
        }
        assert!(snapshot.value(&Reading::Ram.into()).is_ok());
        assert!(snapshot.value(&Reading::Uptime.into()).is_ok());
        assert!(!snapshot.apps.is_empty());
    }
}
