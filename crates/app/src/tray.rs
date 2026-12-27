//! The icon in the notification area, and its menu.
//!
//! It has its own thread. The widget's thread shares input handling with
//! Explorer, so an open menu there could hold up the whole taskbar.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread::JoinHandle;

use windows::core::{w, Result, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{log, settings_window, startup, taskbar, widget};

const CLASS: PCWSTR = w!("BarometerTray");
const ICON_EVENT: u32 = WM_APP + 1;
/// Whether the widget has no room, as the first parameter.
const NO_ROOM: u32 = WM_APP + 2;
const RETRY: usize = 1;
/// The number build.rs gives the program's own icon.
const ICON_RESOURCE: usize = 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

const OPEN_SETTINGS: usize = 1;
const TOGGLE_STARTUP: usize = 2;
const EXIT: usize = 3;
const MOVE: usize = 4;

struct State {
    /// The widget's hidden window. Closing it ends the app.
    control: isize,
    config: PathBuf,
    instance: HINSTANCE,
    taskbar_created: u32,
    icon: HICON,
    no_room: bool,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub struct Tray {
    window: isize,
    thread: Option<JoinHandle<()>>,
}

impl Tray {
    pub fn start(control: HWND, config: PathBuf) -> Self {
        let control = control.0 as isize;
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            if let Err(error) = run(control, config, &sender) {
                log!("no tray icon: {error}");
            }
        });
        Self {
            window: receiver.recv().unwrap_or_default(),
            thread: Some(thread),
        }
    }

    pub fn link(&self) -> TrayLink {
        TrayLink(self.window)
    }
}

/// Reaches the icon from the widget's thread.
#[derive(Clone, Copy)]
pub struct TrayLink(isize);

impl TrayLink {
    pub fn tell_no_room(self, no_room: bool) {
        let window = Some(HWND(self.0 as *mut _));
        let value = WPARAM(usize::from(no_room));
        // Fails if there is no icon, which leaves nothing to tell.
        let _ = unsafe { PostMessageW(window, NO_ROOM, value, LPARAM(0)) };
    }
}

impl Drop for Tray {
    /// Removes the icon. Otherwise it stays until the pointer passes over it.
    fn drop(&mut self) {
        if self.window != 0 {
            let window = HWND(self.window as *mut _);
            let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(control: isize, config: PathBuf, started: &mpsc::Sender<isize>) -> Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        });
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        STATE.set(Some(State {
            control,
            config,
            instance,
            taskbar_created,
            icon: HICON::default(),
            no_room: false,
        }));
        // Top level, because only those hear about a new taskbar.
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            w!("barometer"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        let _ = started.send(window.0 as isize);
        follow_dark_mode();
        add_icon(window);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

/// Classic menus are white even in dark mode unless a program asks. Windows
/// offers no documented way, so this quietly does nothing if it's missing.
unsafe fn follow_dark_mode() {
    const SET_PREFERRED_APP_MODE: usize = 135;
    const ALLOW_DARK: i32 = 1;
    let Ok(theme) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else {
        return;
    };
    if let Some(set_mode) = GetProcAddress(theme, PCSTR(SET_PREFERRED_APP_MODE as *const u8)) {
        let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
        set_mode(ALLOW_DARK);
    }
}

fn describe(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        ..Default::default()
    }
}

unsafe fn add_icon(window: HWND) {
    let dpi = taskbar::find().map_or(96, |bar| GetDpiForWindow(bar));
    let size = GetSystemMetricsForDpi(SM_CXSMICON, dpi);
    let icon = STATE.with_borrow_mut(|state| {
        let state = state.as_mut()?;
        let name = PCWSTR(ICON_RESOURCE as *const u16);
        let loaded = LoadImageW(
            Some(state.instance),
            name,
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        );
        let new = HICON(loaded.ok()?.0);
        let old = std::mem::replace(&mut state.icon, new);
        Some((new, old))
    });
    let mut data = describe(window);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = ICON_EVENT;
    data.hIcon = icon.map_or(HICON::default(), |(new, _)| new);
    set_tip(&mut data);
    // Clears one left over from before, which would make adding fail.
    let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    if Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        let _ = KillTimer(Some(window), RETRY);
    } else {
        // While signing in, the taskbar may not be ready yet.
        log!("tray icon not accepted, trying again");
        SetTimer(Some(window), RETRY, 2000, None);
    }
    if let Some((_, old)) = icon.filter(|(_, old)| !old.is_invalid()) {
        let _ = DestroyIcon(old);
    }
}

