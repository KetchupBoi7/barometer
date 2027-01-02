//! The widgets on the taskbars, or anywhere on a screen.
//!
//! Each window on a taskbar is a child of that taskbar's own window, so it
//! moves and hides with it. Windows then shares input handling between Explorer
//! and this thread, which means this thread must never wait for anything slow.

mod actions;
mod blur;
mod mouse;
mod mover;
mod view;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use windows::core::{w, Result, GUID, HSTRING, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{RegisterPowerSettingNotification, POWERBROADCAST_SETTING};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::action::Action;
use barometer_core::color::{Palette, Theme};
use barometer_core::config::{Config, Scope, Surroundings};
use barometer_core::format;
use barometer_core::hotkey::Hotkey;
use barometer_core::lang::{self, fill, tr};
use barometer_core::layout::{FontMetrics, Layout};
use barometer_core::metrics::{stale_after, Snapshot};
use barometer_core::placement::{self, Interval, Placement, Preferred, Spot};
use barometer_core::positions::{Places, Positions};
use barometer_core::reading::Reading;
use barometer_core::record::Session;
use barometer_core::rules::{Engine, Situation};
use barometer_core::settings::{Background, LayoutMode, Settings, TrayLook};
use barometer_core::state::WidgetState;

use crate::awake::Holder;
use crate::chronicle::Chronicle;
use crate::instance::{self, CONTROL_CLASS};
use crate::links::Links;
use crate::monitors::{self, Bar, Monitor};
use crate::panel::{Panel, PanelLink};
use crate::presence::{self, Observer, Presence};
use crate::render::{Around, Font, Renderer};
use crate::sensors::{Needs, Worker};
use crate::taskbar::{self, Geometry, Request, Scanner, Update};
use crate::tray::{Icon, Message, Status as TrayStatus, Tray, TrayLink};
use crate::{clock, journal, log, note, store, voice};
use mouse::Mouse;
use mover::Mover;
pub use view::{show_surface, Fade};
use view::{Ground, Placed, View};

const NEW_SAMPLE: u32 = WM_APP + 1;
const NEW_UPDATE: u32 = WM_APP + 2;
const REFRESH_THEME: u32 = WM_APP + 3;
const NEW_TASKBAR: u32 = WM_APP + 4;
/// Sent by the settings window after it saved.
const RELOAD: u32 = WM_APP + 5;
const NEW_SETTINGS: u32 = WM_APP + 6;
/// Another window became active while the widget was being moved.
const MOVE_LEFT: u32 = WM_APP + 8;
/// Answered with the `STATUS_` values below.
const ASK_STATUS: u32 = WM_APP + 9;
const NEW_ORDER: u32 = WM_APP + 10;
/// The user closed the big panel.
const PANEL_CLOSED: u32 = WM_APP + 11;
/// The first parameter is whether the screen is on.
const SCREEN: u32 = WM_APP + 12;

/// Fires when readings should have arrived but didn't.
const WATCHDOG: usize = 1;
/// The mouse has rested on a widget.
const HOVER: usize = 2;
/// No second click followed the first one.
const CLICK: usize = 3;
const ANIMATE: usize = 4;
/// Time to go back to the first view.
const FIRST_VIEW: usize = 5;
/// A taskbar should have been found by now.
const FALLBACK: usize = 6;
/// A taskbar that took no widget could take it now.
const REFUSED: usize = 7;

const MOVE_KEY: i32 = 1;
const HIDE_KEY: i32 = 2;
const VIEW_KEY: i32 = 3;
const AWAKE_KEY: i32 = 4;
const BLACK_KEY: i32 = 5;

const STATUS_RUNNING: usize = 1;
const STATUS_HOTKEY_TAKEN: usize = 2;
const STATUS_NO_ROOM: usize = 4;
const STATUS_HIDDEN: usize = 8;
const STATUS_FALLBACK: usize = 16;

/// Marks a message from another barometer.
const COMMAND: usize = 0xBA20;
/// Whatever takes longer than this is worth knowing about.
const SLOW: Duration = Duration::from_millis(250);

/// Explorer gets this long to show a taskbar that can be used.
const PATIENCE: Duration = Duration::from_secs(10);
/// Milliseconds until a taskbar that took no widget is asked again, and the
/// same while the widget floats instead.
const ASK_AGAIN: u32 = 500;
const ASK_LATER: u32 = 2000;
/// Milliseconds between two pictures.
const FADING: u32 = 16;
const MOVING: u32 = 66;
const MOVING_SLOWLY: u32 = 160;

thread_local! {
    static WIDGET: RefCell<Option<Widget>> = const { RefCell::new(None) };
    /// The hidden window that receives everything.
    static CONTROL: Cell<isize> = const { Cell::new(0) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static STATUS: Cell<usize> = const { Cell::new(STATUS_RUNNING) };
    static WATCHED: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    static SCAN: RefCell<Option<Sender<Request>>> = const { RefCell::new(None) };
    /// For what other programs want, however busy the widget is.
    static ORDERS: RefCell<Option<Sender<Order>>> = const { RefCell::new(None) };
}

/// What a thread read from the disk.
struct Loaded {
    config: Config,
    places: Places,
    /// The profile chosen in the menu.
    profile: String,
}

impl Loaded {
    fn read(path: &Path) -> (Self, Vec<String>) {
        let (config, problems) = store::load(path);
        let loaded = Self {
            places: store::load_places(path, &config),
            profile: store::load_notes(path).profile,
            config,
        };
        (loaded, problems)
    }
}

/// What the thread with the sensors has to say.
struct Sample {
    snapshot: Snapshot,
    presence: Presence,
    /// A game that has just ended.
    session: Option<Session>,
}

/// What the tray menu or another program wants.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Do(Action),
    ShowView(usize),
    /// An empty name lets barometer choose.
    UseProfile(String),
}

struct Widget {
    path: PathBuf,
    config: Config,
    /// What counts for everything, with the profile that is active.
    settings: Settings,
    places: Places,
    loaded: (Sender<Loaded>, Receiver<Loaded>),
    state: WidgetState,
    renderer: Renderer,
    control: HWND,
    instance: HINSTANCE,
    samples: Receiver<Sample>,
    updates: Receiver<Update>,
    orders: (Sender<Order>, Receiver<Order>),
    scanner: Scanner,
    worker: Worker,
    needs: Needs,
    tray: TrayLink,
    panel: PanelLink,
    theme: Theme,
    screens: Vec<Monitor>,
    bars: Vec<Bar>,
    geometries: HashMap<isize, Geometry>,
    /// Floats, because no taskbar can be used.
    fallback: bool,
    refusal: Option<Refusal>,
    views: Vec<View>,
    events: Option<Events>,
    mover: Option<Mover>,
    mouse: Mouse,
    keys_taken: bool,
    presence: Presence,
    /// The active one.
    profile: String,
    /// The one from the menu, which stays until another is chosen there.
    chosen_profile: String,
    /// The view of each widget that isn't at its first one.
    shown_views: HashMap<String, usize>,
    hidden: bool,
    screen_off: bool,
    engine: Engine,
    awake: Holder,
    /// Milliseconds between two pictures, or 0 without a timer.
    pace: u32,
}

/// Taskbars that took no widget. Windows lets nothing new onto them while the
/// Start menu is open, and never a program with fewer rights than Explorer.
struct Refusal {
    since: Instant,
    bars: Vec<isize>,
}

/// Reports what moves inside Explorer's process.
struct Events {
    process: u32,
    hook: HWINEVENTHOOK,
}

impl Drop for Events {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWinEvent(self.hook) };
    }
}

