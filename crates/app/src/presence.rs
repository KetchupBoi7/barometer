//! What the user is doing: playing, showing the screen to others, being away,
//! or running on battery.

use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::black;
use crate::registry::Key;
use crate::sensors::{apps, pc};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Presence {
    /// The name of the game being played.
    pub game: Option<String>,
    /// The file name of the program in front, such as `code.exe`.
    pub app: String,
    pub on_battery: bool,
    /// Others see the screen, or it is being recorded.
    pub sharing: bool,
    /// Whole minutes without any key or mouse.
    pub idle_minutes: i32,
}

/// Windows writes down the games it recognised.
const KNOWN_GAMES: &str = r"System\GameConfigStore\Children";
/// Where shops put their games.
const GAME_FOLDERS: [&str; 9] = [
    r"\steamapps\common\",
    r"\epic games\",
    r"\xboxgames\",
    r"\gog galaxy\games\",
    r"\gog games\",
    r"\riot games\",
    r"\ubisoft game launcher\games\",
    r"\ea games\",
    r"\battle.net\",
];
/// Things in those folders which are no games.
const NO_GAMES: [&str; 6] = [
    "epicgameslauncher",
    "steamwebhelper",
    "battle.net",
    "riotclientux",
    "wallpaper32",
    "wallpaper64",
];
/// These fill the screen with films, not games.
const FILM_APPS: [&str; 12] = [
    "chrome", "msedge", "firefox", "opera", "brave", "vivaldi", "vlc", "mpc-hc64", "mpv",
    "netflix", "video.ui", "powerpnt",
];
/// Looking who records the screen reads a lot of the registry.
const SHARING_EVERY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Observer {
    /// The program in front and what is known about it.
    front: Option<(u32, String, bool)>,
    sharing: Option<(Instant, bool)>,
}

impl Observer {
    /// `sharing` says whether anyone wants to know that.
    pub fn look(&mut self, sharing: bool) -> Presence {
        let state = unsafe { SHQueryUserNotificationState() }.unwrap_or_default();
        let window = unsafe { GetForegroundWindow() };
        let (app, game) = self.front(window, state == QUNS_RUNNING_D3D_FULL_SCREEN);
        let presenting = state == QUNS_PRESENTATION_MODE;
        Presence {
            game,
            app,
            on_battery: on_battery(),
            sharing: sharing && (presenting || self.is_sharing()),
            idle_minutes: idle_minutes(),
        }
    }

    fn front(&mut self, window: HWND, exclusive: bool) -> (String, Option<String>) {
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        if process == 0 {
            return Default::default();
        }
        if black::is_on() {
            // The black windows are in front now, but what runs goes on.
            match self.front {
                Some((known, ..)) => process = known,
                None => return Default::default(),
            }
        }
        if self
            .front
            .as_ref()
            .is_none_or(|(known, ..)| *known != process)
        {
            let path = path_of(process).unwrap_or_default();
            let known = is_known_game(&path);
            self.front = Some((process, path, known));
        }
        let Some((_, path, known)) = &self.front else {
            return Default::default();
        };
        let file = Path::new(path);
        let app = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let name = file
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned());
        let film = name
            .as_ref()
            .is_some_and(|name| FILM_APPS.contains(&name.to_lowercase().as_str()));
        let playing = *known || (exclusive && !film && fills_screen(window));
        (app.unwrap_or_default(), name.filter(|_| playing))
    }

    fn is_sharing(&mut self) -> bool {
        let now = Instant::now();
        match self.sharing {
            Some((next, sharing)) if now < next => sharing,
            _ => {
                let sharing = is_shared();
                self.sharing = Some((now + SHARING_EVERY, sharing));
                sharing
            }
        }
    }
}

fn is_shared() -> bool {
    // Zoom starts this program while it shows the screen to others.
    [
        "graphicsCaptureProgrammatic",
        "graphicsCaptureWithoutBorder",
    ]
    .iter()
    .any(|capability| !pc::users(capability).is_empty())
        || apps::running_now("CptHost")
}

pub fn path_of(process: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let mut name = [0u16; 1024];
        let mut length = name.len() as u32;
        let buffer = PWSTR(name.as_mut_ptr());
        let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buffer, &mut length);
        let _ = CloseHandle(process);
        named.ok()?;
        Some(String::from_utf16_lossy(&name[..length as usize]))
    }
}

fn is_known_game(path: &str) -> bool {
    if path.is_empty() || !may_be_game(path) {
        return false;
    }
    in_game_folder(path)
        || Key::user(KNOWN_GAMES).is_some_and(|games| {
            games.subkeys().iter().any(|name| {
                let game = games.inside(name);
                let known = game.and_then(|game| game.text("MatchedExeFullPath"));
                known.is_some_and(|known| known.eq_ignore_ascii_case(path))
            })
        })
}

fn may_be_game(path: &str) -> bool {
    let name = Path::new(path).file_stem().unwrap_or_default();
    let name = name.to_string_lossy().to_lowercase();
    !NO_GAMES.contains(&name.as_str()) && !FILM_APPS.contains(&name.as_str())
}

fn in_game_folder(path: &str) -> bool {
    let path = path.to_lowercase();
    GAME_FOLDERS.iter().any(|folder| path.contains(folder))
}

fn fills_screen(window: HWND) -> bool {
    let mut area = RECT::default();
    let mut screen = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        GetWindowRect(window, &mut area).is_ok()
            && GetMonitorInfoW(monitor, &mut screen).as_bool()
            && area.left <= screen.rcMonitor.left
            && area.top <= screen.rcMonitor.top
            && area.right >= screen.rcMonitor.right
            && area.bottom >= screen.rcMonitor.bottom
    }
}

pub fn on_battery() -> bool {
    let mut status = SYSTEM_POWER_STATUS::default();
    let known = unsafe { GetSystemPowerStatus(&mut status) }.is_ok();
    known && status.ACLineStatus == 0
}

fn idle_minutes() -> i32 {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if !GetLastInputInfo(&mut last).as_bool() {
            return 0;
        }
        // Both start again after 49 days.
        (GetTickCount().wrapping_sub(last.dwTime) / 60_000) as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_games_from_other_programs() {
        assert!(in_game_folder(
            r"D:\SteamLibrary\steamapps\common\Some Game\game.exe"
        ));
        assert!(!in_game_folder(r"C:\Program Files\Editor\editor.exe"));
        assert!(!may_be_game(
            r"C:\Program Files\Epic Games\EpicGamesLauncher.exe"
        ));
        assert!(!may_be_game(r"C:\Program Files\Google\chrome.exe"));
        assert!(may_be_game(r"C:\Games\game.exe"));
        assert!(!is_known_game(""));
    }

    #[test]
    fn this_test_is_no_game() {
        let mut observer = Observer::default();
        let presence = observer.look(true);
        assert!(presence.idle_minutes >= 0);
        assert!(path_of(std::process::id()).unwrap().contains("barometer"));
    }
}
