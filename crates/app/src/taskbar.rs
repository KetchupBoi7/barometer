//! Finds the taskbar, the buttons on it, and its colours.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use windows::core::{w, Result, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    GetSysColor, COLOR_HIGHLIGHT, COLOR_HOTLIGHT, COLOR_WINDOWTEXT, SYS_COLOR_INDEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD,
};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::color::{Color, HighContrast, Theme};
use barometer_core::placement::{Interval, Taskbar};

use crate::log;
use crate::monitors::{self, Bar, Monitor};

/// Several changes in a row, such as an app opening, cause one scan.
const SETTLE: Duration = Duration::from_millis(120);
/// Catches changes Windows didn't announce.
const RESCAN: Duration = Duration::from_secs(15);
const LATE_TASKBAR: Duration = Duration::from_secs(2);
/// The most that a widget outside the taskbar takes: as much as on it.
const FLOATING_HEIGHT: f64 = 48.0;

/// The primary monitor's taskbar.
pub fn find() -> Option<HWND> {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.ok()
}

/// Whether a window of this program can become part of a taskbar now.
pub fn takes_windows(taskbar: isize) -> bool {
    let trial = unsafe {
        CreateWindowExW(
            WS_EX_NOPARENTNOTIFY,
            w!("Static"),
            None,
            WS_CHILD,
            0,
            0,
            0,
            0,
            Some(HWND(taskbar as *mut _)),
            None,
            None,
            None,
        )
    };
    trial.is_ok_and(|window| unsafe { DestroyWindow(window) }.is_ok())
}

/// How wide the taskbar is in logical pixels, if it is at the side.
pub fn side_width() -> Option<f64> {
    let window = find()?;
    let mut frame = RECT::default();
    unsafe { GetWindowRect(window, &mut frame) }.ok()?;
    let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
    let scale = f64::from(unsafe { GetDpiForWindow(window) }) / 96.0;
    (height > width && scale > 0.0).then(|| f64::from(width) / scale)
}

/// How wide the clock and the tray icons are on the main taskbar, in logical
/// pixels.
pub fn tray_width() -> Option<f64> {
    let window = find()?;
    let (mut frame, mut tray) = (RECT::default(), RECT::default());
    unsafe {
        let part = FindWindowExW(Some(window), None, w!("TrayNotifyWnd"), None).ok()?;
        GetWindowRect(window, &mut frame).ok()?;
        GetWindowRect(part, &mut tray).ok()?;
        let scale = f64::from(GetDpiForWindow(window)) / 96.0;
        (scale > 0.0).then(|| f64::from(frame.right - tray.left) / scale)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    /// Which taskbar this describes. Explorer makes a new one when it restarts.
    pub window: isize,
    /// Physical pixels per logical pixel.
    pub scale: f64,
    /// Where it is on the screen while it isn't hidden.
    pub area: RECT,
    /// In logical pixels.
    pub taskbar: Taskbar,
}

pub enum Request {
    /// Monitors or taskbars may have come or gone.
    Find,
    /// Which taskbars matter from now on.
    Watch(Vec<isize>),
    /// Something moved on this one.
    Changed(isize),
}

pub enum Update {
    Bars(Vec<Bar>),
    Geometry(Geometry),
}

/// Scans taskbars on its own thread: they can take a while to answer.
pub struct Scanner {
    requests: Sender<Request>,
}

impl Scanner {
    pub fn start(publish: impl Fn(Update) + Send + 'static) -> Self {
        let (requests, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            if let Err(error) = scan_loop(&receiver, publish) {
                log!("scanning the taskbar failed: {error}");
            }
        });
        Self { requests }
    }

    pub fn request(&self, request: Request) {
        // Fails only if the thread has ended, when no scan is possible.
        let _ = self.requests.send(request);
    }

    pub fn sender(&self) -> Sender<Request> {
        self.requests.clone()
    }
}

/// What a scan found.
struct Seen {
    geometry: Geometry,
    /// Windows 11 puts everything on a taskbar inside one frame.
    framed: bool,
}

