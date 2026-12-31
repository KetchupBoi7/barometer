//! The state of the PC: uptime, microphone and camera, sound, and restarts.

use std::time::{Duration, Instant};

use windows::core::GUID;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, EDataFlow, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::SystemInformation::GetTickCount64;

use barometer_core::explain::Missing;
use barometer_core::metrics::Snapshot;
use barometer_core::reading::{Reading, Value};
use barometer_core::state::MUTED;

use super::{apps, Needs};
use crate::library::PowerMode;
use crate::registry::Key;

/// Looking for updates that wait for a restart takes longer than the rest.
const RESTART_EVERY: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Pc {
    restart: Option<(Instant, bool)>,
}

impl Pc {
    pub fn read(&mut self, snapshot: &mut Snapshot, needs: &Needs, now: Instant) {
        let mut put = |reading: Reading, value: &mut dyn FnMut() -> Result<Value, Missing>| {
            if needs.has(reading) {
                snapshot.more.insert(reading.into(), value());
            }
        };
        put(Reading::Uptime, &mut || Ok(Value::number(uptime())));
        put(Reading::RestartNeeded, &mut || {
            let known = self.restart.filter(|(next, _)| now < *next);
            let (_, needed) = known.unwrap_or_else(|| (now + RESTART_EVERY, restart_needed()));
            self.restart = known.or(Some((now + RESTART_EVERY, needed)));
            Ok(Value::flag(needed))
        });
        put(Reading::Microphone, &mut || {
            let muted = volume(eCapture).is_some_and(|(_, muted)| muted);
            let name = users("microphone").into_iter().next();
            Ok(match name {
                name if muted => Value::flag(name.is_some()).named(MUTED),
                Some(name) => Value::flag(true).named(name),
                None => Value::flag(false),
            })
        });
        put(Reading::Camera, &mut || {
            Ok(match users("webcam").into_iter().next() {
                Some(name) => Value::flag(true).named(name),
                None => Value::flag(false),
            })
        });
        put(Reading::Volume, &mut || match volume(eRender) {
            Some((percent, true)) => Ok(Value::number(percent).named(MUTED)),
            Some((percent, false)) => Ok(Value::number(percent)),
            None => Err(Missing::NoHardware("speaker or headphones")),
        });
        put(Reading::PowerMode, &mut || match PowerMode::now() {
            Some(mode) => Ok(Value::number(mode as u8 as f64).named(mode.name())),
            None => Err(Missing::NotReported),
        });
    }
}

/// Seconds since Windows started.
pub fn uptime() -> f64 {
    (unsafe { GetTickCount64() }) as f64 / 1000.0
}

fn restart_needed() -> bool {
    const PLACES: [&str; 2] = [
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending",
    ];
    PLACES.iter().any(|path| Key::machine(path).is_some())
}

/// The apps that use something right now which Windows protects, such as the
/// microphone. Windows writes down when they start and stop.
pub fn users(capability: &str) -> Vec<String> {
    let path = format!(
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\{capability}"
    );
    let Some(store) = Key::user(&path) else {
        return Vec::new();
    };
    let in_use = |key: &Key| {
        key.number("LastUsedTimeStart")
            .is_some_and(|start| start > 0)
            && key.number("LastUsedTimeStop") == Some(0)
    };
    let mut found = Vec::new();
    for name in store.subkeys() {
        if name != "NonPackaged" {
            if store.inside(&name).is_some_and(|key| in_use(&key)) {
                // Such as `Microsoft.WindowsCamera_8wekyb3d8bbwe`.
                let name = name.split('_').next().unwrap_or_default();
                let short = name.rsplit('.').next().unwrap_or(name);
                found.push(short.to_owned());
            }
            continue;
        }
        let Some(others) = store.inside(&name) else {
            continue;
        };
        for path in others.subkeys() {
            if others.inside(&path).is_some_and(|key| in_use(&key)) {
                // The path of the program, with `#` between its folders.
                let file = path.rsplit('#').next().unwrap_or_default();
                let name = file.strip_suffix(".exe").unwrap_or(file).to_owned();
                // After a crash nobody writes down the end.
                if !apps::running_now(&name) {
                    continue;
                }
                found.push(name);
            }
        }
    }
    found
}

/// The speakers, or the microphone that apps get unless they choose another.
pub fn endpoint(flow: EDataFlow) -> windows::core::Result<IAudioEndpointVolume> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(flow, eConsole)?;
        device.Activate(CLSCTX_ALL, None)
    }
}

/// In percent, and whether it is muted.
fn volume(flow: EDataFlow) -> Option<(f64, bool)> {
    let endpoint = endpoint(flow).ok()?;
    let level = unsafe { endpoint.GetMasterVolumeLevelScalar() }.ok()?;
    let muted = unsafe { endpoint.GetMute() }.is_ok_and(|muted| muted.as_bool());
    Some(((f64::from(level) * 100.0).round(), muted))
}

/// Mutes the microphone or the speakers, or lets them be heard again. Returns
/// whether it is muted now.
pub fn toggle_mute(flow: EDataFlow) -> windows::core::Result<bool> {
    let endpoint = endpoint(flow)?;
    let muted = !unsafe { endpoint.GetMute() }?.as_bool();
    unsafe { endpoint.SetMute(muted, &GUID::zeroed()) }?;
    Ok(muted)
}

/// Turns the sound up or down by some percent.
pub fn change_volume(percent: f32) -> windows::core::Result<()> {
    let endpoint = endpoint(eRender)?;
    unsafe {
        let level = endpoint.GetMasterVolumeLevelScalar()?;
        let level = (level + percent / 100.0).clamp(0.0, 1.0);
        endpoint.SetMasterVolumeLevelScalar(level, &GUID::zeroed())
    }
}

/// What plays right now, asked for again and again.
pub fn song() -> impl FnMut() -> Result<Value, Missing> {
    const NOTHING: Missing = Missing::Idle("Nothing is playing.");
    let mut manager: Option<Manager> = None;
    move || {
        if manager.is_none() {
            manager = Manager::RequestAsync()
                .and_then(|request| request.join())
                .ok();
        }
        let manager = manager.as_ref().ok_or(Missing::NotReported)?;
        let session = manager.GetCurrentSession().map_err(|_| NOTHING)?;
        let status = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus());
        if status != Ok(Status::Playing) {
            return Err(NOTHING);
        }
        let song = session
            .TryGetMediaPropertiesAsync()
            .and_then(|request| request.join())
            .map_err(|_| NOTHING)?;
        let title = song.Title().unwrap_or_default().to_string_lossy();
        let artist = song.Artist().unwrap_or_default().to_string_lossy();
        Ok(Value::text(match (title.trim(), artist.trim()) {
            ("", "") => return Err(NOTHING),
            (title, "") => title.to_owned(),
            (title, artist) => format!("{title} \u{2013} {artist}"),
        }))
    }
}

/// Pauses what plays, or lets it go on. Can take a moment.
pub fn play_or_pause() -> windows::core::Result<bool> {
    let manager = Manager::RequestAsync()?.join()?;
    manager
        .GetCurrentSession()?
        .TryTogglePlayPauseAsync()?
        .join()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_at_this_pc_without_changing_it() {
        assert!(uptime() > 1.0);
        restart_needed();
        for name in users("microphone") {
            assert!(!name.is_empty());
        }
        assert!(users("there is no such thing").is_empty());
    }
}