/// Lets another thread wake this one.
#[derive(Clone, Copy)]
pub struct Notify(isize);

impl Notify {
    pub fn post(self, message: u32) {
        // Fails only while shutting down.
        let _ =
            unsafe { PostMessageW(Some(HWND(self.0 as *mut _)), message, WPARAM(0), LPARAM(0)) };
    }
}

/// Reaches a widget from other threads of the same program.
#[derive(Clone)]
pub struct WidgetLink {
    notify: Notify,
    orders: Sender<Order>,
}

impl WidgetLink {
    pub fn send(&self, order: Order) {
        let _ = self.orders.send(order);
        self.notify.post(NEW_ORDER);
    }

    pub fn close(&self) {
        self.notify.post(WM_CLOSE);
    }

    /// The settings file has changed.
    pub fn reload(&self) {
        self.notify.post(RELOAD);
    }

    pub fn panel_closed(&self) {
        self.notify.post(PANEL_CLOSED);
    }
}

/// Tells a running widget that the settings file changed.
pub fn notify_saved(config: &Path) {
    if let Some(control) = instance::find(config) {
        Notify(control.0 as isize).post(RELOAD);
    }
}

/// Lets a running widget do something, or says why that can't be.
pub fn command(config: &Path, action: &Action) -> std::result::Result<(), &'static str> {
    /// Explorer can hold it up for a while, for example.
    const PATIENCE: u32 = 10_000;
    let control = instance::find(config).ok_or("barometer isn't running")?;
    let text = action.to_string();
    let data = COPYDATASTRUCT {
        dwData: COMMAND,
        cbData: text.len() as u32,
        lpData: text.as_ptr() as *mut _,
    };
    let mut answer = 0;
    let delivered = unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(control, Some(&mut process));
        // Otherwise the keys would stay with the window in use.
        let _ = AllowSetForegroundWindow(process);
        SendMessageTimeoutW(
            control,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM((&raw const data) as isize),
            SMTO_ABORTIFHUNG,
            PATIENCE,
            Some(&mut answer),
        )
    };
    match (delivered.0, answer) {
        (0, _) => Err("barometer is running, but doesn't answer"),
        (_, 1) => Ok(()),
        _ => Err("barometer doesn't do that"),
    }
}

/// The same from a window, which must not wait for the answer.
pub fn send_command(config: &Path, action: Action) {
    let config = config.to_path_buf();
    std::thread::spawn(move || {
        if let Err(problem) = command(&config, &action) {
            note!("{action}: {problem}");
        }
    });
}

/// Closes a running widget if it is one of these files. Returns whether it did,
/// once its process is gone.
pub fn close(config: &Path, programs: &[&Path]) -> bool {
    const PATIENCE: u32 = 10_000;
    let Some(control) = instance::find(config) else {
        return false;
    };
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(control, Some(&mut process));
        let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
        let Ok(process) = OpenProcess(access, false, process) else {
            return false;
        };
        let mut name = [0u16; 1024];
        let mut length = name.len() as u32;
        let buffer = PWSTR(name.as_mut_ptr());
        let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buffer, &mut length);
        // The same file can be written in several ways.
        let running = PathBuf::from(String::from_utf16_lossy(&name[..length as usize]));
        let running = running.canonicalize().ok().filter(|_| named.is_ok());
        let ours = running.is_some()
            && programs
                .iter()
                .any(|program| program.canonicalize().ok() == running);
        let closed = ours && {
            Notify(control.0 as isize).post(WM_CLOSE);
            WaitForSingleObject(process, PATIENCE) == WAIT_OBJECT_0
        };
        let _ = CloseHandle(process);
        closed
    }
}

/// How a running widget is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Status {
    pub hotkey_taken: bool,
    /// Nothing is shown, because there is no room for it.
    pub no_room: bool,
    pub hidden: bool,
    /// It floats, because the taskbar can't be used.
    pub fallback: bool,
}

/// `None` when no widget is running.
pub fn status(config: &Path) -> Option<Status> {
    let control = instance::find(config)?;
    let mut answer = 0;
    unsafe {
        SendMessageTimeoutW(
            control,
            ASK_STATUS,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            100,
            Some(&mut answer),
        );
    }
    // A busy widget doesn't answer in time, but it is running.
    Some(Status {
        hotkey_taken: answer & STATUS_HOTKEY_TAKEN != 0,
        no_room: answer & STATUS_NO_ROOM != 0,
        hidden: answer & STATUS_HIDDEN != 0,
        fallback: answer & STATUS_FALLBACK != 0,
    })
}