impl Seen {
    /// Whether this scan missed what an earlier one found. While one of its
    /// menus is open, Windows 11 shows other programs only that menu, as if the
    /// rest of the taskbar were empty.
    fn is_covered(&self, before: &Self) -> bool {
        let size = |seen: &Self| {
            let bar = &seen.geometry.taskbar;
            (seen.geometry.scale, bar.length, bar.thickness)
        };
        before.framed && !self.framed && size(before) == size(self)
    }
}

/// What the next round has to do.
#[derive(Default)]
struct Work {
    watched: Vec<isize>,
    changed: Vec<isize>,
    find: bool,
    /// When to look for taskbars again. Explorer creates them one by one.
    again: Option<Instant>,
}

impl Work {
    /// Returns whether more of the same is likely to follow at once.
    fn add(&mut self, request: Request) -> bool {
        match request {
            Request::Find => {
                self.find = true;
                self.again = Some(Instant::now() + LATE_TASKBAR);
                true
            }
            Request::Watch(windows) => {
                let new = windows.iter().filter(|w| !self.watched.contains(w));
                self.changed.extend(new);
                self.watched = windows;
                false
            }
            Request::Changed(window) => {
                if !self.changed.contains(&window) {
                    self.changed.push(window);
                }
                true
            }
        }
    }
}

