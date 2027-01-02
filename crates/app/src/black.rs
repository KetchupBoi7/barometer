//! Turns every screen black while the PC goes on working, until somebody
//! touches the mouse or the keyboard.
//!
//! Each screen gets a black window above everything else. These have a thread of
//! their own, because the widget's thread shares input handling with Explorer.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_TRANSITIONS_FORCEDISABLED,
};
use windows::Win32::Graphics::Gdi::{GetStockObject, BLACK_BRUSH, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::wake::{Keys, Look, Wake};

use crate::awake::{sleeps_with_its_screens, Awake, Holder};
use crate::{log, monitors, note, presence};

const CLASS: PCWSTR = w!("BarometerBlack");
/// Milliseconds between two looks at the mouse and the keyboard.
const LOOK: u32 = 50;
/// How often the windows get above whatever appeared meanwhile, and follow a
/// screen that came or went.
const RAISE: Duration = Duration::from_millis(500);
/// A key that stays down must not keep the screens black.
const RELEASE: Duration = Duration::from_secs(1);
/// The screens go off again if something other than the user switched them on.
const OFF_AGAIN: u32 = 5_000;

static ON: AtomicBool = AtomicBool::new(false);
static END: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// One of the windows got a key, a click or a turn of the wheel.
    static PRESSED: Cell<bool> = const { Cell::new(false) };
}

pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Turns the screens black, or brings them back. With `off`, they are also
/// switched off.
pub fn toggle(off: bool) {
    if ON.swap(true, Ordering::AcqRel) {
        END.store(true, Ordering::Release);
        return;
    }
    END.store(false, Ordering::Release);
    std::thread::spawn(move || {
        note!("the screens turn black");
        let result = run(off && !(sleeps_with_its_screens() && presence::on_battery()));
        ON.store(false, Ordering::Release);
        match result {
            Ok(()) => note!("the screens are back"),
            Err(error) => note!("the screens could not turn black: {error}"),
        }
    });
}

/// The black windows, which go when this does.
struct Curtain {
    instance: HINSTANCE,
    areas: Vec<RECT>,
    windows: Vec<HWND>,
}

impl Drop for Curtain {
    fn drop(&mut self) {
        for window in self.windows.drain(..) {
            let _ = unsafe { DestroyWindow(window) };
        }
    }
}

impl Curtain {
    /// Covers every screen there is now.
    fn cover(&mut self) -> Result<()> {
        let areas: Vec<RECT> = monitors::all().iter().map(|m| m.bounds).collect();
        if areas == self.areas || areas.is_empty() {
            return Ok(());
        }
        let old = std::mem::take(&mut self.windows);
        for area in &areas {
            self.windows.push(self.window(area)?);
        }
        self.areas = areas;
        for window in old {
            let _ = unsafe { DestroyWindow(window) };
        }
        if let Some(first) = self.windows.first() {
            // Then keys don't reach the program underneath.
            let _ = unsafe { SetForegroundWindow(*first) };
        }
        Ok(())
    }

    fn window(&self, area: &RECT) -> Result<HWND> {
        unsafe {
            let window = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                CLASS,
                w!("barometer"),
                WS_POPUP,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                None,
                None,
                Some(self.instance),
                None,
            )?;
            let at_once = windows::core::BOOL::from(true);
            let _ = DwmSetWindowAttribute(
                window,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&raw const at_once).cast(),
                size_of_val(&at_once) as u32,
            );
            let _ = ShowWindow(window, SW_SHOW);
            Ok(window)
        }
    }

    fn raise(&self) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        for window in &self.windows {
            let _ = unsafe { SetWindowPos(*window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) };
        }
    }

    fn switch_off(&self) {
        const OFF: LPARAM = LPARAM(2);
        if let Some(first) = self.windows.first() {
            let what = WPARAM(SC_MONITORPOWER as usize);
            unsafe { DefWindowProcW(*first, WM_SYSCOMMAND, what, OFF) };
        }
    }
}