pub fn run(path: PathBuf) -> Result<()> {
    let (loaded, problems) = Loaded::read(&path);
    journal::keep(&path, loaded.config.base.keep_log);
    note!("barometer {} starts", crate::update::VERSION);
    for problem in problems {
        note!("settings: {problem}");
    }
    lang::choose(voice::language(loaded.config.base.language));
    let orders = mpsc::channel();
    ORDERS.set(Some(orders.0.clone()));
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        for (name, procedure) in [
            (
                view::CLASS,
                mouse::view_proc as unsafe extern "system" fn(_, _, _, _) -> _,
            ),
            (CONTROL_CLASS, control_proc),
            (mover::CLASS, mover::frame_proc),
        ] {
            RegisterClassW(&WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: name,
                ..Default::default()
            });
        }
        // Explorer announces a new taskbar to every top-level window. This one
        // is never shown.
        TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let control = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CONTROL_CLASS,
            &HSTRING::from(instance::title(&path)),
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
        CONTROL.set(control.0 as isize);
        // Windows tells when the screen goes off or comes back.
        const DISPLAY: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);
        let handle = HANDLE(control.0);
        let _ = RegisterPowerSettingNotification(handle, &DISPLAY, DEVICE_NOTIFY_WINDOW_HANDLE);

        let notify = Notify(control.0 as isize);
        let link = WidgetLink {
            notify,
            orders: orders.0.clone(),
        };
        let (update_sender, updates) = mpsc::channel();
        let scanner = Scanner::start(move |update| {
            let _ = update_sender.send(update);
            notify.post(NEW_UPDATE);
        });
        SCAN.set(Some(scanner.sender()));
        let settings = loaded.config.base.clone();
        let needs = Needs::new(settings.clone());
        let (worker, samples) = start_worker(&needs, &path, notify);
        let tray = Tray::start(link.clone(), path.clone());
        let panel = Panel::start(link);
        crate::watcher::start(path.clone(), tray.link());
        crate::sync::start(path.clone(), tray.link());
        store::follow(&path, move || notify.post(RELOAD));
        if store::read_config(&path).is_err() {
            notify.post(RELOAD); // Which tells about it.
        }
        let mut widget = Widget {
            state: WidgetState::default(),
            renderer: Renderer::new()?,
            control,
            instance,
            samples,
            updates,
            orders,
            scanner,
            worker,
            needs,
            tray: tray.link(),
            panel: panel.link(),
            theme: taskbar::theme(),
            screens: monitors::all(),
            bars: Vec::new(),
            geometries: HashMap::new(),
            fallback: false,
            refusal: None,
            views: Vec::new(),
            events: None,
            mover: None,
            mouse: Mouse::default(),
            keys_taken: false,
            presence: Presence {
                on_battery: presence::on_battery(),
                ..Presence::default()
            },
            profile: String::new(),
            chosen_profile: loaded.profile,
            shown_views: HashMap::new(),
            hidden: false,
            screen_off: false,
            engine: Engine::default(),
            awake: Holder::default(),
            pace: 0,
            settings,
            places: loaded.places,
            config: loaded.config,
            path,
            loaded: mpsc::channel(),
        };
        SetTimer(Some(control), FALLBACK, PATIENCE.as_millis() as u32, None);
        widget.register_keys();
        widget.recompute()?;
        WIDGET.set(Some(widget));

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            let start = Instant::now();
            DispatchMessageW(&message);
            let took = start.elapsed();
            if took > SLOW {
                let (number, value) = (message.message, message.wParam.0);
                note!("message {number} ({value}) took {} ms", took.as_millis());
            }
        }
        drop(tray);
        drop(panel);
        if let Some(widget) = WIDGET.take() {
            for view in widget.views {
                view.destroy();
            }
        }
        note!("barometer ends");
    }
    Ok(())
}

/// Everything that belongs to a new sample happens on the thread that took it,
/// so that the widget only has to draw.
fn start_worker(needs: &Needs, path: &Path, notify: Notify) -> (Worker, Receiver<Sample>) {
    let (sender, samples) = mpsc::channel();
    let mut observer = Observer::default();
    let mut chronicle = Chronicle::new(path.into());
    let mut links = Links::default();
    let worker = Worker::start(needs.clone(), Some(path.into()), move |snapshot, needs| {
        let presence = observer.look(needs.settings.hide_when_sharing);
        let session = chronicle.add(&snapshot, &needs.settings, presence.game.as_deref());
        links.follow(&snapshot, &needs.settings);
        let _ = sender.send(Sample {
            snapshot,
            presence,
            session,
        });
        notify.post(NEW_SAMPLE);
    });
    (worker, samples)
}

unsafe extern "system" fn control_proc(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    let mut value = w;
    let message = match message {
        m if m != 0 && m == TASKBAR_CREATED.get() => NEW_TASKBAR,
        // Themes, sizes and displays: broadcast to every top-level window.
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => REFRESH_THEME,
        WM_POWERBROADCAST if w.0 as u32 == PBT_POWERSETTINGCHANGE && l.0 != 0 => {
            let setting = &*(l.0 as *const POWERBROADCAST_SETTING);
            value = WPARAM(usize::from(setting.Data[0] != 0));
            SCREEN
        }
        ASK_STATUS => return LRESULT(STATUS.get() as isize),
        WM_COPYDATA => {
            let taken = take_command(l);
            if taken {
                Notify(window.0 as isize).post(NEW_ORDER);
            }
            return LRESULT(isize::from(taken));
        }
        WM_CLOSE => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        other => other,
    };
    if !matches!(message, NEW_SAMPLE..=SCREEN | WM_TIMER | WM_HOTKEY) {
        return DefWindowProcW(window, message, w, l);
    }
    let done = with_widget(|widget| {
        let handled = widget.handle(message, value);
        widget.report();
        handled
    });
    if !done {
        // Windows can deliver a message in the middle of handling another.
        let _ = PostMessageW(Some(window), message, value, LPARAM(0));
    }
    LRESULT(0)
}

/// Another barometer wants something done. Windows can deliver this in the
/// middle of handling another message, so it waits until there is time for it.
unsafe fn take_command(l: LPARAM) -> bool {
    let data = &*(l.0 as *const COPYDATASTRUCT);
    if data.dwData != COMMAND || data.cbData > 4096 || data.lpData.is_null() {
        return false;
    }
    let text = std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize);
    let action = std::str::from_utf8(text).ok().and_then(|t| t.parse().ok());
    // Anybody can send such a message, so it can't start programs.
    let Some(action) = action.filter(|action| !matches!(action, Action::Run(_))) else {
        return false;
    };
    ORDERS.with_borrow(|orders| {
        let orders = orders.as_ref();
        orders.is_some_and(|orders| orders.send(Order::Do(action)).is_ok())
    })
}

/// The number at the beginning, since a tray icon has no room for its unit.
fn short_number(text: &str) -> String {
    let is_part = |c: char| c.is_ascii_digit() || matches!(c, '-' | '.' | ',');
    let number: String = text.chars().take_while(|c| is_part(*c)).collect();
    if number.contains(|c: char| c.is_ascii_digit()) {
        number
    } else {
        "–".into()
    }
}

/// Returns false if the widget is busy with another message.
fn with_widget(action: impl FnOnce(&mut Widget) -> Result<()>) -> bool {
    WIDGET.with(|widget| match widget.try_borrow_mut() {
        Ok(mut widget) => {
            if let Some(widget) = widget.as_mut() {
                if let Err(error) = action(widget) {
                    note!("something failed: {error}");
                }
            }
            true
        }
        Err(_) => false,
    })
}

/// The same for a message about the pointer. Windows can report in the middle of
/// handling another one that somebody else has the pointer now. That has to wait
/// for its turn: otherwise the widget would stay with the pointer.
unsafe fn with_pointer(
    window: HWND,
    message: u32,
    action: impl FnOnce(&mut Widget) -> Result<()>,
) -> LRESULT {
    if !with_widget(action) && message == WM_CAPTURECHANGED {
        let _ = PostMessageW(Some(window), message, WPARAM(0), LPARAM(0));
    }
    LRESULT(0)
}

