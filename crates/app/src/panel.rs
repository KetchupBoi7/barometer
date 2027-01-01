//! The panel with details beside a widget: a small one while the pointer rests
//! there, and a big one after a click.
//!
//! It has its own thread, because the widget's one shares input with Explorer.

use std::cell::RefCell;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Instant;

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::color::{Color, Palette, Theme};
use barometer_core::details::Details;
use barometer_core::layout::Rect;
use barometer_core::settings::{LayoutMode, Settings};
use barometer_core::state::Shape;

use crate::note;
use crate::render::{Around, Canvas, Renderer, Surface};
use crate::widget::{show_surface, Fade, WidgetLink};

const CLASS: PCWSTR = w!("BarometerPanel");
const NEW_ORDER: u32 = WM_APP + 1;
const END: u32 = WM_APP + 2;
/// The user clicked somewhere else.
const LEFT: u32 = WM_APP + 3;
const FADE: usize = 1;
/// Between the panel and the taskbar or the edge of the screen, in logical
/// pixels.
const GAP: f64 = 10.0;

/// What to show, and beside what.
pub struct Shown {
    pub details: Details,
    pub settings: Settings,
    pub theme: Theme,
    /// Where the widget is on the screen.
    pub anchor: RECT,
    /// Its screen, with and without the taskbar.
    pub bounds: RECT,
    pub work: RECT,
    pub scale: f64,
}

enum Order {
    Open(Box<Shown>),
    /// New readings. Nothing happens if the user has closed the panel.
    Update(Box<Shown>),
    Hide,
}

#[derive(Clone)]
pub struct PanelLink {
    window: isize,
    orders: Sender<Order>,
}

impl PanelLink {
    pub fn open(&self, shown: Shown) {
        self.send(Order::Open(Box::new(shown)));
    }

    pub fn update(&self, shown: Shown) {
        self.send(Order::Update(Box::new(shown)));
    }

    pub fn hide(&self) {
        self.send(Order::Hide);
    }

    fn send(&self, order: Order) {
        let _ = self.orders.send(order);
        post(self.window, NEW_ORDER);
    }
}

fn post(window: isize, message: u32) {
    // Fails if there is no panel, which leaves nothing to tell.
    let window = Some(HWND(window as *mut _));
    let _ = unsafe { PostMessageW(window, message, WPARAM(0), LPARAM(0)) };
}

pub struct Panel {
    link: PanelLink,
    thread: Option<JoinHandle<()>>,
}