fn scan_loop(requests: &Receiver<Request>, publish: impl Fn(Update)) -> Result<()> {
    let automation: IUIAutomation = unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?
    };
    let mut bars: Vec<Bar> = Vec::new();
    let mut known: HashMap<isize, Seen> = HashMap::new();
    let mut work = Work {
        find: true,
        ..Work::default()
    };
    loop {
        if std::mem::take(&mut work.find) {
            let found = monitors::bars();
            if found != bars {
                log!("taskbars: {found:?}");
                bars = found;
                known.retain(|window, _| bars.iter().any(|bar| bar.window == *window));
                publish(Update::Bars(bars.clone()));
            }
            work.changed.clone_from(&work.watched);
        }
        let changed = std::mem::take(&mut work.changed);
        for bar in &bars {
            if !changed.contains(&bar.window) || !work.watched.contains(&bar.window) {
                continue;
            }
            let started = Instant::now();
            match scan(&automation, bar) {
                Ok(seen) => {
                    log!(
                        "scan took {:.0} ms",
                        started.elapsed().as_secs_f64() * 1000.0
                    );
                    let before = known.get(&bar.window);
                    if before.is_some_and(|before| seen.is_covered(before)) {
                        log!("a menu covers the taskbar");
                        let soon = Instant::now() + LATE_TASKBAR;
                        work.again.get_or_insert(soon);
                        continue;
                    }
                    let changed = before.is_none_or(|b| b.geometry != seen.geometry);
                    let geometry = seen.geometry.clone();
                    known.insert(bar.window, seen);
                    if changed {
                        log!("taskbar changed: {geometry:?}");
                        publish(Update::Geometry(geometry));
                    }
                }
                // Keep the last known positions rather than guess it's empty.
                Err(error) => log!("taskbar scan failed: {error}"),
            }
        }

        let wait = match work.again {
            _ if bars.is_empty() => LATE_TASKBAR,
            Some(time) => time.saturating_duration_since(Instant::now()),
            None => RESCAN,
        };
        match requests.recv_timeout(wait) {
            Ok(request) => {
                let mut more = work.add(request);
                // Wait for the taskbar's own animation to stop, but not for long.
                let limit = Instant::now() + SETTLE * 5;
                while more && Instant::now() < limit {
                    match requests.recv_timeout(SETTLE) {
                        Ok(request) => {
                            work.add(request);
                        }
                        Err(_) => more = false,
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                work.again = None;
                work.find = true;
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

fn scan(automation: &IUIAutomation, bar: &Bar) -> Result<Seen> {
    let window = HWND(bar.window as *mut _);
    let mut frame = RECT::default();
    let mut found: Vec<(RECT, Part)> = Vec::new();
    let (mut modern, mut framed) = (false, false);
    unsafe {
        GetWindowRect(window, &mut frame)?;
        let cache = automation.CreateCacheRequest()?;
        for property in [
            UIA_BoundingRectanglePropertyId,
            UIA_ClassNamePropertyId,
            UIA_ControlTypePropertyId,
            UIA_AutomationIdPropertyId,
        ] {
            cache.AddProperty(property)?;
        }
        // Everything arrives in one reply, so nothing else asks Explorer.
        cache.SetAutomationElementMode(AutomationElementMode_None)?;
        let root = automation.ElementFromHandle(window)?;
        let elements = root.FindAllBuildCache(
            TreeScope_Descendants,
            &automation.CreateTrueCondition()?,
            &cache,
        )?;
        for index in 0..elements.Length()? {
            let element = elements.GetElement(index)?;
            let class = String::from_utf16_lossy(&element.CachedClassName()?);
            let id = String::from_utf16_lossy(&element.CachedAutomationId()?);
            let kind = element.CachedControlType()?;
            modern |= class.starts_with("Taskbar.");
            framed |= class == FRAME;
            if let Some(part) = part(&class, &id, kind) {
                found.push((element.CachedBoundingRectangle()?, part));
            }
        }
        if modern {
            // The tray's own window also covers the space between its icons.
            if let Ok(tray) = FindWindowExW(Some(window), None, w!("TrayNotifyWnd"), None) {
                let mut rect = RECT::default();
                if IsWindowVisible(tray).as_bool() && GetWindowRect(tray, &mut rect).is_ok() {
                    found.push((rect, Part::Tray));
                }
            }
        } else {
            add_classic_parts(&mut found, &windows_inside(window));
        }
        let scale = f64::from(GetDpiForWindow(window)) / 96.0;
        let geometry = Geometry {
            window: bar.window,
            scale,
            area: shown_area(frame, bar.monitor.bounds),
            taskbar: describe(found, frame, scale),
        };
        Ok(Seen { geometry, framed })
    }
}

/// The class and the place of every visible window inside another one.
fn windows_inside(window: HWND) -> Vec<(String, RECT)> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
        let list = &mut *(list.0 as *mut Vec<(String, RECT)>);
        let (mut name, mut rect) = ([0u16; 64], RECT::default());
        let length = GetClassNameW(window, &mut name) as usize;
        if IsWindowVisible(window).as_bool() && GetWindowRect(window, &mut rect).is_ok() {
            list.push((String::from_utf16_lossy(&name[..length]), rect));
        }
        true.into()
    }
    let mut list = Vec::new();
    let _ = unsafe { EnumChildWindows(Some(window), Some(add), LPARAM((&raw mut list) as isize)) };
    list
}

/// Before Windows 11 a taskbar was made of plain windows, and some programs
/// bring that one back.
fn add_classic_parts(found: &mut Vec<(RECT, Part)>, windows: &[(String, RECT)]) {
    let of = |classes: &[&str]| -> Vec<RECT> {
        let matching = windows.iter().filter(|(class, _)| {
            classes
                .iter()
                .any(|wanted| class.eq_ignore_ascii_case(wanted))
        });
        matching.map(|(_, rect)| *rect).collect()
    };
    let apps = of(&["MSTaskListWClass"]);
    let tray = of(&["TrayNotifyWnd", "ClockButton"]);
    let inside = |rects: &[RECT], part: &RECT| {
        let (x, y) = ((part.left + part.right) / 2, (part.top + part.bottom) / 2);
        rects
            .iter()
            .any(|r| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y))
    };
    for (rect, part) in found.iter_mut().filter(|(_, part)| *part == Part::Other) {
        if inside(&apps, rect) {
            *part = Part::App;
        } else if inside(&tray, rect) {
            *part = Part::Tray;
        }
    }
    found.extend(of(&["Start"]).into_iter().map(|rect| (rect, Part::Start)));
    found.extend(tray.into_iter().map(|rect| (rect, Part::Tray)));
    let others = ["TrayButton", "TrayDummySearchControl", "DynamicContent2"];
    found.extend(of(&others).into_iter().map(|rect| (rect, Part::Other)));
}

/// A whole screen counts as one long taskbar without anything on it.
pub fn of_screen(monitor: &Monitor) -> Geometry {
    Geometry {
        window: 0,
        scale: monitor.scale,
        area: monitor.work,
        taskbar: Taskbar {
            length: f64::from(monitor.work.right - monitor.work.left) / monitor.scale,
            thickness: FLOATING_HEIGHT,
            ..Taskbar::default()
        },
    }
}

/// Where a taskbar is when it isn't hidden: at the edge it belongs to.
fn shown_area(frame: RECT, monitor: RECT) -> RECT {
    let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
    let mut area = frame;
    if height > width {
        let on_the_left = frame.left + frame.right < monitor.left + monitor.right;
        area.left = if on_the_left {
            monitor.left
        } else {
            monitor.right - width
        };
        area.right = area.left + width;
    } else {
        let at_the_top = frame.top + frame.bottom < monitor.top + monitor.bottom;
        area.top = if at_the_top {
            monitor.top
        } else {
            monitor.bottom - height
        };
        area.bottom = area.top + height;
    }
    area
}

/// Turns what is on a taskbar into positions along it.
fn describe(mut found: Vec<(RECT, Part)>, frame: RECT, scale: f64) -> Taskbar {
    let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
    let vertical = height > width;
    found.retain(|(r, _)| {
        r.right > r.left
            && r.bottom > r.top
            && r.left < frame.right
            && r.right > frame.left
            && r.top < frame.bottom
            && r.bottom > frame.top
    });
    let along = |r: &RECT| {
        if vertical {
            (r.top - frame.top, r.bottom - frame.top)
        } else {
            (r.left - frame.left, r.right - frame.left)
        }
    };
    let logical = |pixels: i32| f64::from(pixels) / scale;
    let of = |wanted: &'static [Part]| {
        found
            .iter()
            .filter(move |(_, part)| wanted.contains(part))
            .map(|(rect, _)| along(rect))
    };
    let start_button = of(&[Part::Start]).map(|(start, _)| logical(start)).next();
    let apps_end = of(&[Part::Start, Part::App]).map(|(_, end)| end).max();
    let tray = of(&[Part::Tray]).map(|(start, _)| start).min();
    let occupied = merge(found.iter().map(|(rect, _)| along(rect)).collect());
    let (length, thickness) = if vertical {
        (height, width)
    } else {
        (width, height)
    };
    Taskbar {
        vertical,
        length: logical(length),
        thickness: logical(thickness),
        occupied: occupied
            .into_iter()
            .map(|(start, end)| Interval {
                start: logical(start),
                end: logical(end),
            })
            .collect(),
        start_button,
        apps_end: apps_end.map(logical),
        tray: tray.map(logical),
    }
}

/// The whole bar.
const FRAME: &str = "Taskbar.TaskbarFrameAutomationPeer";

/// What something on the taskbar is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Start,
    App,
    Tray,
    Other,
}