/// Something in Explorer moved. If it was on a taskbar in use, look again.
unsafe extern "system" fn taskbar_event(
    _: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if window.is_invalid() {
        return;
    }
    let root = GetAncestor(window, GA_ROOT).0 as isize;
    if WATCHED.with_borrow(|watched| watched.contains(&root)) {
        SCAN.with_borrow(|scan| {
            if let Some(scan) = scan {
                let _ = scan.send(Request::Changed(root));
            }
        });
    }
}

impl Widget {
    fn handle(&mut self, message: u32, value: WPARAM) -> Result<()> {
        match message {
            NEW_SAMPLE => self.take_samples()?,
            NEW_UPDATE => {
                while let Ok(update) = self.updates.try_recv() {
                    match update {
                        Update::Bars(bars) => {
                            let exists = |window| bars.iter().any(|bar| bar.window == window);
                            self.geometries.retain(|window, _| exists(*window));
                            self.refusal
                                .take_if(|refusal| !refusal.bars.iter().any(|bar| exists(*bar)));
                            self.bars = bars;
                            self.screens = monitors::all();
                            self.follow_bars()?;
                            self.arrange()?;
                        }
                        Update::Geometry(geometry) => {
                            self.forget_places_on(geometry.window);
                            self.geometries.insert(geometry.window, geometry);
                        }
                    }
                }
                self.check_fallback(false)?;
                self.refresh()?;
            }
            REFRESH_THEME => {
                self.scanner.request(Request::Find);
                let screens = monitors::all();
                if screens != self.screens {
                    self.screens = screens;
                    self.arrange()?;
                }
                let theme = taskbar::theme();
                if theme != self.theme {
                    self.theme = theme;
                }
                self.refresh()?;
            }
            NEW_TASKBAR => self.scanner.request(Request::Find),
            RELOAD => {
                // The disk could be slow, and this thread must not wait.
                let (path, sender) = (self.path.clone(), self.loaded.0.clone());
                let (notify, tray) = (Notify(self.control.0 as isize), self.tray.clone());
                std::thread::spawn(move || {
                    if let Err(problem) = store::read_config(&path) {
                        // Somebody edits it by hand. Better the old settings
                        // than none.
                        note!("settings: {problem}");
                        let text = tr("Nothing changes until line {} is right: {}");
                        tray.notify(Message {
                            title: tr("The settings file can't be read").into(),
                            text: match problem.line {
                                Some(line) => fill(text, &[&line.to_string(), &problem.reason]),
                                None => problem.reason,
                            },
                            opens: Some("app"),
                        });
                        return;
                    }
                    let (loaded, problems) = Loaded::read(&path);
                    for problem in problems {
                        note!("settings: {problem}");
                    }
                    let _ = sender.send(loaded);
                    notify.post(NEW_SETTINGS);
                });
            }
            NEW_SETTINGS => {
                if let Some(loaded) = self.loaded.1.try_iter().last() {
                    self.apply(loaded)?;
                }
            }
            MOVE_LEFT => self.move_left()?,
            NEW_ORDER => {
                while let Ok(order) = self.orders.1.try_recv() {
                    self.obey(order)?;
                }
            }
            PANEL_CLOSED => {
                let closed = self.mouse.details.take();
                self.mouse.closed = closed.map(|window| (window, Instant::now()));
                self.tell_worker();
            }
            SCREEN => {
                self.screen_off = value.0 == 0;
                log!("screen off: {}", self.screen_off);
                self.tell_worker();
            }
            WM_HOTKEY => match value.0 as i32 {
                HIDE_KEY => self.obey(Order::Do(Action::Toggle))?,
                VIEW_KEY => self.obey(Order::Do(Action::NextView))?,
                AWAKE_KEY => self.obey(Order::Do(Action::Awake))?,
                BLACK_KEY => self.obey(Order::Do(Action::BlackScreens))?,
                _ => self.start_moving(None)?,
            },
            WM_TIMER => self.timer(value.0)?,
            _ => {}
        }
        Ok(())
    }

    fn timer(&mut self, id: usize) -> Result<()> {
        match id {
            WATCHDOG => {
                if !self.needs.paused {
                    self.state.expire(&self.settings, Instant::now());
                }
                self.watch();
                self.refresh()
            }
            HOVER => self.rest(),
            CLICK => self.first_click(),
            ANIMATE => {
                self.state.animate(Instant::now());
                self.draw_all()
            }
            FIRST_VIEW => {
                self.stop_timer(FIRST_VIEW);
                self.shown_views.clear();
                self.recompute()
            }
            FALLBACK => {
                self.stop_timer(FALLBACK);
                self.check_fallback(true)
            }
            REFUSED => self.ask_again(),
            _ => Ok(()),
        }
    }

    fn start_timer(&self, id: usize, milliseconds: u32) {
        unsafe { SetTimer(Some(self.control), id, milliseconds, None) };
    }

    fn stop_timer(&self, id: usize) {
        let _ = unsafe { KillTimer(Some(self.control), id) };
    }

    fn take_samples(&mut self) -> Result<()> {
        let mut received = false;
        while let Ok(sample) = self.samples.try_recv() {
            received = true;
            self.state.push(sample.snapshot, &self.settings);
            if let Some(session) = sample.session {
                self.sum_up(&session);
            }
            if sample.presence != self.presence {
                log!("now: {:?}", sample.presence);
                self.presence = sample.presence;
            }
            self.raise_alerts()?;
        }
        if !received {
            return Ok(());
        }
        for view in &mut self.views {
            let budgets = self.state.budgets_for(&view.settings, &view.budgets);
            if budgets != view.budgets {
                view.budgets = budgets;
                view.metrics = None;
                view.forget_place();
            }
        }
        self.watch();
        // A profile can begin or end with what is going on, and with time.
        self.recompute()?;
        self.update_panel();
        self.refresh()
    }

    /// Tells how a game went.
    fn sum_up(&self, session: &Session) {
        let title = fill(
            tr("{}: {} minutes"),
            &[&session.name, &session.minutes.to_string()],
        );
        let lines = session.lines(&self.settings);
        if !lines.is_empty() {
            self.tray.notify(Message {
                title,
                text: lines.join("\n"),
                opens: Some("history"),
            });
        }
    }

