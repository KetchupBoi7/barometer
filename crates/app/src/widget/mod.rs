//! The windows on the taskbars.
//!
//! Each is a child of a taskbar's own window, so it moves and hides with it.
//! Windows then shares input handling between Explorer and this thread, which
//! means this thread must never wait for anything slow.

mod mover;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use windows::core::{w, Result, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::color::{Palette, Theme};
use barometer_core::hotkey::Hotkey;
use barometer_core::layout::{FontMetrics, Layout};
use barometer_core::metrics::{stale_after, Snapshot};
use barometer_core::placement::{self, Placement, Preferred, Spot};
use barometer_core::positions::Positions;
use barometer_core::settings::{LayoutMode, Settings};
use barometer_core::state::{Scene, WidgetState};

use crate::monitors::Bar;
use crate::render::{Font, Renderer, Surface};
use crate::sensors::Worker;
use crate::taskbar::{self, Geometry, Request, Scanner, Update};
use crate::tray::{Tray, TrayLink};
use crate::{log, store};
use mover::Mover;

const WINDOW_CLASS: PCWSTR = w!("BarometerWidget");
const CONTROL_CLASS: PCWSTR = w!("BarometerControl");
const NEW_SAMPLE: u32 = WM_APP + 1;
const NEW_UPDATE: u32 = WM_APP + 2;
const REFRESH_THEME: u32 = WM_APP + 3;
const NEW_TASKBAR: u32 = WM_APP + 4;
/// Sent by the settings window after it saved.
const RELOAD: u32 = WM_APP + 5;
const NEW_SETTINGS: u32 = WM_APP + 6;
pub const START_MOVING: u32 = WM_APP + 7;
/// Another window became active while the widget was being moved.
const MOVE_LEFT: u32 = WM_APP + 8;
/// Answered with the `STATUS_` values below.
const ASK_STATUS: u32 = WM_APP + 9;
/// Fires when readings should have arrived but didn't.
const WATCHDOG: usize = 1;
const HOTKEY: i32 = 1;

const STATUS_RUNNING: usize = 1;
const STATUS_HOTKEY_TAKEN: usize = 2;
const STATUS_NO_ROOM: usize = 4;

thread_local! {
    static WIDGET: RefCell<Option<Widget>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static STATUS: Cell<usize> = const { Cell::new(STATUS_RUNNING) };
    static WATCHED: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    static SCAN: RefCell<Option<Sender<Request>>> = const { RefCell::new(None) };
}

/// What a thread read from the disk.
type Loaded = (Settings, Positions);

struct Widget {
    settings: Settings,
    config: PathBuf,
    positions: Positions,
    loaded: (Sender<Loaded>, Receiver<Loaded>),
    state: WidgetState,
    renderer: Renderer,
    control: HWND,
    instance: HINSTANCE,
    samples: Receiver<Snapshot>,
    updates: Receiver<Update>,
    scanner: Scanner,
    worker: Worker,
    tray: Option<TrayLink>,
    theme: Theme,
    metrics: Option<FontMetrics>,
    bars: Vec<Bar>,
    geometries: HashMap<isize, Geometry>,
    views: Vec<View>,
    events: Option<Events>,
    mover: Option<Mover>,
    hotkey_taken: bool,
}

/// The widget on one taskbar.
struct View {
    bar: Bar,
    window: HWND,
    shown: bool,
    placed: Option<Placed>,
    /// Where it was before, along the taskbar.
    previous: f64,
}

struct Placed {
    layout: Layout,
    font: Font,
    /// Relative to the taskbar, in physical pixels.
    corner: POINT,
    drawn: Option<Scene>,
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
struct Notify(isize);

impl Notify {
    fn post(self, message: u32) {
        // Fails only while shutting down.
        let _ =
            unsafe { PostMessageW(Some(HWND(self.0 as *mut _)), message, WPARAM(0), LPARAM(0)) };
    }
}

fn running() -> Option<HWND> {
    unsafe { FindWindowW(CONTROL_CLASS, PCWSTR::null()) }.ok()
}

/// Tells a running widget that the settings file changed.
pub fn notify_saved() {
    if let Some(control) = running() {
        Notify(control.0 as isize).post(RELOAD);
    }
}

/// Lets the user move a running widget.
pub fn start_moving() {
    let Some(control) = running() else { return };
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(control, Some(&mut process));
        // Otherwise the arrow keys would stay with the window in use.
        let _ = AllowSetForegroundWindow(process);
    }
    Notify(control.0 as isize).post(START_MOVING);
}

/// Closes a running widget if it is one of these files. Returns whether it did,
/// once its process is gone.
pub fn close(programs: &[&Path]) -> bool {
    const PATIENCE: u32 = 10_000;
    let Some(control) = running() else {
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
}

/// `None` when no widget is running.
pub fn status() -> Option<Status> {
    let control = running()?;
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
    })
}

