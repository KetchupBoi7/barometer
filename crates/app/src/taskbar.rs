//! Finds the taskbar, the buttons on it, and its colours.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetSysColor, COLOR_HIGHLIGHT, COLOR_HOTLIGHT, COLOR_WINDOWTEXT, SYS_COLOR_INDEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::color::{Color, HighContrast, Theme};
use barometer_core::placement::{Interval, Taskbar};

use crate::log;

/// Several changes in a row, such as an app opening, cause one scan.
const SETTLE: Duration = Duration::from_millis(120);
/// Catches changes Windows didn't announce.
const RESCAN: Duration = Duration::from_secs(15);

pub fn find() -> Option<HWND> {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.ok()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    /// Which taskbar this describes. Explorer makes a new one when it restarts.
    pub window: isize,
    /// Physical pixels per logical pixel.
    pub scale: f64,
    pub height_px: i32,
    /// In logical pixels.
    pub taskbar: Taskbar,
}

/// Scans the taskbar on its own thread: it can take a while to answer.
pub struct Scanner {
    requests: Sender<()>,
}

impl Scanner {
    pub fn start(publish: impl Fn(Geometry) + Send + 'static) -> Self {
        let (requests, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            if let Err(error) = scan_loop(&receiver, publish) {
                log!("scanning the taskbar failed: {error}");
            }
        });
        Self { requests }
    }

    pub fn request(&self) {
        // Fails only if the thread has ended, when no scan is possible.
        let _ = self.requests.send(());
    }

    pub fn sender(&self) -> Sender<()> {
        self.requests.clone()
    }
}

fn scan_loop(requests: &Receiver<()>, publish: impl Fn(Geometry)) -> Result<()> {
    let automation: IUIAutomation = unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?
    };
    let mut last = None;
    loop {
        let started = Instant::now();
        match find().map(|window| scan(&automation, window)) {
            Some(Ok(geometry)) => {
                log!(
                    "scan took {:.0} ms",
                    started.elapsed().as_secs_f64() * 1000.0
                );
                if last.as_ref() != Some(&geometry) {
                    log!("taskbar changed: {geometry:?}");
                    last = Some(geometry.clone());
                    publish(geometry);
                }
            }
            // Keep the last known positions rather than guess that it's empty.
            Some(Err(error)) => log!("taskbar scan failed: {error}"),
            None => last = None,
        }
        match requests.recv_timeout(RESCAN) {
            Ok(()) => {
                // Wait for the taskbar's own animation to stop, but not for long.
                let limit = Instant::now() + SETTLE * 5;
                while Instant::now() < limit && requests.recv_timeout(SETTLE).is_ok() {}
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

fn scan(automation: &IUIAutomation, window: HWND) -> Result<Geometry> {
    let mut bar = RECT::default();
    let mut found: Vec<RECT> = Vec::new();
    unsafe {
        GetWindowRect(window, &mut bar)?;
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
            if is_obstacle(&class, &id, kind) {
                found.push(element.CachedBoundingRectangle()?);
            }
        }
        // The tray's own window also covers the space between its icons.
        if let Ok(tray) = FindWindowExW(Some(window), None, w!("TrayNotifyWnd"), None) {
            let mut rect = RECT::default();
            if IsWindowVisible(tray).as_bool() && GetWindowRect(tray, &mut rect).is_ok() {
                found.push(rect);
            }
        }
        let scale = f64::from(GetDpiForWindow(window)) / 96.0;
        Ok(Geometry {
            window: window.0 as isize,
            scale,
            height_px: bar.bottom - bar.top,
            taskbar: Taskbar {
                width: f64::from(bar.right - bar.left) / scale,
                height: f64::from(bar.bottom - bar.top) / scale,
                occupied: merge(found, bar)
                    .into_iter()
                    .map(|(left, right)| Interval {
                        left: f64::from(left - bar.left) / scale,
                        right: f64::from(right - bar.left) / scale,
                    })
                    .collect(),
            },
        })
    }
}

fn is_obstacle(class: &str, id: &str, kind: UIA_CONTROLTYPE_ID) -> bool {
    if class == "Taskbar.TaskbarFrameAutomationPeer" {
        return false; // The whole bar.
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

/// Joins overlapping rectangles, keeping those that are on the taskbar.
fn merge(mut rects: Vec<RECT>, bar: RECT) -> Vec<(i32, i32)> {
    rects.retain(|r| {
        r.right > r.left
            && r.bottom > r.top
            && r.left < bar.right
            && r.right > bar.left
            && r.top < bar.bottom
            && r.bottom > bar.top
    });
    rects.sort_by_key(|r| r.left);
    let mut merged: Vec<(i32, i32)> = Vec::new();
    for rect in rects {
        match merged.last_mut() {
            Some((_, right)) if rect.left <= *right => *right = (*right).max(rect.right),
            _ => merged.push((rect.left, rect.right)),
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
        Theme {
            light: light != 0,
            high_contrast: active.then(|| HighContrast {
                window_text: system_color(COLOR_WINDOWTEXT),
                hotlight: system_color(COLOR_HOTLIGHT),
                highlight: system_color(COLOR_HIGHLIGHT),
            }),
        }
    }
}

fn system_color(index: SYS_COLOR_INDEX) -> Color {
    let value = unsafe { GetSysColor(index) };
    Color::rgb(value as u8, (value >> 8) as u8, (value >> 16) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, right: i32) -> RECT {
        RECT {
            left,
            top: 1140,
            right,
            bottom: 1200,
        }
    }

    #[test]
    fn merges_and_drops_unusable_rectangles() {
        let bar = rect(0, 1920);
        let mut above = rect(100, 200);
        (above.top, above.bottom) = (1000, 1100);
        let rects = vec![
            rect(933, 988),
            rect(877, 932),
            rect(980, 1043),
            rect(5, 5),
            above,
            rect(2000, 2100),
        ];
        assert_eq!(merge(rects, bar), [(877, 932), (933, 1043)]);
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
        assert!(!is_obstacle(
            "Taskbar.TaskbarFrameAutomationPeer",
            "TaskbarFrame",
            text
        ));
    }
}