fn part(class: &str, id: &str, kind: UIA_CONTROLTYPE_ID) -> Option<Part> {
    if !is_obstacle(class, id, kind) {
        None
    } else if id == "StartButton" {
        Some(Part::Start)
    } else if class.starts_with("Taskbar.TaskListButton") {
        Some(Part::App)
    } else if class.starts_with("SystemTray.") {
        Some(Part::Tray)
    } else {
        Some(Part::Other)
    }
}

fn is_obstacle(class: &str, id: &str, kind: UIA_CONTROLTYPE_ID) -> bool {
    if class == FRAME {
        return false;
    }
    // The original mod's text, so both widgets can run side by side.
    let original = class == "TextBlock"
        && ["Cpu", "Gpu", "Ram", "Vram", "Net"]
            .iter()
            .any(|p| id.starts_with(p))
        && [
            "Label",
            "Usage",
            "Temperature",
            "Percent",
            "Capacity",
            "Rate",
        ]
        .iter()
        .any(|s| id.ends_with(s));
    original
        || class.starts_with("Taskbar.")
        || class.starts_with("SystemTray.")
        || [
            UIA_ButtonControlTypeId,
            UIA_SplitButtonControlTypeId,
            UIA_CheckBoxControlTypeId,
            UIA_ComboBoxControlTypeId,
            UIA_EditControlTypeId,
            UIA_HyperlinkControlTypeId,
            UIA_ListItemControlTypeId,
            UIA_MenuItemControlTypeId,
        ]
        .contains(&kind)
}