pub fn run(config: PathBuf) -> Result<()> {
    let (settings, problems) = store::load(&config);
    for problem in problems {
        log!("settings: {problem}");
    }
    let positions = store::load_positions(&config, &settings);
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        for (name, procedure) in [
            (
                WINDOW_CLASS,
                window_proc as unsafe extern "system" fn(_, _, _, _) -> _,
            ),
            (CONTROL_CLASS, control_proc),
            (mover::CLASS, mover::frame_proc),
        ] {
            RegisterClassW(&WNDCLASSW {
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

        let notify = Notify(control.0 as isize);
        let (sample_sender, samples) = mpsc::channel();
        let (update_sender, updates) = mpsc::channel();
        let scanner = Scanner::start(move |update| {
            let _ = update_sender.send(update);
            notify.post(NEW_UPDATE);
        });
        SCAN.set(Some(scanner.sender()));
        let worker = Worker::start(settings.clone(), move |snapshot| {
            let _ = sample_sender.send(snapshot);
            notify.post(NEW_SAMPLE);
        });
        let mut widget = Widget {
            state: WidgetState::default(),
            renderer: Renderer::new()?,
            control,
            instance,
            samples,
            updates,
            scanner,
            worker,
            tray: None,
            theme: taskbar::theme(),
            metrics: None,
            bars: Vec::new(),
            geometries: HashMap::new(),
            views: Vec::new(),
            events: None,
            mover: None,
            hotkey_taken: false,
            settings,
            positions,
            config: config.clone(),
            loaded: mpsc::channel(),
        };
        widget.register_hotkey();
        let tray = Tray::start(control, config);
        widget.tray = Some(tray.link());
        WIDGET.set(Some(widget));

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        drop(tray);
        if let Some(widget) = WIDGET.take() {
            for view in widget.views {
                view.destroy();
            }
        }
    }
    Ok(())
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(window, message, w, l)
}

unsafe extern "system" fn control_proc(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    let message = match message {
        m if m != 0 && m == TASKBAR_CREATED.get() => NEW_TASKBAR,
        // Themes, sizes and displays: broadcast to every top-level window.
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => REFRESH_THEME,
        WM_HOTKEY => START_MOVING,
        ASK_STATUS => return LRESULT(STATUS.get() as isize),
        WM_CLOSE => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        other => other,
    };
    if !matches!(message, NEW_SAMPLE..=MOVE_LEFT | WM_TIMER) {
        return DefWindowProcW(window, message, w, l);
    }
    let done = with_widget(|widget| {
        if let Err(error) = widget.handle(message) {
            log!("message {message:#x} failed: {error}");
        }
    });
    if !done {
        // Windows can deliver a message in the middle of handling another.
        Notify(window.0 as isize).post(message);
    }
    LRESULT(0)
}

/// Returns false if the widget is busy with another message.
fn with_widget(action: impl FnOnce(&mut Widget)) -> bool {
    WIDGET.with(|widget| match widget.try_borrow_mut() {
        Ok(mut widget) => {
            if let Some(widget) = widget.as_mut() {
                action(widget);
                widget.report();
            }
            true
        }
        Err(_) => false,
    })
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
    fn handle(&mut self, message: u32) -> Result<()> {
        match message {
            NEW_SAMPLE => {
                let mut received = false;
                while let Ok(sample) = self.samples.try_recv() {
                    received = true;
                    if self.state.push(sample, &self.settings) {
                        self.metrics = None;
                        self.forget_places();
                    }
                }
                if received {
                    self.watch(stale_after(self.settings.update_interval));
                    self.refresh()?;
                }
            }
            NEW_UPDATE => {
                while let Ok(update) = self.updates.try_recv() {
                    match update {
                        Update::Bars(bars) => {
                            self.geometries
                                .retain(|window, _| bars.iter().any(|b| b.window == *window));
                            self.bars = bars;
                            self.follow_bars()?;
                            self.arrange()?;
                        }
                        Update::Geometry(geometry) => {
                            for view in &mut self.views {
                                if view.bar.window == geometry.window {
                                    view.placed = None;
                                }
                            }
                            self.geometries.insert(geometry.window, geometry);
                        }
                    }
                }
                self.refresh()?;
            }
            REFRESH_THEME => {
                self.scanner.request(Request::Find);
                let theme = taskbar::theme();
                if theme != self.theme {
                    self.theme = theme;
                    self.refresh()?;
                }
            }
            NEW_TASKBAR => self.scanner.request(Request::Find),
            RELOAD => {
                // The disk could be slow, and this thread must not wait.
                let (path, sender) = (self.config.clone(), self.loaded.0.clone());
                let notify = Notify(self.control.0 as isize);
                std::thread::spawn(move || {
                    let settings = store::load(&path).0;
                    let positions = store::load_positions(&path, &settings);
                    let _ = sender.send((settings, positions));
                    notify.post(NEW_SETTINGS);
                });
            }
            NEW_SETTINGS => {
                if let Some((settings, positions)) = self.loaded.1.try_iter().last() {
                    self.apply(settings, positions)?;
                }
            }
            START_MOVING => self.start_moving()?,
            MOVE_LEFT => self.move_left()?,
            WM_TIMER => {
                self.state.expire(&self.settings, Instant::now());
                self.watch(stale_after(self.settings.update_interval));
                self.refresh()?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Switches to new settings without restarting.
    fn apply(&mut self, settings: Settings, positions: Positions) -> Result<()> {
        if (&settings, &positions) == (&self.settings, &self.positions) {
            return Ok(());
        }
        self.finish_moving(false)?;
        self.positions = positions;
        let old = std::mem::replace(&mut self.settings, settings);
        let new = &self.settings;
        if !new.same_sensors(&old) {
            self.worker.update(new.clone());
        }
        if !new.same_history(&old) {
            self.state.clear_history();
        }
        self.watch(stale_after(new.update_interval));
        if new.move_hotkey != old.move_hotkey {
            self.register_hotkey();
        }
        self.metrics = None;
        self.forget_places();
        self.arrange()?;
        self.refresh()
    }

    fn watch(&self, delay: Duration) {
        unsafe { SetTimer(Some(self.control), WATCHDOG, delay.as_millis() as u32, None) };
    }

    fn register_hotkey(&mut self) {
        let hotkey = Hotkey::parse(&self.settings.move_hotkey);
        self.hotkey_taken = false;
        unsafe {
            // Fails if there was none.
            let _ = UnregisterHotKey(Some(self.control), HOTKEY);
            let hotkey = match hotkey {
                Ok(Some(hotkey)) => hotkey,
                Ok(None) => return,
                Err(problem) => return log!("hotkey not used: {problem}"),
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
            let registered = RegisterHotKey(Some(self.control), HOTKEY, modifiers, hotkey.key);
            self.hotkey_taken = registered.is_err();
            log!("hotkey {hotkey}: {registered:?}");
        }
    }

    fn forget_places(&mut self) {
        for view in &mut self.views {
            view.placed = None;
        }
    }

    /// The taskbar the widget belongs on.
    fn bar_for(&self, positions: &Positions) -> Option<&Bar> {
        let known: Vec<_> = self
            .bars
            .iter()
            .map(|bar| (bar.monitor.number, bar.monitor.path.as_str()))
            .collect();
        self.bars.get(positions.choose(&self.settings, &known))
    }

    /// Makes sure that there is a widget on each taskbar that should have one.
    fn arrange(&mut self) -> Result<()> {
        let wanted: Vec<Bar> = if self.settings.all_monitors {
            self.bars.clone()
        } else {
            self.bar_for(&self.positions).cloned().into_iter().collect()
        };
        let (keep, drop): (Vec<View>, Vec<View>) = std::mem::take(&mut self.views)
            .into_iter()
            .partition(|view| wanted.contains(&view.bar) && view.is_alive());
        self.views = keep;
        for view in drop {
            view.destroy();
        }
        for bar in wanted {
            if !self.views.iter().any(|view| view.bar == bar) {
                let view = View::create(bar, self.instance)?;
                log!("attached to {:x} as {:?}", view.bar.window, view.window);
                self.views.push(view);
            }
        }
        self.listen();
        Ok(())
    }

    /// Follows changes on the taskbars that matter at the moment.
    fn listen(&mut self) {
        let windows: Vec<isize> = if self.mover.is_some() {
            self.bars.iter().map(|bar| bar.window).collect()
        } else {
            self.views.iter().map(|view| view.bar.window).collect()
        };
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
        WATCHED.set(windows.clone());
        self.scanner.request(Request::Watch(windows));
    }

    /// Redraws, moving the widget first if a taskbar changed.
    fn refresh(&mut self) -> Result<()> {
        if self.views.iter().any(|view| !view.is_alive()) {
            // Explorer restarted, taking the widget with it.
            self.views.retain(View::is_alive);
            self.scanner.request(Request::Find);
        }
        for index in 0..self.views.len() {
            if self.views[index].placed.is_none() {
                self.place(index)?;
            }
            self.draw(index)?;
        }
        self.refresh_mover()
    }

    fn metrics(&mut self) -> Result<FontMetrics> {
        if let Some(metrics) = self.metrics {
            return Ok(metrics);
        }
        let settings = &self.settings;
        let font = self.renderer.font(
            &settings.font_family,
            f64::from(settings.font_size),
            LayoutMode::Full,
        )?;
        let metrics = FontMetrics::measure(
            settings.network_bits(),
            self.state.budgets(),
            |text, label| self.renderer.measure(&font, text, label),
        );
        Ok(*self.metrics.insert(metrics))
    }

    /// The best placement on a taskbar. `None` without room, or while the
    /// taskbar hasn't been looked at yet.
    fn resolve(&mut self, window: isize, spot: Spot, previous: f64) -> Result<Option<Placement>> {
        let metrics = self.metrics()?;
        Ok(self.geometries.get(&window).and_then(|geometry| {
            let preferred = Preferred { spot, previous };
            placement::resolve(&self.settings, &geometry.taskbar, preferred, &metrics)
        }))
    }

    /// A placement in physical pixels, with the font for it.
    fn fit(&self, found: &Placement, pixels: f64) -> Result<(Layout, Font)> {
        let scale = pixels * found.scale;
        let size = f64::from(self.settings.font_size) * scale;
        let family = &self.settings.font_family;
        Ok((
            found.layout.to_pixels(scale),
            self.renderer.font(family, size, found.layout.mode)?,
        ))
    }

    fn place(&mut self, index: usize) -> Result<()> {
        let view = &self.views[index];
        let spot = self.positions.spot(&self.settings, &view.bar.monitor.path);
        let (window, previous) = (view.bar.window, view.previous);
        let found = self.resolve(window, spot, previous)?;
        let Some(geometry) = self.geometries.get(&window) else {
            return Ok(());
        };
        let Some(found) = found else {
            log!("no room on the taskbar: hidden");
            return Ok(());
        };
        let (x, y) = found.corner(&geometry.taskbar, geometry.scale);
        let (layout, font) = self.fit(&found, geometry.scale)?;
        log!(
            "placed on {window:x} at {x},{y}: {:?}, {} x {}, scale {}",
            layout.mode,
            layout.width,
            layout.height,
            layout.scale
        );
        let view = &mut self.views[index];
        view.previous = found.position.start;
        view.placed = Some(Placed {
            layout,
            font,
            corner: POINT {
                x: x as i32,
                y: y as i32,
            },
            drawn: None,
        });
        Ok(())
    }

    fn draw(&mut self, index: usize) -> Result<()> {
        let view = &mut self.views[index];
        // The picture being moved stands in for it.
        let everywhere = self.settings.all_monitors;
        let replaced = self
            .mover
            .as_ref()
            .is_some_and(|mover| !everywhere || mover.is_on(&view.bar));
        let Some(placed) = view.placed.as_mut().filter(|_| !replaced) else {
            view.hide();
            return Ok(());
        };
        let palette = Palette::resolve(&self.settings, self.theme);
        let scene = self
            .state
            .scene(&placed.layout, &self.settings, &palette, Instant::now());
        if placed.drawn.as_ref() != Some(&scene) {
            let surface = self
                .renderer
                .draw(&placed.layout, &scene, &placed.font, None)?;
            show_surface(view.window, surface, placed.corner)?;
            placed.drawn = Some(scene);
        }
        view.keep_on_top()
    }

    /// Notes how things are for the settings window and the tray.
    fn report(&mut self) {
        let no_room = !self.views.is_empty()
            && self.views.iter().all(|view| {
                view.placed.is_none() && self.geometries.contains_key(&view.bar.window)
            });
        let mut status = STATUS_RUNNING;
        if self.hotkey_taken {
            status |= STATUS_HOTKEY_TAKEN;
        }
        if no_room {
            status |= STATUS_NO_ROOM;
        }
        let before = STATUS.replace(status);
        if (before ^ status) & STATUS_NO_ROOM != 0 {
            if let Some(tray) = self.tray {
                tray.tell_no_room(no_room);
            }
        }
    }
}

/// Puts a picture into a layered window, and the window at a position.
fn show_surface(window: HWND, surface: &Surface, corner: POINT) -> Result<()> {
    unsafe {
        UpdateLayeredWindow(
            window,
            None,
            Some(&corner),
            Some(&SIZE {
                cx: surface.width,
                cy: surface.height,
            }),
            Some(surface.dc),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            }),
            ULW_ALPHA,
        )
    }
}

impl View {
    fn create(bar: Bar, instance: HINSTANCE) -> Result<Self> {
        let window = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                WINDOW_CLASS,
                w!("barometer"),
                WS_CHILD,
                0,
                0,
                0,
                0,
                Some(HWND(bar.window as *mut _)),
                None,
                Some(instance),
                None,
            )?
        };
        Ok(Self {
            bar,
            window,
            shown: false,
            placed: None,
            previous: 0.0,
        })
    }

    fn is_alive(&self) -> bool {
        unsafe { IsWindow(Some(self.window)) }.as_bool()
    }

    fn hide(&mut self) {
        if std::mem::take(&mut self.shown) {
            let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
        }
    }

    /// Shows the window, above the taskbar's own content.
    fn keep_on_top(&mut self) -> Result<()> {
        unsafe {
            if self.shown && GetWindow(self.window, GW_HWNDPREV).is_err() {
                return Ok(());
            }
            self.shown = true;
            SetWindowPos(
                self.window,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
    }

    fn destroy(self) {
        // Already gone if Explorer closed.
        if self.is_alive() {
            let _ = unsafe { DestroyWindow(self.window) };
        }
    }
}