    fn raise_alerts(&mut self) -> Result<()> {
        let Some(snapshot) = self.state.latest() else {
            return Ok(());
        };
        let situation = Situation {
            now: Instant::now(),
            minute: clock::now().minute_of_day(),
            in_game: self.presence.game.is_some(),
        };
        let alarms = self.engine.check(&self.settings, snapshot, situation);
        for alarm in alarms {
            note!("alert: {} {}", alarm.title, alarm.text);
            let sounds = !alarm.sound.is_empty();
            if sounds {
                voice::play(&alarm.sound);
            }
            if alarm.notify {
                self.tray.notify(Message {
                    title: alarm.title,
                    text: alarm.text,
                    ..Message::default()
                });
            }
            self.perform(&alarm.action, None)?;
        }
        Ok(())
    }

    /// Switches to new settings without restarting.
    fn apply(&mut self, loaded: Loaded) -> Result<()> {
        let same = (&loaded.config, &loaded.places, &loaded.profile)
            == (&self.config, &self.places, &self.chosen_profile);
        if same {
            return Ok(());
        }
        self.finish_moving(false)?;
        self.places = loaded.places;
        self.chosen_profile = loaded.profile;
        self.config = loaded.config;
        journal::keep(&self.path, self.config.base.keep_log);
        lang::choose(voice::language(self.config.base.language));
        self.take_effect()
    }

    /// Goes by the settings and places that it has now.
    fn take_effect(&mut self) -> Result<()> {
        self.recompute()?;
        // The places can be all that changed.
        self.arrange()?;
        for view in &mut self.views {
            view.forget_place();
        }
        self.refresh()
    }

    fn active_profile(&self) -> String {
        let surroundings = Surroundings {
            in_game: self.presence.game.is_some(),
            on_battery: self.presence.on_battery,
            app: &self.presence.app,
            time: clock::now(),
        };
        if self.config.profile(&self.chosen_profile).is_some() {
            return self.chosen_profile.clone();
        }
        let active = self.config.active_profile(surroundings);
        active
            .map(|profile| profile.name.clone())
            .unwrap_or_default()
    }

    /// The settings with everything that counts at the moment.
    fn settings_with(&self, scope: Option<Scope>) -> Settings {
        let profile = (!self.profile.is_empty()).then(|| Scope::Profile(self.profile.clone()));
        let scopes: Vec<Scope> = scope.into_iter().chain(profile).collect();
        let mut settings = self.config.settings(&scopes, Some(clock::now()));
        if self.presence.on_battery && settings.save_power {
            // Slower, and nothing moves by itself.
            settings.update_interval = (settings.update_interval * 2).clamp(2, 10);
            settings.smooth_graphs = false;
            settings.pulse = false;
        }
        settings
    }

    /// What counts for a widget on this monitor.
    fn settings_for(&self, name: &str, monitor: &Monitor) -> Settings {
        let scope = if name.is_empty() {
            Scope::Monitor(monitor.path.clone())
        } else {
            Scope::Widget(name.into())
        };
        let mut settings = self.settings_with(Some(scope));
        if let Some(index) = self.shown_views.get(name) {
            settings = settings.for_view(*index);
        }
        if self.fallback && settings.background == Background::Nothing {
            // On the desktop its text could be unreadable.
            settings.background = Background::Card;
            settings.background_opacity = 80;
        }
        settings
    }

    /// Finds out what counts now, after the settings changed or the PC is used
    /// for something else.
    fn recompute(&mut self) -> Result<()> {
        let profile = self.active_profile();
        let mut action = Action::Nothing;
        if profile != self.profile {
            note!("profile: '{profile}'");
            if let Some(profile) = self.config.profile(&profile) {
                action = profile.action.clone();
            }
            self.profile = profile;
        }
        let new = self.settings_with(None);
        let old = std::mem::replace(&mut self.settings, new);
        let new = &self.settings;
        if !new.same_history(&old) {
            self.state.clear_history();
        }
        let keys = |s: &Settings| {
            (
                s.move_hotkey.clone(),
                s.hide_hotkey.clone(),
                s.view_hotkey.clone(),
                s.awake_hotkey.clone(),
                s.black_hotkey.clone(),
            )
        };
        let other_keys = keys(new) != keys(&old);
        let changed = *new != old;
        self.hold_awake();
        if other_keys {
            self.register_keys();
        }
        if changed || self.views.is_empty() {
            self.watch();
            self.arrange()?;
            self.tell_worker();
        } else {
            self.adjust_views();
        }
        self.perform(&action, None)
    }

    /// Gives each widget the settings that count for it now.
    fn adjust_views(&mut self) {
        for index in 0..self.views.len() {
            let view = &self.views[index];
            let mut settings = self.settings_for(&view.name, view.ground.monitor());
            self.mouse.keep_width(view.window, &mut settings);
            let view = &mut self.views[index];
            if view.settings != settings {
                view.change(settings);
                view.budgets = self.state.budgets_for(&view.settings, &view.budgets);
            }
        }
    }

    /// Tells the thread with the sensors what is needed now.
    fn tell_worker(&mut self) {
        let mut needs = Needs::new(self.settings.clone());
        for view in &self.views {
            needs.wanted.extend(view.settings.wanted());
        }
        if self.settings.record_days > 0 {
            // These cost next to nothing.
            use Reading::{CpuUse, DiskUse, GpuUse, NetDown, NetUp, Ram};
            let cheap = [CpuUse, GpuUse, Ram, NetDown, NetUp, DiskUse];
            needs.wanted.extend(cheap.map(Into::into));
            if self.presence.game.is_some() && self.settings.game_summary {
                needs.wanted.insert(Reading::Fps.into());
            }
        }
        needs.apps = self.mouse.details.is_some();
        // Someone could still look at the readings from elsewhere.
        needs.paused = self.screen_off && !self.settings.server;
        if needs != self.needs {
            self.worker.update(needs.clone());
            self.needs = needs;
        }
    }

    fn watch(&self) {
        let delay = stale_after(self.settings.update_interval);
        self.start_timer(WATCHDOG, delay.as_millis() as u32);
    }

    fn register_keys(&mut self) {
        self.keys_taken = false;
        for (id, text) in [
            (MOVE_KEY, &self.settings.move_hotkey),
            (HIDE_KEY, &self.settings.hide_hotkey),
            (VIEW_KEY, &self.settings.view_hotkey),
            (AWAKE_KEY, &self.settings.awake_hotkey),
            (BLACK_KEY, &self.settings.black_hotkey),
        ] {
            // Fails if there was none.
            let _ = unsafe { UnregisterHotKey(Some(self.control), id) };
            let hotkey = match Hotkey::parse(text) {
                Ok(Some(hotkey)) => hotkey,
                Ok(None) => continue,
                Err(problem) => {
                    note!("hotkey not used: {problem}");
                    continue;
                }
            };
            let mut modifiers = MOD_NOREPEAT;
            for (pressed, modifier) in [
                (hotkey.ctrl, MOD_CONTROL),
                (hotkey.alt, MOD_ALT),
                (hotkey.shift, MOD_SHIFT),
                (hotkey.win, MOD_WIN),
            ] {
                if pressed {
                    modifiers |= modifier;
                }
            }
            let registered =
                unsafe { RegisterHotKey(Some(self.control), id, modifiers, hotkey.key) };
            self.keys_taken |= registered.is_err();
            log!("hotkey {hotkey}: {registered:?}");
        }
    }

