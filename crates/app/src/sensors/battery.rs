//! The battery of a laptop, and those of mice, headsets and controllers.

use windows::core::{s, w, GUID, HSTRING, PCWSTR};
use windows::Devices::Power::Battery;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Foundation::DEVPROPKEY;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

use barometer_core::explain::Missing;
use barometer_core::metrics::Snapshot;
use barometer_core::reading::{Reading, Value};
use barometer_core::rules::CHARGING;

use super::Needs;
use crate::library::Library;

const NONE: Missing = Missing::NoHardware("battery");

/// Whether the PC runs on its battery.
pub fn in_use() -> bool {
    status().is_some_and(|status| status.ACLineStatus == 0)
}

fn status() -> Option<SYSTEM_POWER_STATUS> {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    Some(status)
}

/// In milliwatt hours, and milliwatts that are negative while it empties.
#[derive(Clone, Copy, Debug, Default)]
struct Report {
    remaining: Option<f64>,
    full: Option<f64>,
    design: Option<f64>,
    rate: Option<f64>,
}

fn report() -> Option<Report> {
    let report = Battery::AggregateBattery().ok()?.GetReport().ok()?;
    let number = |value: windows::core::Result<windows::Foundation::IReference<i32>>| {
        value.and_then(|v| v.Value()).ok().map(f64::from)
    };
    Some(Report {
        remaining: number(report.RemainingCapacityInMilliwattHours()),
        full: number(report.FullChargeCapacityInMilliwattHours()),
        design: number(report.DesignCapacityInMilliwattHours()),
        rate: number(report.ChargeRateInMilliwatts()),
    })
}

pub fn read(snapshot: &mut Snapshot, needs: &Needs) {
    const READINGS: [Reading; 4] = [
        Reading::Battery,
        Reading::BatteryTime,
        Reading::BatteryPower,
        Reading::BatteryHealth,
    ];
    if !READINGS.iter().any(|reading| needs.has(*reading)) {
        return;
    }
    const NO_BATTERY: u8 = 128;
    const UNKNOWN: u8 = 255;
    let status = status().filter(|s| s.BatteryFlag & NO_BATTERY == 0);
    let Some(status) = status.filter(|s| s.BatteryLifePercent != UNKNOWN) else {
        for reading in READINGS.into_iter().filter(|r| needs.has(*r)) {
            snapshot.more.insert(reading.into(), Err(NONE));
        }
        return;
    };
    let report = report().unwrap_or_default();
    let charging = status.BatteryFlag != UNKNOWN && status.BatteryFlag & 8 != 0;
    let plugged_in = status.ACLineStatus == 1;
    let mut put = |reading: Reading, value: Result<Value, Missing>| {
        if needs.has(reading) {
            snapshot.more.insert(reading.into(), value);
        }
    };
    let charge = Value::number(status.BatteryLifePercent.into());
    put(
        Reading::Battery,
        Ok(if charging {
            charge.named(CHARGING)
        } else {
            charge
        }),
    );
    put(Reading::BatteryTime, time_left(&status, &report, plugged_in));
    let power = report.rate.map(|rate| rate.abs() / 1000.0);
    put(
        Reading::BatteryPower,
        power.map(Value::number).ok_or(Missing::NotReported),
    );
    let health = match (report.full, report.design) {
        (Some(full), Some(design)) if design > 0.0 && full > 0.0 => {
            Ok(Value::number((full / design * 100.0).min(100.0)))
        }
        _ => Err(Missing::NotReported),
    };
    put(Reading::BatteryHealth, health);
}

/// Until it is empty, or until it is full while it charges.
fn time_left(
    status: &SYSTEM_POWER_STATUS,
    report: &Report,
    plugged_in: bool,
) -> Result<Value, Missing> {
    if plugged_in {
        let (Some(rate), Some(full), Some(now)) = (report.rate, report.full, report.remaining)
        else {
            return Err(Missing::Idle("The battery isn't in use."));
        };
        if rate <= 0.0 || full <= now {
            return Err(Missing::Idle("The battery isn't in use."));
        }
        let seconds = (full - now) / rate * 3600.0;
        return Ok(Value::number(seconds).named(CHARGING));
    }
    match status.BatteryLifeTime {
        // Windows needs a minute after the plug was pulled.
        u32::MAX => match (report.rate, report.remaining) {
            (Some(rate), Some(now)) if rate < 0.0 => Ok(Value::number(now / -rate * 3600.0)),
            _ => Err(Missing::Waiting),
        },
        seconds => Ok(Value::number(seconds.into())),
    }
}

/// A device with a battery of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub percent: f64,
}

/// `{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2`, which Windows' own settings read
/// for the batteries of Bluetooth devices.
const LEVEL: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
    pid: 2,
};
const CONNECTED: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x83da6326_97a6_4088_9453_a1923f573b29),
    pid: 15,
};

/// Everything that says how full it is. Takes a few milliseconds.
pub fn devices() -> Vec<Device> {
    let mut found: Vec<Device> = Vec::new();
    for node in nodes(PCWSTR::null(), CM_GETIDLIST_FILTER_PRESENT) {
        let mut level = [0u8; 1];
        if property(node, &LEVEL, &mut level) != Some(1) {
            continue;
        }
        let mut connected = [1u8; 1];
        property(node, &CONNECTED, &mut connected);
        let name = text(node, &DEVPKEY_NAME).unwrap_or_default();
        // The parts of a headset repeat the number of the whole.
        if connected[0] != 0 && !found.iter().any(|d| d.name == name) {
            found.push(Device {
                name,
                percent: f64::from(level[0]).min(100.0),
            });
        }
    }
    found.extend(controllers());
    found
}