/// Joins overlapping spans.
fn merge(mut spans: Vec<(i32, i32)>) -> Vec<(i32, i32)> {
    spans.sort_unstable();
    let mut merged: Vec<(i32, i32)> = Vec::new();
    for (start, end) in spans {
        match merged.last_mut() {
            Some((_, last)) if start <= *last => *last = (*last).max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

pub fn theme() -> Theme {
    let mut light = 0u32;
    let mut size = 4;
    let mut contrast = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        // Missing means the default, which is dark for the taskbar.
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        );
        let known = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some((&raw mut contrast).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        let active = known.is_ok() && contrast.dwFlags.contains(HCF_HIGHCONTRASTON);
        let accent =
            accents().map(|(on_dark, on_light)| if light != 0 { on_light } else { on_dark });
        Theme {
            accent,
            light: light != 0,
            high_contrast: active.then(|| HighContrast {
                window_text: system_color(COLOR_WINDOWTEXT),
                hotlight: system_color(COLOR_HOTLIGHT),
                highlight: system_color(COLOR_HIGHLIGHT),
            }),
        }
    }
}

/// The user's accent colour, as Windows adjusts it for dark and light mode.
pub fn accents() -> Option<(Color, Color)> {
    let mut shades = [0u8; 32]; // Eight colours, light to dark.
    let mut size = shades.len() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent"),
            w!("AccentPalette"),
            RRF_RT_REG_BINARY,
            None,
            Some(shades.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let shade = |index: usize| {
        let at = index * 4;
        Color::rgb(shades[at], shades[at + 1], shades[at + 2])
    };
    (status.is_ok() && size == 32).then(|| (shade(1), shade(4)))
}

fn system_color(index: SYS_COLOR_INDEX) -> Color {
    let value = unsafe { GetSysColor(index) };
    Color::rgb(value as u8, (value >> 8) as u8, (value >> 16) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn describes_a_horizontal_taskbar() {
        let frame = rect(-1920, 1020, 0, 1080);
        let on = |left, right| rect(left, 1020, right, 1080);
        let found = vec![
            (on(-97, -10), Part::Tray),
            (on(-1043, -988), Part::Start),
            (on(-987, -932), Part::App),
            (on(-1000, -900), Part::App),
            (on(-1900, -1800), Part::Other),
            // Empty, above the taskbar, and on another monitor.
            (on(-500, -500), Part::Other),
            (rect(-400, 900, -300, 1000), Part::Other),
            (on(100, 200), Part::Other),
        ];
        let bar = describe(found, frame, 1.25);
        assert!(!bar.vertical);
        assert_eq!((bar.length, bar.thickness), (1536.0, 48.0));
        let spans: Vec<_> = bar.occupied.iter().map(|i| (i.start, i.end)).collect();
        assert_eq!(spans, [(16.0, 96.0), (701.6, 816.0), (1458.4, 1528.0)]);
        assert_eq!(bar.start_button, Some(701.6));
        assert_eq!(bar.apps_end, Some(816.0));
        assert_eq!(bar.tray, Some(1458.4));
    }

    #[test]
    fn only_an_existing_window_takes_others() {
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("Static"),
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        };
        let window = window.unwrap();
        let taskbar = window.0 as isize;
        assert!(takes_windows(taskbar));
        unsafe { DestroyWindow(window) }.unwrap();
        assert!(!takes_windows(taskbar));
    }

    #[test]
    fn a_menu_does_not_empty_the_taskbar() {
        let seen = |length, framed| Seen {
            geometry: Geometry {
                window: 1,
                scale: 1.0,
                area: RECT::default(),
                taskbar: Taskbar {
                    length,
                    ..Taskbar::default()
                },
            },
            framed,
        };
        let before = seen(1920.0, true);
        assert!(seen(1920.0, false).is_covered(&before));
        assert!(!seen(1920.0, true).is_covered(&before));
        // Another size matters more than what may be missing.
        assert!(!seen(1280.0, false).is_covered(&before));
        // Older taskbars have no frame at all.
        assert!(!seen(1920.0, false).is_covered(&seen(1920.0, false)));
    }

    #[test]
    fn describes_a_taskbar_at_the_side() {
        let frame = rect(0, 0, 48, 1080);
        let on = |top, bottom| rect(0, top, 48, bottom);
        let found = vec![
            (on(500, 548), Part::Start),
            (on(548, 592), Part::App),
            (on(900, 1080), Part::Tray),
        ];
        let bar = describe(found, frame, 1.0);
        assert!(bar.vertical);
        assert_eq!((bar.length, bar.thickness), (1080.0, 48.0));
        assert_eq!(bar.occupied.len(), 2);
        assert_eq!(
            (bar.start_button, bar.apps_end, bar.tray),
            (Some(500.0), Some(592.0), Some(900.0))
        );
    }

    #[test]
    fn describes_a_taskbar_from_before_windows_11() {
        let frame = rect(0, 1040, 1920, 1080);
        let on = |left, right| rect(left, 1040, right, 1080);
        // What UI Automation finds there: buttons without a telling name.
        let mut found = vec![
            (on(48, 400), Part::Other),
            (on(500, 548), Part::Other),
            (on(548, 596), Part::Other),
            (on(1700, 1724), Part::Other),
        ];
        let windows = [
            ("Start", on(0, 48)),
            ("TrayButton", on(400, 448)),
            ("ReBarWindow32", on(490, 1690)),
            ("MSTaskListWClass", on(500, 1690)),
            ("TrayNotifyWnd", on(1690, 1920)),
        ]
        .map(|(class, rect)| (class.to_owned(), rect));
        add_classic_parts(&mut found, &windows);
        let bar = describe(found, frame, 1.0);
        let spans: Vec<_> = bar.occupied.iter().map(|i| (i.start, i.end)).collect();
        // The empty part of the app area is free.
        assert_eq!(spans, [(0.0, 448.0), (500.0, 596.0), (1690.0, 1920.0)]);
        assert_eq!(
            (bar.start_button, bar.apps_end, bar.tray),
            (Some(0.0), Some(596.0), Some(1690.0))
        );
    }

    #[test]
    fn a_hidden_taskbar_counts_as_shown() {
        let monitor = rect(0, 0, 1920, 1080);
        for (hidden, shown) in [
            (rect(0, 1078, 1920, 1126), rect(0, 1032, 1920, 1080)),
            (rect(0, -46, 1920, 2), rect(0, 0, 1920, 48)),
            (rect(-46, 0, 2, 1080), rect(0, 0, 48, 1080)),
            (rect(1918, 0, 1966, 1080), rect(1872, 0, 1920, 1080)),
        ] {
            assert_eq!(shown_area(hidden, monitor), shown);
            assert_eq!(shown_area(shown, monitor), shown);
        }
    }

    #[test]
    fn recognises_taskbar_controls() {
        let button = UIA_ButtonControlTypeId;
        let text = UIA_TextControlTypeId;
        assert!(is_obstacle("ToggleButton", "StartButton", button));
        assert!(is_obstacle(
            "Taskbar.TaskListButtonAutomationPeer",
            "Appid: X",
            button
        ));
        assert!(is_obstacle(
            "SystemTray.OmniButtonLeft",
            "SystemTrayIcon",
            text
        ));
        assert!(is_obstacle("TextBlock", "VramCapacity", text));
        assert!(!is_obstacle("TextBlock", "", text));
        assert_eq!(
            part("ToggleButton", "StartButton", button),
            Some(Part::Start)
        );
        assert_eq!(
            part("SystemTray.OmniButton", "SystemTrayIcon", text),
            Some(Part::Tray)
        );
        assert_eq!(part("TextBlock", "", text), None);
        assert!(!is_obstacle(
            "Taskbar.TaskbarFrameAutomationPeer",
            "TaskbarFrame",
            text
        ));
    }
}