/// The words shown when the pointer rests on the icon.
fn set_tip(data: &mut NOTIFYICONDATAW) {
    let no_room = STATE.with_borrow(|state| state.as_ref().is_some_and(|s| s.no_room));
    let text = if no_room {
        "barometer: no room, so the widget is hidden"
    } else {
        "barometer"
    };
    for (slot, letter) in data.szTip.iter_mut().zip(text.encode_utf16()) {
        *slot = letter;
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        ICON_EVENT => match l.0 as u32 & 0xffff {
            NIN_SELECT | NIN_KEYSELECT => open_settings(),
            WM_CONTEXTMENU => {
                let x = i32::from(w.0 as u16 as i16);
                let y = i32::from((w.0 >> 16) as u16 as i16);
                show_menu(window, x, y);
            }
            _ => {}
        },
        WM_TIMER | WM_DISPLAYCHANGE => add_icon(window),
        NO_ROOM => {
            STATE.with_borrow_mut(|state| {
                if let Some(state) = state {
                    state.no_room = w.0 != 0;
                }
            });
            let mut data = describe(window);
            data.uFlags = NIF_TIP | NIF_SHOWTIP;
            set_tip(&mut data);
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
        WM_CLOSE => {
            let _ = Shell_NotifyIconW(NIM_DELETE, &describe(window));
            let _ = DestroyWindow(window);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => {
            let created = STATE.with_borrow(|s| s.as_ref().map(|s| s.taskbar_created));
            if message != 0 && created == Some(message) {
                add_icon(window);
            } else {
                return DefWindowProcW(window, message, w, l);
            }
        }
    }
    LRESULT(0)
}

fn config() -> PathBuf {
    STATE.with_borrow(|state| {
        state
            .as_ref()
            .map(|state| state.config.clone())
            .unwrap_or_default()
    })
}

fn open_settings() {
    if let Err(error) = settings_window::open(&config()) {
        log!("settings could not open: {error}");
    }
}

unsafe fn show_menu(window: HWND, x: i32, y: i32) {
    let config = config();
    let starts = startup::enabled(&config);
    let Ok(menu) = CreatePopupMenu() else { return };
    let check = if starts { MF_CHECKED } else { MF_UNCHECKED };
    let _ = AppendMenuW(menu, MF_STRING, OPEN_SETTINGS, w!("&Settings"));
    let _ = SetMenuDefaultItem(menu, OPEN_SETTINGS as u32, 0);
    let _ = AppendMenuW(menu, MF_STRING, MOVE, w!("&Move widget"));
    let _ = AppendMenuW(
        menu,
        MF_STRING | check,
        TOGGLE_STARTUP,
        w!("Start with &Windows"),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, EXIT, w!("E&xit"));
    // Without this the menu stays open when clicking elsewhere.
    let _ = SetForegroundWindow(window);
    // Windows turns it around where it would leave the screen.
    let chosen = TrackPopupMenuEx(
        menu,
        (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN).0,
        x,
        y,
        window,
        None,
    );
    let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
    match chosen.0 as usize {
        OPEN_SETTINGS => open_settings(),
        MOVE => tell_widget(widget::START_MOVING),
        TOGGLE_STARTUP => {
            if let Err(error) = startup::set(&config, !starts) {
                log!("could not change startup: {error}");
            }
        }
        EXIT => tell_widget(WM_CLOSE),
        _ => {}
    }
}

unsafe fn tell_widget(message: u32) {
    let control = STATE.with_borrow(|s| s.as_ref().map_or(0, |s| s.control));
    let control = HWND(control as *mut _);
    let _ = PostMessageW(Some(control), message, WPARAM(0), LPARAM(0));
}