impl Panel {
    pub fn start(widget: WidgetLink) -> Self {
        let (orders, receiver) = mpsc::channel();
        let (sender, window) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            if let Err(error) = run(widget, receiver, &sender) {
                note!("no panel: {error}");
            }
        });
        Self {
            link: PanelLink {
                window: window.recv().unwrap_or_default(),
                orders,
            },
            thread: Some(thread),
        }
    }

    pub fn link(&self) -> PanelLink {
        self.link.clone()
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        if self.link.window != 0 {
            post(self.link.window, END);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct State {
    widget: WidgetLink,
    orders: Receiver<Order>,
    renderer: Renderer,
    window: HWND,
    corner: POINT,
    fade: Fade,
    visible: bool,
    big: bool,
    /// Whether it has had the keyboard since it was opened.
    active: bool,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn run(widget: WidgetLink, orders: Receiver<Order>, started: &Sender<isize>) -> Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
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
        STATE.set(Some(State {
            widget,
            orders,
            renderer: Renderer::new()?,
            window,
            corner: POINT::default(),
            fade: Fade::hidden(),
            visible: false,
            big: false,
            active: false,
        }));
        let _ = started.send(window.0 as isize);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = match message {
        END => {
            let _ = DestroyWindow(window);
            return LRESULT(0);
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            // Later: this can arrive while the panel is busy opening.
            if w.0 & 0xffff == WA_INACTIVE as usize {
                post(window.0 as isize, LEFT);
            }
            return LRESULT(0);
        }
        NEW_ORDER => with_state(State::follow_orders),
        LEFT => with_state(State::left),
        WM_CLOSE => with_state(State::close),
        WM_KEYDOWN if w.0 as u16 == VK_ESCAPE.0 => with_state(State::close),
        WM_TIMER if w.0 == FADE => with_state(State::fade),
        _ => return DefWindowProcW(window, message, w, l),
    };
    if !handled {
        let _ = PostMessageW(Some(window), message, w, l);
    }
    LRESULT(0)
}

/// Returns false if the panel is busy with another message.
fn with_state(action: impl FnOnce(&mut State) -> Result<()>) -> bool {
    STATE.with(|state| match state.try_borrow_mut() {
        Ok(mut state) => {
            if let Some(Err(error)) = state.as_mut().map(action) {
                note!("the panel failed: {error}");
            }
            true
        }
        Err(_) => false,
    })
}

impl State {
    fn follow_orders(&mut self) -> Result<()> {
        while let Ok(order) = self.orders.try_recv() {
            match order {
                Order::Open(shown) => self.open(&shown)?,
                Order::Update(shown) if self.visible && shown.details.big == self.big => {
                    self.paint(&shown)?;
                }
                Order::Update(_) => {}
                Order::Hide => self.hide(),
            }
        }
        Ok(())
    }

    fn open(&mut self, shown: &Shown) -> Result<()> {
        let now = Instant::now();
        let big = shown.details.big;
        if self.visible && self.big != big {
            self.hide();
        }
        self.big = big;
        let mut extended = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        if !big {
            // The small one must never be in the way of the pointer.
            extended |= WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
        }
        unsafe { SetWindowLongPtrW(self.window, GWL_EXSTYLE, extended.0 as isize) };
        if !self.visible {
            self.fade = Fade::hidden();
        }
        self.fade.turn(true, shown.settings.fade, now);
        self.paint(shown)?;
        self.visible = true;
        self.active = false;
        unsafe {
            SetTimer(Some(self.window), FADE, 16, None);
            SetWindowPos(
                self.window,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
            if big {
                self.active = SetForegroundWindow(self.window).as_bool();
            }
        }
        Ok(())
    }

    fn paint(&mut self, shown: &Shown) -> Result<()> {
        let surface = draw(&mut self.renderer, shown)?;
        let (bounds, work) = (shown.bounds, shown.work);
        let gap = GAP * shown.scale;
        self.corner = beside(
            shown.anchor,
            (surface.width, surface.height),
            bounds,
            work,
            gap.round() as i32,
        );
        let alpha = (self.fade.at(Instant::now()) * 255.0).round() as u8;
        show_surface(self.window, surface, self.corner, alpha)?;
        // A screen reader reads the title of a window that opens.
        unsafe { SetWindowTextW(self.window, &HSTRING::from(shown.details.words())) }
    }

    fn fade(&mut self) -> Result<()> {
        let now = Instant::now();
        if !self.fade.is_moving(now) {
            let _ = unsafe { KillTimer(Some(self.window), FADE) };
        }
        let alpha = (self.fade.at(now) * 255.0).round() as u8;
        match self.renderer.last() {
            Some(surface) if self.visible => show_surface(self.window, surface, self.corner, alpha),
            _ => Ok(()),
        }
    }

    fn hide(&mut self) {
        self.visible = false;
        let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
    }

    /// Closed by the user, which the widget has to know.
    fn close(&mut self) -> Result<()> {
        if self.visible {
            self.hide();
            self.widget.panel_closed();
        }
        Ok(())
    }

    fn left(&mut self) -> Result<()> {
        let still = unsafe { GetForegroundWindow() } == self.window;
        if self.big && self.active && !still {
            return self.close();
        }
        Ok(())
    }
}

/// As high as it has to be, and no higher than the screen without the taskbar.
fn draw<'a>(renderer: &'a mut Renderer, shown: &Shown) -> Result<&'a Surface> {
    let scale = shown.scale;
    let palette = Palette::resolve(&shown.settings, shown.theme);
    let size = f64::from(shown.settings.font_size + 1).max(12.0) * scale;
    // Any mode but this one would assume how high the lines are.
    let mode = LayoutMode::CompactOneRow;
    let font = renderer.font((&shown.settings).into(), size, mode)?;
    let tallest = f64::from(shown.work.bottom - shown.work.top) - 2.0 * GAP * scale;
    let ((width, height), mut scene) =
        shown.details.scene(&palette, scale, tallest, |text, face| {
            renderer.measure(&font, text, face)
        });
    let whole = Rect {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    let (color, frame, opacity) = card(&shown.theme, palette.text);
    let radius = 8.0 * scale;
    let behind = [
        Shape::Box {
            rect: whole,
            radius,
            color,
            opacity,
        },
        Shape::Frame {
            rect: whole,
            radius,
            width: scale.round().max(1.0),
            color: frame,
            opacity: 1.0,
        },
    ];
    scene.back.splice(0..0, behind);
    let canvas = Canvas {
        width,
        height,
        scale,
    };
    renderer.draw(canvas, &scene, &font, Around::default())
}

/// The colours of the background and its edge, and how strong the first is.
fn card(theme: &Theme, text: Color) -> (Color, Color, f64) {
    let gray = |level| Color::rgb(level, level, level);
    if theme.high_contrast.is_some() {
        let behind = if text.is_light() { 0x00 } else { 0xFF };
        (gray(behind), text, 1.0)
    } else if theme.light {
        (gray(0xF9), gray(0xD0), 0.98)
    } else {
        (gray(0x2B), gray(0x4A), 0.98)
    }
}

/// Where the panel goes: above the widget, or on the side with room.
fn beside(anchor: RECT, (width, height): (i32, i32), bounds: RECT, work: RECT, gap: i32) -> POINT {
    // A widget is lower than its taskbar, which must stay visible too.
    let anchor_top = anchor.top.min(work.bottom);
    let anchor_bottom = anchor.bottom.max(work.top);
    let middle = |start: i32, end: i32| (start + end) / 2;
    let tall = anchor.bottom - anchor.top > anchor.right - anchor.left;
    let (x, y) = if tall {
        let right = anchor.right.max(work.left) + gap;
        let left = anchor.left.min(work.right) - gap - width;
        let x = if right + width + gap <= bounds.right {
            right
        } else {
            left
        };
        (x, middle(anchor.top, anchor.bottom) - height / 2)
    } else {
        let above = anchor_top - gap - height;
        let y = if above >= bounds.top + gap {
            above
        } else {
            anchor_bottom + gap
        };
        (middle(anchor.left, anchor.right) - width / 2, y)
    };
    POINT {
        x: x.min(bounds.right - gap - width).max(bounds.left + gap),
        y: y.min(bounds.bottom - gap - height).max(bounds.top + gap),
    }
}

#[cfg(test)]
mod tests {
    use barometer_core::item::{Item, Look};
    use barometer_core::metrics::App;
    use barometer_core::reading::Reading;

    use super::*;
    use crate::picture;

    const SCREEN: RECT = rect(0, 0, 1920, 1200);

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn opens_on_the_side_with_room() {
        let size = (400, 300);
        // A taskbar at the bottom, at the top, at the left and at the right.
        let bottom = rect(0, 0, 1920, 1140);
        let at = beside(rect(20, 1150, 420, 1190), size, SCREEN, bottom, 10);
        assert_eq!((at.x, at.y), (20, 830));
        let top = rect(0, 60, 1920, 1200);
        let at = beside(rect(800, 10, 1200, 50), size, SCREEN, top, 10);
        assert_eq!((at.x, at.y), (800, 70));
        let left = rect(70, 0, 1920, 1200);
        let at = beside(rect(5, 300, 65, 500), size, SCREEN, left, 10);
        assert_eq!((at.x, at.y), (80, 250));
        let right = rect(0, 0, 1850, 1200);
        let at = beside(rect(1855, 1000, 1915, 1190), size, SCREEN, right, 10);
        assert_eq!((at.x, at.y), (1440, 890));
    }

    /// Also makes the picture for the README, with `BAROMETER_PICTURES` set to
    /// a folder.
    #[test]
    fn draws_the_details() {
        let now = Instant::now();
        let item = |reading| Item::new(reading, Look::Both);
        let settings = Settings {
            preferred_layout: LayoutMode::Custom,
            items: [
                Reading::CpuUse,
                Reading::GpuUse,
                Reading::CpuTemp,
                Reading::Ram,
            ]
            .map(item)
            .into(),
            history_seconds: 180,
            ..Settings::default()
        };
        let mut state = picture::example(&settings, now);
        let mut latest = state.latest().unwrap().clone();
        latest.apps = [
            ("Photos", 11.0, 1.2),
            ("Edge", 6.0, 2.4),
            ("Explorer", 1.0, 0.2),
        ]
        .map(|(name, cpu, memory)| App {
            name: name.into(),
            cpu,
            memory,
        })
        .into();
        state.push(latest, &settings);
        let mut renderer = Renderer::new().unwrap();
        let mut height = |big: bool, scale: f64| {
            let shown = Shown {
                details: state.details(&settings, big, now),
                settings: settings.clone(),
                theme: Theme::default(),
                anchor: RECT::default(),
                bounds: SCREEN,
                work: SCREEN,
                scale,
            };
            let surface = draw(&mut renderer, &shown).unwrap();
            if let Some(folder) = std::env::var_os("BAROMETER_PICTURES") {
                let (width, height) = (surface.width as u32, surface.height as u32);
                let file = barometer_core::png::write(width, height, &surface.rgba());
                let name = format!("details-{big}-{scale}.png");
                std::fs::write(std::path::Path::new(&folder).join(name), file).unwrap();
            }
            surface.height
        };
        let small = height(false, 1.0);
        assert!(height(true, 1.0) > small);
        assert!(height(true, 2.0) <= SCREEN.bottom);
    }

    #[test]
    fn stays_on_the_screen() {
        for anchor in [
            rect(-300, 1150, 100, 1190),
            rect(1800, 5, 2200, 45),
            rect(900, 500, 1300, 540),
        ] {
            let at = beside(anchor, (900, 700), SCREEN, SCREEN, 10);
            assert!(at.x >= 10 && at.x + 900 <= 1910, "{at:?}");
            assert!(at.y >= 10 && at.y + 700 <= 1190, "{at:?}");
        }
    }
}
