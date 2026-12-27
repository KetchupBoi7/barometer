//! The window on the taskbar.
//!
//! It is a child of the taskbar's own window, so it moves and hides with it.
//! Windows then shares input handling between Explorer and this thread, which
//! means this thread must never wait for anything slow.

use std::cell::{Cell, RefCell};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::color::{Palette, Theme};
use barometer_core::layout::{FontMetrics, Layout};
use barometer_core::metrics::{stale_after, Snapshot};
use barometer_core::placement::{self, Preferred};
use barometer_core::settings::{LayoutMode, Settings};
use barometer_core::state::{Scene, WidgetState};

use crate::log;
use crate::render::{Font, Renderer};
use crate::sensors::Worker;
use crate::taskbar::{self, Geometry, Scanner};

const WINDOW_CLASS: PCWSTR = w!("BarometerWidget");
const CONTROL_CLASS: PCWSTR = w!("BarometerControl");
const NEW_SAMPLE: u32 = WM_APP + 1;
const NEW_GEOMETRY: u32 = WM_APP + 2;
const REFRESH_THEME: u32 = WM_APP + 3;
const REATTACH: u32 = WM_APP + 4;
/// Fires when readings should have arrived but didn't, or to find a taskbar.
const WATCHDOG: usize = 1;

thread_local! {
    static WIDGET: RefCell<Option<Widget>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static WATCHED: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static SCAN: RefCell<Option<Sender<()>>> = const { RefCell::new(None) };
}

struct Widget {
    settings: Settings,
    state: WidgetState,
    renderer: Renderer,
    control: HWND,
    instance: HINSTANCE,
    samples: Receiver<Snapshot>,
    geometries: Receiver<Geometry>,
    scanner: Scanner,
    _worker: Worker,
    theme: Theme,
    metrics: Option<FontMetrics>,
    geometry: Option<Geometry>,
    attached: Option<Attached>,
    placed: Option<Placed>,
    previous_left: f64,
}

/// The widget's window on one particular taskbar.
struct Attached {
    window: HWND,
    taskbar: HWND,
    events: HWINEVENTHOOK,
    shown: bool,
}

struct Placed {
    layout: Layout,
    font: Font,
    left: i32,
    top: i32,
    drawn: Option<Scene>,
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

pub fn run(settings: Settings) -> Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        for (name, procedure) in [
            (
                WINDOW_CLASS,
                window_proc as unsafe extern "system" fn(_, _, _, _) -> _,
            ),
            (CONTROL_CLASS, control_proc),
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
        let (geometry_sender, geometries) = mpsc::channel();
        let scanner = Scanner::start(move |geometry| {
            let _ = geometry_sender.send(geometry);
            notify.post(NEW_GEOMETRY);
        });
        SCAN.set(Some(scanner.sender()));
        let worker = Worker::start(settings.clone(), move |snapshot| {
            let _ = sample_sender.send(snapshot);
            notify.post(NEW_SAMPLE);
        });
        WIDGET.set(Some(Widget {
            state: WidgetState::default(),
            renderer: Renderer::new()?,
            control,
            instance,
            samples,
            geometries,
            scanner,
            _worker: worker,
            theme: taskbar::theme(),
            metrics: None,
            geometry: None,
            attached: None,
            placed: None,
            previous_left: f64::from(settings.left_offset),
            settings,
        }));
        notify.post(REATTACH);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if let Some(widget) = WIDGET.take() {
            widget.detach();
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
        m if m != 0 && m == TASKBAR_CREATED.get() => REATTACH,
        // Themes, sizes and displays: broadcast to every top-level window.
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => REFRESH_THEME,
        WM_CLOSE => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        other => other,
    };
    if !matches!(
        message,
        NEW_SAMPLE | NEW_GEOMETRY | REFRESH_THEME | REATTACH | WM_TIMER
    ) {
        return DefWindowProcW(window, message, w, l);
    }
    WIDGET.with(|widget| match widget.try_borrow_mut() {
        Ok(mut widget) => {
            if let Some(widget) = widget.as_mut() {
                if let Err(error) = widget.handle(message) {
                    log!("message {message:#x} failed: {error}");
                }
            }
        }
        // Windows can deliver a message in the middle of handling another.
        Err(_) => Notify(window.0 as isize).post(message),
    });
    LRESULT(0)
}

/// Something in Explorer moved. If it was on the taskbar, look again.
unsafe extern "system" fn taskbar_event(
    _: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if !window.is_invalid() && GetAncestor(window, GA_ROOT) == WATCHED.get() {
        SCAN.with_borrow(|scan| {
            if let Some(scan) = scan {
                let _ = scan.send(());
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
                        self.placed = None;
                    }
                }
                if received {
                    self.watch(stale_after(self.settings.update_interval));
                    self.refresh()?;
                }
            }
            NEW_GEOMETRY => {
                while let Ok(geometry) = self.geometries.try_recv() {
                    self.geometry = Some(geometry);
                    self.placed = None;
                }
                self.refresh()?;
            }
            REFRESH_THEME => {
                self.scanner.request();
                let theme = taskbar::theme();
                if theme != self.theme {
                    self.theme = theme;
                    self.refresh()?;
                }
            }
            REATTACH => {
                self.scanner.request();
                self.attach()?;
            }
            WM_TIMER => {
                self.state.expire(&self.settings, Instant::now());
                self.watch(stale_after(self.settings.update_interval));
                self.refresh()?;
            }
            _ => {}
        }
        Ok(())
    }