    fn forget_places_on(&mut self, window: isize) {
        // Something else could be there now.
        self.mouse.held = None;
        for view in &mut self.views {
            if view.ground.bar() == Some(window) {
                view.forget_place();
            }
        }
    }

    /// The taskbar or screen that a widget belongs on.
    fn home(&self, positions: &Positions, settings: &Settings) -> Option<Ground> {
        if !settings.floating && !self.fallback {
            let known: Vec<_> = self
                .bars
                .iter()
                .map(|bar| (bar.monitor.number, bar.monitor.path.as_str()))
                .collect();
            let bar = self.bars.get(positions.choose(settings, &known))?;
            return Some(Ground::Bar(bar.clone()));
        }
        let moved_to = positions.floating().and_then(|place| {
            let mut screens = self.screens.iter();
            screens.find(|screen| screen.path == place.monitor)
        });
        let known: Vec<_> = self
            .screens
            .iter()
            .map(|screen| (screen.number, screen.path.as_str()))
            .collect();
        let chosen = || self.screens.get(positions.choose(settings, &known));
        moved_to.or_else(chosen).cloned().map(Ground::Screen)
    }

    /// What counts for a widget wherever it is.
    fn settings_of(&self, name: &str) -> Settings {
        let scope = (!name.is_empty()).then(|| Scope::Widget(name.into()));
        self.settings_with(scope)
    }

    /// Every place that should have this widget.
    fn grounds(&self, name: &str) -> Vec<Ground> {
        let settings = self.settings_of(name);
        if !settings.all_monitors {
            let home = self.home(self.places.of(name), &settings);
            return home.into_iter().collect();
        }
        if settings.floating || self.fallback {
            self.screens.iter().cloned().map(Ground::Screen).collect()
        } else {
            self.bars.iter().cloned().map(Ground::Bar).collect()
        }
    }

    /// Makes sure that every widget is on each taskbar that should have it.
    fn arrange(&mut self) -> Result<()> {
        let extra = self.config.widgets.iter().map(|widget| widget.name.clone());
        let names: Vec<String> = std::iter::once(String::new()).chain(extra).collect();
        let mut wanted = Vec::new();
        for name in names {
            for ground in self.grounds(&name) {
                let settings = self.settings_for(&name, ground.monitor());
                wanted.push((name.clone(), ground, settings));
            }
        }
        let mut old = std::mem::take(&mut self.views);
        let mut refused = Vec::new();
        for (name, ground, settings) in wanted {
            let bar = ground.bar();
            let known = old.iter().position(|view| {
                view.name == name
                    && view.ground.is_same(&ground)
                    && view.is_alive()
                    && view.suits(&settings)
            });
            let view = match known {
                Some(index) => {
                    let mut view = old.swap_remove(index);
                    if view.ground != ground {
                        // The same screen, but not the same size.
                        view.ground = ground;
                        view.forget_place();
                    }
                    view
                }
                None => match View::create(name, ground, settings.clone(), self.instance) {
                    Ok(mut view) => {
                        log!("made {:?} for '{}'", view.window, view.name);
                        view.budgets = self.state.budgets_for(&view.settings, &view.budgets);
                        view
                    }
                    Err(error) => {
                        let refusal = self.refusal.as_ref();
                        let known = bar.zip(refusal).is_some_and(|(b, r)| r.bars.contains(&b));
                        if !known {
                            note!("no window for the widget: {error}");
                        }
                        refused.extend(bar);
                        continue;
                    }
                },
            };
            self.views.push(view);
        }
        for view in old {
            view.destroy();
        }
        if !self.fallback {
            self.remember(refused);
        }
        self.adjust_views();
        self.listen();
        Ok(())
    }

    /// Keeps in mind which taskbars took no widget, to ask them again soon.
    fn remember(&mut self, refused: Vec<isize>) {
        let before = self.refusal.take();
        if refused.is_empty() {
            self.stop_timer(REFUSED);
            return;
        }
        self.start_timer(REFUSED, ASK_AGAIN);
        self.refusal = Some(Refusal {
            since: before.map_or_else(Instant::now, |refusal| refusal.since),
            bars: refused,
        });
    }

    fn ask_again(&mut self) -> Result<()> {
        if self.fallback {
            // This could last for as long as Explorer runs.
            self.start_timer(REFUSED, ASK_LATER);
            return self.check_fallback(false);
        }
        self.arrange()?;
        self.refresh()?;
        let refusal = self.refusal.as_ref();
        let late = refusal.is_some_and(|refusal| refusal.since.elapsed() >= PATIENCE);
        self.check_fallback(late)
    }

    /// Whether widgets can be on a taskbar at the moment.
    fn has_taskbar(&self) -> bool {
        let refused = self.refusal.as_ref().is_some_and(|refusal| {
            let attached = self.views.iter().any(|view| view.ground.bar().is_some());
            !attached && !refusal.bars.iter().any(|bar| taskbar::takes_windows(*bar))
        });
        !self.geometries.is_empty() && !refused
    }

    /// Floats if the taskbar can't be used, and goes back once it can.
    fn check_fallback(&mut self, late: bool) -> Result<()> {
        let usable = self.has_taskbar();
        let wanted = !usable && self.settings.float_fallback && (late || self.fallback);
        if usable {
            self.stop_timer(FALLBACK);
        }
        if wanted != self.fallback {
            note!("no usable taskbar: {wanted}");
            self.fallback = wanted;
            self.arrange()?;
            self.refresh()?;
        }
        Ok(())
    }

    /// Follows changes on the taskbars that matter at the moment.
    fn listen(&mut self) {
        let mut windows: Vec<isize> = if self.mover.is_some() || self.fallback {
            self.bars.iter().map(|bar| bar.window).collect()
        } else {
            let grounds = self.views.iter().map(|view| &view.ground);
            grounds.filter_map(Ground::bar).collect()
        };
        windows.sort_unstable();
        windows.dedup();
        if let Some(first) = windows.first() {
            // All taskbars belong to the same process.
            let mut process = 0;
            unsafe { GetWindowThreadProcessId(HWND(*first as *mut _), Some(&mut process)) };
            if self.events.as_ref().is_none_or(|e| e.process != process) {
                let hook = unsafe {
                    SetWinEventHook(
                        EVENT_OBJECT_CREATE,
                        EVENT_OBJECT_LOCATIONCHANGE,
                        None,
                        Some(taskbar_event),
                        process,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    )
                };
                self.events = Some(Events { process, hook });
            }
        }
        if WATCHED.with_borrow(|watched| *watched != windows) {
            WATCHED.set(windows.clone());
            self.scanner.request(Request::Watch(windows));
        }
    }

