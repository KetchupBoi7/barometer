//! The monitors, and the taskbar on each.

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    handle: isize,
    /// Counted as the mod does: the primary one is 1, and the rest follow from
    /// left to right.
    pub number: i32,
    /// The device path. It stays the same when Windows renumbers monitors.
    pub path: String,
    pub bounds: RECT,
    /// Without the taskbar.
    pub work: RECT,
    /// Physical pixels per logical pixel.
    pub scale: f64,
}

/// A taskbar and its monitor.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub window: isize,
    pub monitor: Monitor,
}

/// All monitors, the primary one first.
pub fn all() -> Vec<Monitor> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let list = &mut *(list.0 as *mut Vec<(bool, Monitor)>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(monitor, (&raw mut info).cast()).as_bool() {
            list.push((
                info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                Monitor {
                    handle: monitor.0 as isize,
                    number: 0,
                    path: device_path(&info.szDevice),
                    bounds: info.monitorInfo.rcMonitor,
                    work: info.monitorInfo.rcWork,
                    scale: scale(monitor),
                },
            ));
        }
        true.into()
    }
    let mut list: Vec<(bool, Monitor)> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM((&raw mut list) as isize)) };
    list.sort_by_key(|(primary, monitor)| (!primary, monitor.bounds.left, monitor.bounds.top));
    let numbered = list.into_iter().zip(1..);
    numbered
        .map(|((_, monitor), number)| Monitor { number, ..monitor })
        .collect()
}

fn scale(monitor: HMONITOR) -> f64 {
    let (mut dpi, mut same) = (0, 0);
    let known = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same) };
    if known.is_ok() && dpi > 0 {
        f64::from(dpi) / 96.0
    } else {
        1.0
    }
}

unsafe fn device_path(name: &[u16; 32]) -> String {
    const GET_DEVICE_INTERFACE_NAME: u32 = 1;
    let mut device = DISPLAY_DEVICEW {
        cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    let name = PCWSTR(name.as_ptr());
    let found = EnumDisplayDevicesW(name, 0, &mut device, GET_DEVICE_INTERFACE_NAME);
    let path = PCWSTR(device.DeviceID.as_ptr());
    if found.as_bool() && !path.is_empty() {
        path.to_string().unwrap_or_default()
    } else {
        name.to_string().unwrap_or_default()
    }
}

/// The taskbars Explorer shows at the moment, the primary monitor's first.
pub fn bars() -> Vec<Bar> {
    let monitors = all();
    let mut bars = Vec::new();
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut previous = None;
        while let Ok(window) = unsafe { FindWindowExW(None, previous, class, PCWSTR::null()) } {
            previous = Some(window);
            let handle = monitor_of(window).0 as isize;
            if let Some(monitor) = monitors.iter().find(|m| m.handle == handle) {
                bars.push(Bar {
                    window: window.0 as isize,
                    monitor: monitor.clone(),
                });
            }
        }
    }
    bars.sort_by_key(|bar| bar.monitor.number);
    bars
}

fn monitor_of(taskbar: HWND) -> HMONITOR {
    unsafe {
        // Explorer's own note. The position alone can be wrong: a hidden
        // taskbar lies mostly on the monitor next to its own.
        let noted = HMONITOR(GetPropW(taskbar, w!("TaskbarMonitor")).0);
        if noted.is_invalid() {
            MonitorFromWindow(taskbar, MONITOR_DEFAULTTONEAREST)
        } else {
            noted
        }
    }
}

/// How far a point is outside a rectangle, or zero inside it.
pub fn distance(area: &RECT, point: POINT) -> i32 {
    let aside = (area.left - point.x).max(point.x - area.right + 1);
    let above = (area.top - point.y).max(point.y - area.bottom + 1);
    aside.max(above).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_primary_monitor_is_number_one() {
        let monitors = all();
        assert!(!monitors.is_empty());
        for (monitor, number) in monitors.iter().zip(1..) {
            assert_eq!(monitor.number, number);
            assert!(!monitor.path.is_empty());
            assert!((0.9..=5.1).contains(&monitor.scale));
            assert!(monitor.work.right <= monitor.bounds.right);
        }
        // Windows puts the primary monitor's corner at zero.
        let first = monitors[0].bounds;
        assert_eq!((first.left, first.top), (0, 0));
    }

    #[test]
    fn measures_the_distance_to_an_area() {
        let area = RECT {
            left: 10,
            top: 20,
            right: 30,
            bottom: 40,
        };
        let from = |x, y| distance(&area, POINT { x, y });
        assert_eq!((from(10, 20), from(29, 39)), (0, 0));
        assert_eq!((from(5, 30), from(30, 30), from(20, 50)), (5, 1, 11));
    }
}