    fn watch(&self, delay: Duration) {
        unsafe { SetTimer(Some(self.control), WATCHDOG, delay.as_millis() as u32, None) };
    }

    /// Creates the widget's window on the current taskbar.
    fn attach(&mut self) -> Result<()> {
        if let Some(attached) = self.attached.take() {
            attached.destroy();
        }
        self.placed = None;
        let Some(taskbar) = taskbar::find() else {
            // Explorer is still starting. It will announce the taskbar, and
            // the timer is there in case that was missed.
            self.watch(Duration::from_secs(2));
            return Ok(());
        };
        unsafe {
            let window = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                WINDOW_CLASS,
                w!("barometer"),
                WS_CHILD,
                0,
                0,
                0,
                0,
                Some(taskbar),
                None,
                Some(self.instance),
                None,
            )?;
            let mut process = 0;
            GetWindowThreadProcessId(taskbar, Some(&mut process));
            WATCHED.set(taskbar);
            let events = SetWinEventHook(
                EVENT_OBJECT_CREATE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(taskbar_event),
                process,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            log!("attached to {taskbar:?} as {window:?}");
            self.attached = Some(Attached {
                window,
                taskbar,
                events,
                shown: false,
            });
        }
        self.refresh()
    }

    fn detach(mut self) {
        if let Some(attached) = self.attached.take() {
            attached.destroy();
        }
    }

    /// Redraws, moving the widget first if the taskbar changed.
    fn refresh(&mut self) -> Result<()> {
        let alive = self
            .attached
            .as_ref()
            .is_some_and(|a| unsafe { IsWindow(Some(a.window)) }.as_bool());
        if !alive {
            // Explorer restarted, taking the widget with it.
            if taskbar::find().is_some() {
                self.attached = None;
                return self.attach();
            }
            return Ok(());
        }
        if self.placed.is_none() {
            self.place()?;
        }
        self.draw()
    }

    fn place(&mut self) -> Result<()> {
        let (Some(geometry), Some(attached)) = (&self.geometry, &self.attached) else {
            return Ok(());
        };
        if geometry.window != attached.taskbar.0 as isize {
            return Ok(()); // A scan of the previous taskbar.
        }
        let settings = &self.settings;
        let metrics = match self.metrics {
            Some(metrics) => metrics,
            None => {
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
                *self.metrics.insert(metrics)
            }
        };
        let preferred = Preferred {
            left: f64::from(settings.left_offset),
            previous_left: self.previous_left,
            fraction: None,
        };
        let Some(found) = placement::resolve(settings, &geometry.taskbar, preferred, &metrics)
        else {
            log!("no room on the taskbar: hidden");
            return Ok(());
        };
        self.previous_left = found.position.left;
        let scale = geometry.scale * found.scale;
        // A widget made smaller by a low taskbar is centred in its space.
        let slack = found.position.width - found.layout.width * found.scale;
        let left = ((found.position.left + slack.max(0.0) / 2.0) * geometry.scale).round();
        let top = ((f64::from(geometry.height_px) - found.layout.height * scale) / 2.0).round();
        log!(
            "placed at {left},{top}: {:?}, {} wide, scale {scale}",
            found.layout.mode,
            found.layout.width
        );
        self.placed = Some(Placed {
            font: self.renderer.font(
                &settings.font_family,
                f64::from(settings.font_size) * scale,
                found.layout.mode,
            )?,
            layout: found.layout.to_pixels(scale),
            left: left as i32,
            top: top as i32,
            drawn: None,
        });
        Ok(())
    }

    fn draw(&mut self) -> Result<()> {
        let Some(attached) = &mut self.attached else {
            return Ok(());
        };
        let Some(placed) = &mut self.placed else {
            if std::mem::take(&mut attached.shown) {
                let _ = unsafe { ShowWindow(attached.window, SW_HIDE) };
            }
            return Ok(());
        };
        let palette = Palette::resolve(&self.settings, self.theme);
        let scene = self
            .state
            .scene(&placed.layout, &self.settings, &palette, Instant::now());
        if placed.drawn.as_ref() != Some(&scene) {
            let started = Instant::now();
            let surface = self.renderer.draw(&placed.layout, &scene, &placed.font)?;
            unsafe {
                UpdateLayeredWindow(
                    attached.window,
                    None,
                    Some(&POINT {
                        x: placed.left,
                        y: placed.top,
                    }),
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
                )?;
            }
            log!("drawn in {:.1?}", started.elapsed());
            placed.drawn = Some(scene);
        }
        attached.keep_on_top()
    }
}

impl Attached {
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
        unsafe {
            let _ = UnhookWinEvent(self.events);
            // Already gone if Explorer closed.
            if IsWindow(Some(self.window)).as_bool() {
                let _ = DestroyWindow(self.window);
            }
        }
    }
}