/// Xbox controllers only say whether they are empty, low, medium or full.
fn controllers() -> Vec<Device> {
    #[repr(C)]
    #[derive(Default)]
    struct State {
        kind: u8,
        level: u8,
    }
    type Get = unsafe extern "system" fn(u32, u8, *mut State) -> u32;
    const WIRED: u8 = 1;
    const UNKNOWN: u8 = 255;
    let library = Library::system("xinput1_4.dll");
    let get: Option<Get> =
        library.and_then(|l| unsafe { l.function(s!("XInputGetBatteryInformation")) });
    let Some(get) = get else {
        return Vec::new();
    };
    let one = |index: u32| {
        let mut state = State::default();
        let found = unsafe { get(index, 0, &mut state) } == 0;
        (found && !matches!(state.kind, 0 | WIRED | UNKNOWN)).then(|| Device {
            name: format!("Controller {}", index + 1),
            percent: [5.0, 25.0, 60.0, 100.0][usize::from(state.level.min(3))],
        })
    };
    (0..4).filter_map(one).collect()
}

/// The chosen device, or the emptiest one.
pub fn device(wanted: &str) -> Result<Value, Missing> {
    let wanted = wanted.to_lowercase();
    devices()
        .into_iter()
        .filter(|device| device.name.to_lowercase().contains(&wanted))
        .min_by(|a, b| a.percent.total_cmp(&b.percent))
        .map(|device| Value::number(device.percent).named(device.name))
        .ok_or(Missing::NoHardware("connected device that reports its battery"))
}

/// The devices that match a filter, as handles that need no closing.
pub fn nodes(filter: PCWSTR, flags: u32) -> Vec<u32> {
    unsafe {
        let mut length = 0;
        if CM_Get_Device_ID_List_SizeW(&mut length, filter, flags) != CR_SUCCESS {
            return Vec::new();
        }
        // A little more, in case something is plugged in meanwhile.
        let mut names = vec![0u16; length as usize + 1024];
        if CM_Get_Device_ID_ListW(filter, &mut names, flags) != CR_SUCCESS {
            return Vec::new();
        }
        names
            .split(|c| *c == 0)
            .take_while(|name| !name.is_empty())
            .filter_map(|name| {
                let name = HSTRING::from_wide(name);
                let mut node = 0;
                let found = CM_Locate_DevNodeW(&mut node, &name, CM_LOCATE_DEVNODE_NORMAL);
                (found == CR_SUCCESS).then_some(node)
            })
            .collect()
    }
}

/// Copies a property of a device, and returns its size.
pub fn property(node: u32, key: &DEVPROPKEY, buffer: &mut [u8]) -> Option<usize> {
    let mut kind = DEVPROPTYPE::default();
    let mut size = buffer.len() as u32;
    let result = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            key,
            &mut kind,
            Some(buffer.as_mut_ptr()),
            &mut size,
            0,
        )
    };
    (result == CR_SUCCESS).then_some(size as usize)
}

pub fn text(node: u32, key: &DEVPROPKEY) -> Option<String> {
    let mut buffer = [0u8; 512];
    let size = property(node, key, &mut buffer)?;
    let (words, _) = buffer[..size].as_chunks::<2>();
    let words: Vec<u16> = words.iter().map(|b| u16::from_le_bytes(*b)).collect();
    let end = words.iter().position(|c| *c == 0).unwrap_or(words.len());
    Some(String::from_utf16_lossy(&words[..end]))
}

/// The class of graphics cards.
pub const DISPLAY_CLASS: PCWSTR = w!("{4d36e968-e325-11ce-bfc1-08002be10318}");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_devices() {
        let all = nodes(PCWSTR::null(), CM_GETIDLIST_FILTER_PRESENT);
        assert!(all.len() > 10);
        assert!(all.iter().any(|node| text(*node, &DEVPKEY_NAME).is_some()));
        for device in devices() {
            assert!((0.0..=100.0).contains(&device.percent));
        }
    }

    #[test]
    fn time_left_depends_on_the_plug() {
        let report = Report {
            remaining: Some(30_000.0),
            full: Some(60_000.0),
            rate: Some(60_000.0),
            ..Report::default()
        };
        let unknown = SYSTEM_POWER_STATUS {
            BatteryLifeTime: u32::MAX,
            ..Default::default()
        };
        let seconds = |status, report, plugged| time_left(status, report, plugged).map(|v| v.number);
        assert_eq!(seconds(&unknown, &report, true), Ok(1800.0));
        let emptying = Report {
            rate: Some(-15_000.0),
            ..report
        };
        assert_eq!(seconds(&unknown, &emptying, false), Ok(7200.0));
        let known = SYSTEM_POWER_STATUS {
            BatteryLifeTime: 600,
            ..Default::default()
        };
        assert_eq!(seconds(&known, &emptying, false), Ok(600.0));
        assert!(seconds(&known, &emptying, true).is_err());
    }
}