    /// Whether the user doesn't want to see it now.
    fn is_hidden(&self) -> bool {
        let away = self.settings.hide_idle_minutes;
        self.hidden
            || (self.settings.hide_when_sharing && self.presence.sharing)
            || (away > 0 && self.presence.idle_minutes >= away)
    }

    /// Redraws, moving a widget first if its taskbar changed.
    fn refresh(&mut self) -> Result<()> {
        if self.views.iter().any(|view| !view.is_alive()) {
            // Explorer restarted, taking the widgets with it.
            self.views.retain(View::is_alive);
            self.scanner.request(Request::Find);
            self.start_timer(FALLBACK, PATIENCE.as_millis() as u32);
        }
        for index in 0..self.views.len() {
            if self.views[index].placed.is_some() {
                continue;
            }
            let before = self.views[index].span;
            self.place(index)?;
            if self.views[index].span != before {
                // The ones after it have to make room, or get some.
                let ground = self.views[index].ground.clone();
                for later in &mut self.views[index + 1..] {
                    if later.ground.is_same(&ground) {
                        later.forget_place();
                    }
                }
            }
        }
        self.draw_all()?;
        self.refresh_mover()
    }

    /// Draws what changed, and finds out how soon to do so again.
    fn draw_all(&mut self) -> Result<()> {
        let now = Instant::now();
        for index in 0..self.views.len() {
            self.draw(index, now)?;
        }
        let shown = || self.views.iter().filter(|view| view.is_shown());
        let pace = if self.views.iter().any(|view| view.fade.is_moving(now)) {
            FADING
        } else if shown().any(|view| self.state.is_animated(&view.settings)) {
            if self.presence.on_battery {
                MOVING_SLOWLY
            } else {
                MOVING
            }
        } else {
            0
        };
        if pace != self.pace {
            if pace == 0 {
                self.stop_timer(ANIMATE);
            } else {
                self.start_timer(ANIMATE, pace);
            }
            self.pace = pace;
        }
        Ok(())
    }

    fn metrics_of(&mut self, index: usize) -> Result<FontMetrics> {
        let view = &self.views[index];
        if let Some(metrics) = &view.metrics {
            return Ok(metrics.clone());
        }
        let metrics = self.measure(&view.settings, &view.budgets)?;
        self.views[index].metrics = Some(metrics.clone());
        Ok(metrics)
    }

    fn measure(
        &self,
        settings: &Settings,
        budgets: &barometer_core::layout::CapacityBudgets,
    ) -> Result<FontMetrics> {
        let size = f64::from(settings.font_size);
        let font = self
            .renderer
            .font(settings.into(), size, LayoutMode::Full)?;
        Ok(FontMetrics::measure(settings, budgets, |text, face| {
            self.renderer.measure(&font, text, face)
        }))
    }

    /// A placement in physical pixels, with the font for it.
    fn fit(&self, settings: &Settings, found: &Placement, pixels: f64) -> Result<(Layout, Font)> {
        let scale = pixels * found.scale;
        let size = f64::from(settings.font_size) * scale;
        Ok((
            found.layout.to_pixels(scale),
            self.renderer
                .font(settings.into(), size, found.layout.mode)?,
        ))
    }

    /// How a widget would be placed if it began here.
    fn placement(
        &mut self,
        index: usize,
        geometry: &Geometry,
        start: f64,
    ) -> Result<Option<Placement>> {
        let metrics = self.metrics_of(index)?;
        let preferred = Preferred {
            spot: Spot::Offset(start),
            previous: start,
        };
        let settings = &self.views[index].settings;
        let taskbar = &geometry.taskbar;
        Ok(placement::resolve(settings, taskbar, preferred, &metrics))
    }

    /// What is around a widget: its taskbar with the widgets before it.
    fn surroundings(&self, index: usize) -> Option<Geometry> {
        let view = &self.views[index];
        let mut geometry = match &view.ground {
            Ground::Bar(bar) => self.geometries.get(&bar.window)?.clone(),
            Ground::Screen(screen) => return Some(taskbar::of_screen(screen)),
        };
        let others = self.views[..index].iter();
        let others = others.filter(|other| other.ground.is_same(&view.ground));
        geometry
            .taskbar
            .occupied
            .extend(others.filter_map(|other| other.span));
        Some(geometry)
    }

    fn place(&mut self, index: usize) -> Result<()> {
        let Some(geometry) = self.surroundings(index) else {
            return Ok(()); // The scan is on its way.
        };
        let metrics = self.metrics_of(index)?;
        let view = &self.views[index];
        let monitor = view.ground.monitor();
        let positions = self.places.of(&view.name);
        let carried = self.mouse.carried(view.window);
        let floating = carried.unwrap_or_else(|| mover::floating_place(positions, monitor));
        let spot = match self.mouse.stretched(view.window) {
            Some(start) => Spot::Offset(start),
            None if view.ground.floats() => Spot::Share(floating.x),
            None => positions.spot(&view.settings, &monitor.path),
        };
        let preferred = Preferred {
            spot,
            previous: view.previous,
        };
        let found = placement::resolve(&view.settings, &geometry.taskbar, preferred, &metrics);
        let Some(found) = found else {
            log!("no room for '{}': hidden", view.name);
            self.views[index].span = None;
            return Ok(());
        };
        let (layout, font) = self.fit(&view.settings, &found, geometry.scale)?;
        let corner = if view.ground.floats() {
            mover::floating_corner(&geometry, &found, &layout, floating.y)
        } else {
            let (x, y) = found.corner(&geometry.taskbar, geometry.scale);
            POINT {
                x: x as i32,
                y: y as i32,
            }
        };
        log!(
            "placed '{}' at {},{}: {:?}, {} x {}, scale {}",
            view.name,
            corner.x,
            corner.y,
            layout.mode,
            layout.width,
            layout.height,
            layout.scale
        );
        let mut placed = Placed {
            layout,
            font,
            corner,
            space: RECT::default(),
            drawn: None,
        };
        let position = found.position;
        let mut span = Interval {
            start: position.start,
            end: position.start + position.length,
        };
        let window = view.window.0 as isize;
        if let Some(held) = self.mouse.held.filter(|held| held.window == window) {
            placed.reach(held.area);
            span.start = span.start.min(held.span.start);
            span.end = span.end.max(held.span.end);
        }
        let view = &mut self.views[index];
        view.previous = position.start;
        view.span = Some(span);
        view.placed = Some(placed);
        Ok(())
    }