fn run(off: bool) -> Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        // Fails the second time, when it is there already.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: CLASS,
            ..Default::default()
        });
        let mut awake = Holder::default();
        awake.hold(Awake::Pc);
        let before = GetForegroundWindow();
        let mut curtain = Curtain {
            instance,
            areas: Vec::new(),
            windows: Vec::new(),
        };
        curtain.cover()?;
        let mut keys = Keys::new(key_state);
        let start = Instant::now();
        let mut raised = start;
        let mut wake = Wake::default();
        let mut switched_off = None;
        let timer = SetTimer(None, 0, LOOK, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if message.message != WM_TIMER || !message.hwnd.is_invalid() {
                DispatchMessageW(&message);
                continue;
            }
            if END.load(Ordering::Acquire) {
                break;
            }
            let (input, quiet) = last_input();
            let pressed = keys.look(key_state) | PRESSED.take();
            let mut pointer = POINT::default();
            let _ = GetCursorPos(&mut pointer);
            let now = Look {
                elapsed: start.elapsed().as_millis() as u64,
                quiet,
                pointer: (pointer.x, pointer.y),
                pressed,
            };
            if wake.look(now) {
                log!("somebody is there: {now:?}");
                break;
            }
            if raised.elapsed() >= RAISE {
                raised = Instant::now();
                curtain.cover()?;
                curtain.raise();
            }
            let again = switched_off.is_none_or(|seen| seen != input && quiet >= OFF_AGAIN);
            if off && wake.is_ready() && again {
                switched_off = Some(input);
                curtain.switch_off();
            }
        }
        let _ = KillTimer(None, timer);
        // The program underneath would get the end of this click or key.
        let end = Instant::now();
        while keys.any_held() && end.elapsed() < RELEASE {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
            std::thread::sleep(Duration::from_millis(10));
            keys.look(key_state);
        }
        let in_front = curtain.windows.contains(&GetForegroundWindow());
        if in_front {
            let next = next_in_front(before);
            log!(
                "{} was in front, {} is next",
                class_of(before),
                class_of(next)
            );
            let _ = SetForegroundWindow(next);
        }
    }
    Ok(())
}

/// Who gets the keys when the screens are back. Windows would choose the taskbar
/// at times, and one that hides itself stays while it has them.
fn next_in_front(before: HWND) -> HWND {
    unsafe {
        // The menu of the widget, for one, is gone by now.
        if IsWindowVisible(before).as_bool() && !class_of(before).ends_with("TrayWnd") {
            return before;
        }
        let mut next = GetTopWindow(None);
        while let Ok(window) = next {
            if is_app(window) {
                return window;
            }
            next = GetWindow(window, GW_HWNDNEXT);
        }
        // The desktop.
        GetShellWindow()
    }
}

fn is_app(window: HWND) -> bool {
    unsafe {
        let style = WINDOW_EX_STYLE(GetWindowLongPtrW(window, GWL_EXSTYLE) as u32);
        let mut hidden = 0_u32;
        // Also true for windows on another virtual desktop.
        let _ = DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut hidden).cast(),
            size_of_val(&hidden) as u32,
        );
        IsWindowVisible(window).as_bool()
            && !IsIconic(window).as_bool()
            && style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) == WINDOW_EX_STYLE(0)
            && GetWindowTextLengthW(window) > 0
            && hidden == 0
    }
}

fn class_of(window: HWND) -> String {
    let mut name = [0; 64];
    let length = unsafe { GetClassNameW(window, &mut name) };
    String::from_utf16_lossy(&name[..length.max(0) as usize])
}

/// When the last input was, in Windows' own time, and how long ago.
fn last_input() -> (u32, u32) {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let _ = GetLastInputInfo(&mut last);
        // Both start again after 49 days.
        (last.dwTime, GetTickCount().wrapping_sub(last.dwTime))
    }
}

/// Also while another window gets the keys.
fn key_state(key: u8) -> u16 {
    unsafe { GetAsyncKeyState(key.into()) as u16 }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        // One that is held repeats.
        WM_KEYDOWN | WM_SYSKEYDOWN if l.0 & (1 << 30) != 0 => {}
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
        | WM_XBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL => PRESSED.set(true),
        WM_SETCURSOR => {
            SetCursor(None);
            return LRESULT(1);
        }
        // Alt+F4 and the screen saver. Any key brings the screens back anyway.
        WM_CLOSE | WM_SYSCOMMAND => {}
        _ => return DefWindowProcW(window, message, w, l),
    }
    LRESULT(0)
}