    fn draw(&mut self, index: usize, now: Instant) -> Result<()> {
        let hidden = self.is_hidden();
        let view = &mut self.views[index];
        // The picture being moved stands in for it.
        let replaced = self
            .mover
            .as_ref()
            .is_some_and(|mover| mover.replaces(view));
        if replaced {
            view.fade = view::Fade::hidden();
            view.hide();
            return Ok(());
        }
        view.fade.turn(
            !hidden && view.placed.is_some(),
            view.settings.fade && view.placed.is_some(),
            now,
        );
        let alpha = (view.fade.at(now) * 255.0).round() as u8;
        if alpha == 0 && !view.fade.is_moving(now) {
            view.hide();
            return Ok(());
        }
        view.blur(self.theme.light);
        let floats = view.ground.floats();
        let Some(placed) = view.placed.as_mut() else {
            view.hide();
            return Ok(());
        };
        let palette = Palette::resolve(&view.settings, self.theme);
        let scene = self
            .state
            .scene(&placed.layout, &view.settings, &palette, now, view.hover);
        if placed.drawn.as_ref() != Some(&(scene.clone(), alpha)) {
            let around = Around {
                solid: view.settings.mouse || floats,
                space: placed.space,
                ..Around::default()
            };
            let surface =
                self.renderer
                    .draw((&placed.layout).into(), &scene, &placed.font, around)?;
            show_surface(view.window, surface, placed.corner, alpha)?;
            placed.drawn = Some((scene, alpha));
        }
        view.keep_on_top()
    }

    /// Notes how things are for the settings window and the tray, and for
    /// screen readers.
    fn report(&mut self) {
        let no_room = !self.views.is_empty()
            && self.views.iter().all(|view| {
                let known = match &view.ground {
                    Ground::Bar(bar) => self.geometries.contains_key(&bar.window),
                    Ground::Screen(_) => true,
                };
                view.placed.is_none() && known
            });
        let mut status = STATUS_RUNNING;
        for (flag, is_set) in [
            (STATUS_HOTKEY_TAKEN, self.keys_taken),
            (STATUS_NO_ROOM, no_room),
            (STATUS_HIDDEN, self.is_hidden()),
            (STATUS_FALLBACK, self.fallback),
        ] {
            if is_set {
                status |= flag;
            }
        }
        STATUS.set(status);
        let settings = &self.settings;
        let slot = settings.tray_reading.into();
        let value = self.state.latest().and_then(|s| s.value(&slot).ok());
        let text = format::value(settings.tray_reading, value.as_deref(), settings.units());
        let level = self.state.alert(&slot);
        let icon = match settings.tray_look {
            TrayLook::Logo => Icon::Logo,
            TrayLook::Number => Icon::Number {
                text: short_number(&text),
                level,
            },
            TrayLook::Graph => Icon::Graph {
                shares: self.state.shares(&slot, 16, Instant::now()),
                level,
            },
        };
        let tip = if no_room {
            tr("barometer: no room, so the widget is hidden").to_owned()
        } else if self.hidden {
            tr("barometer: hidden").to_owned()
        } else if settings.tray_look == TrayLook::Logo {
            "barometer".to_owned()
        } else {
            format!("{}: {text}", tr(settings.tray_reading.about().title))
        };
        let tip = if self.state.awake {
            format!("{tip}\n{}", tr("Keeps the PC awake"))
        } else {
            tip
        };
        self.tray.tell(TrayStatus {
            tip,
            icon,
            light: self.theme.light,
            hidden: self.hidden,
            snoozed: self.engine.snoozed(Instant::now()),
            alerts: settings.alerts,
            awake: self.state.awake,
            profile: self.profile.clone(),
            chosen_profile: self.chosen_profile.clone(),
            view: self.shown_views.get("").copied().unwrap_or(0),
        });
        for view in &mut self.views {
            if view.placed.is_some() {
                let words = self.state.words(&view.settings);
                view.tell(words);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_for_the_tray_have_no_unit() {
        for (text, short) in [
            ("45%", "45"),
            ("-3°C", "-3"),
            ("1.5M/s", "1.5"),
            ("--%", "–"),
            ("--", "–"),
        ] {
            assert_eq!(short_number(text), short, "{text}");
        }
    }

    #[test]
    fn keeps_commands_until_there_is_time() {
        let send = |text: &str, kind| {
            let data = COPYDATASTRUCT {
                dwData: kind,
                cbData: text.len() as u32,
                lpData: text.as_ptr() as *mut _,
            };
            unsafe { take_command(LPARAM((&raw const data) as isize)) }
        };
        assert!(!send("move", COMMAND), "nobody is there yet");
        let (sender, orders) = mpsc::channel();
        ORDERS.set(Some(sender));
        // The widget is in the middle of something else.
        assert!(WIDGET.with_borrow_mut(|_| send("move", COMMAND)));
        assert_eq!(orders.try_recv(), Ok(Order::Do(Action::Move)));
        for (text, kind) in [("run:calc.exe", COMMAND), ("fly", COMMAND), ("move", 1)] {
            assert!(!send(text, kind), "{text}");
        }
        assert!(orders.try_recv().is_err());
    }

    #[test]
    fn hears_later_that_somebody_else_has_the_pointer() {
        let (class, hidden) = (w!("STATIC"), Some(HWND_MESSAGE));
        let style = WINDOW_STYLE::default();
        let window = unsafe {
            CreateWindowExW(
                Default::default(),
                class,
                None,
                style,
                0,
                0,
                0,
                0,
                hidden,
                None,
                None,
                None,
            )
        };
        let window = window.unwrap();
        let waits = |message| {
            let mut found = MSG::default();
            unsafe { PeekMessageW(&mut found, Some(window), message, message, PM_REMOVE) }.as_bool()
        };
        let send = |procedure: unsafe extern "system" fn(_, _, _, _) -> _, message| {
            unsafe { procedure(window, message, WPARAM(0), LPARAM(0)) };
        };
        for procedure in [mouse::view_proc, mover::frame_proc] {
            send(procedure, WM_CAPTURECHANGED);
            assert!(!waits(WM_CAPTURECHANGED), "there is time for it");
            WIDGET.with_borrow_mut(|_| {
                send(procedure, WM_CAPTURECHANGED);
                send(procedure, WM_MOUSEMOVE);
            });
            assert!(waits(WM_CAPTURECHANGED));
            assert!(!waits(WM_CAPTURECHANGED), "only once");
            assert!(!waits(WM_MOUSEMOVE), "the next one comes soon");
        }
        unsafe { DestroyWindow(window) }.unwrap();
    }
}
