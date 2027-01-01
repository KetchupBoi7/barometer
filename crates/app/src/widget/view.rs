//! One window with a widget in it, on a taskbar or anywhere on a screen.

use std::time::{Duration, Instant};

use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::layout::{CapacityBudgets, FontMetrics, Layout};
use barometer_core::placement::Interval;
use barometer_core::settings::{Background, Settings};
use barometer_core::state::Scene;

use super::blur;
use crate::log;
use crate::monitors::{Bar, Monitor};
use crate::render::{Font, Surface};

pub const CLASS: windows::core::PCWSTR = w!("BarometerWidget");

/// What a widget is on.
#[derive(Clone, Debug, PartialEq)]
pub enum Ground {
    Bar(Bar),
    /// Free on a screen.
    Screen(Monitor),
}

impl Ground {
    pub fn monitor(&self) -> &Monitor {
        match self {
            Self::Bar(bar) => &bar.monitor,
            Self::Screen(monitor) => monitor,
        }
    }

    pub fn floats(&self) -> bool {
        matches!(self, Self::Screen(_))
    }

    /// The window of the taskbar, if it is one.
    pub fn bar(&self) -> Option<isize> {
        match self {
            Self::Bar(bar) => Some(bar.window),
            Self::Screen(_) => None,
        }
    }

    /// Whether it is the same taskbar or screen, whatever its size is now.
    pub fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Bar(a), Self::Bar(b)) => a.window == b.window,
            (Self::Screen(a), Self::Screen(b)) => a.path == b.path,
            _ => false,
        }
    }
}

pub struct View {
    /// Which widget this is. The first one has no name.
    pub name: String,
    pub ground: Ground,
    pub window: HWND,
    /// What counts for this one.
    pub settings: Settings,
    pub budgets: CapacityBudgets,
    pub metrics: Option<FontMetrics>,
    pub placed: Option<Placed>,
    /// Where it was before, along the taskbar.
    pub previous: f64,
    /// The part of the taskbar that it takes from the others.
    pub span: Option<Interval>,
    /// The part under the mouse.
    pub hover: Option<usize>,
    pub fade: Fade,
    shown: bool,
    words: String,
    /// How the window was made: whether it takes clicks and stays on top.
    kind: (bool, bool),
    blurred: Option<bool>,
}

pub struct Placed {
    pub layout: Layout,
    pub font: Font,
    /// Where the window's top left corner goes: on its taskbar, or on the screen.
    pub corner: POINT,
    /// How much larger the window is than the widget, on each side.
    pub space: RECT,
    /// What the window shows now, and how visible that is.
    pub drawn: Option<(Scene, u8)>,
}

impl Placed {
    /// The place of the whole window.
    pub fn area(&self) -> RECT {
        let (corner, space) = (self.corner, self.space);
        RECT {
            left: corner.x,
            top: corner.y,
            right: corner.x + space.left + self.layout.width as i32 + space.right,
            bottom: corner.y + space.top + self.layout.height as i32 + space.bottom,
        }
    }

    /// Makes the window large enough to cover this too. The widget in it stays
    /// where it is.
    pub fn reach(&mut self, area: RECT) {
        let own = self.area();
        let more = RECT {
            left: (own.left - area.left).max(0),
            top: (own.top - area.top).max(0),
            right: (area.right - own.right).max(0),
            bottom: (area.bottom - own.bottom).max(0),
        };
        self.corner.x -= more.left;
        self.corner.y -= more.top;
        self.space.left += more.left;
        self.space.top += more.top;
        self.space.right += more.right;
        self.space.bottom += more.bottom;
    }
}

/// Lets something appear or disappear within a moment.
#[derive(Clone, Copy, Debug)]
pub struct Fade {
    from: f64,
    to: f64,
    start: Instant,
}

const FADE: Duration = Duration::from_millis(160);

impl Fade {
    pub fn hidden() -> Self {
        Self {
            from: 0.0,
            to: 0.0,
            start: Instant::now(),
        }
    }

    pub fn shown() -> Self {
        Self {
            from: 1.0,
            to: 1.0,
            start: Instant::now(),
        }
    }

    pub fn turn(&mut self, visible: bool, slowly: bool, now: Instant) {
        let to = if visible { 1.0 } else { 0.0 };
        if to != self.to {
            *self = Self {
                from: if slowly { self.at(now) } else { to },
                to,
                start: now,
            };
        }
    }

    /// How visible it is, from 0 to 1.
    pub fn at(&self, now: Instant) -> f64 {
        let passed = now.saturating_duration_since(self.start).as_secs_f64();
        let share = (passed / FADE.as_secs_f64()).min(1.0);
        self.from + (self.to - self.from) * share
    }

    pub fn is_moving(&self, now: Instant) -> bool {
        self.from != self.to && now.saturating_duration_since(self.start) < FADE
    }
}

impl View {
    pub fn create(
        name: String,
        ground: Ground,
        settings: Settings,
        instance: HINSTANCE,
    ) -> Result<Self> {
        let kind = kind(&ground, &settings);
        let mut extended = WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        if !kind.0 {
            // Clicks go to what is behind it.
            extended |= WS_EX_TRANSPARENT;
        }
        let (style, parent) = match &ground {
            Ground::Bar(bar) => (WS_CHILD, Some(HWND(bar.window as *mut _))),
            Ground::Screen(_) => {
                if kind.1 {
                    extended |= WS_EX_TOPMOST;
                }
                (WS_POPUP, None)
            }
        };
        let window = unsafe {
            CreateWindowExW(
                extended,
                CLASS,
                w!("barometer"),
                style,
                0,
                0,
                0,
                0,
                parent,
                None,
                Some(instance),
                None,
            )?
        };
        Ok(Self {
            name,
            ground,
            window,
            settings,
            budgets: CapacityBudgets::default(),
            metrics: None,
            placed: None,
            previous: 0.0,
            span: None,
            hover: None,
            fade: Fade::hidden(),
            shown: false,
            words: String::new(),
            kind,
            blurred: None,
        })
    }

    /// Whether other settings need another window.
    pub fn suits(&self, settings: &Settings) -> bool {
        self.kind == kind(&self.ground, settings)
    }

    /// Takes over other settings and measures everything again if needed.
    pub fn change(&mut self, settings: Settings) {
        if settings != self.settings {
            self.settings = settings;
            self.forget_place();
            self.metrics = None;
            self.hover = None;
        }
    }

    pub fn forget_place(&mut self) {
        self.placed = None;
    }

    pub fn is_alive(&self) -> bool {
        unsafe { IsWindow(Some(self.window)) }.as_bool()
    }

    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// Where it is on the screen.
    pub fn area(&self) -> RECT {
        let mut area = RECT::default();
        let _ = unsafe { GetWindowRect(self.window, &mut area) };
        let space = self.placed.as_ref().map(|placed| placed.space);
        let space = space.unwrap_or_default();
        RECT {
            left: area.left + space.left,
            top: area.top + space.top,
            right: area.right - space.right,
            bottom: area.bottom - space.bottom,
        }
    }

    pub fn hide(&mut self) {
        if std::mem::take(&mut self.shown) {
            let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
        }
        // Drawn again before it is shown again.
        if let Some(placed) = &mut self.placed {
            placed.drawn = None;
        }
    }

    /// Shows the window, above the taskbar's own content.
    pub fn keep_on_top(&mut self) -> Result<()> {
        let mut flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
        let mut above = HWND_TOP;
        unsafe {
            if self.ground.floats() {
                if self.shown {
                    return Ok(());
                }
                if self.kind.1 {
                    above = HWND_TOPMOST;
                } else {
                    flags |= SWP_NOZORDER;
                }
            } else if self.shown && GetWindow(self.window, GW_HWNDPREV).is_err() {
                return Ok(());
            }
            self.shown = true;
            SetWindowPos(self.window, Some(above), 0, 0, 0, 0, flags)
        }
    }

    /// Lets a screen reader say what is shown.
    pub fn tell(&mut self, words: String) {
        if words != self.words {
            let _ = unsafe { SetWindowTextW(self.window, &HSTRING::from(&words)) };
            self.words = words;
        }
    }

    /// Blurs what is behind a floating widget, if that is wanted.
    pub fn blur(&mut self, light: bool) {
        let wanted = self.ground.floats() && self.settings.background == Background::Blur;
        let wanted = wanted.then_some(light);
        if wanted == self.blurred {
            return;
        }
        self.blurred = wanted;
        log!("blur: {}", blur::set(self.window, wanted));
        let corners = if wanted.is_some() && self.settings.corner_radius > 0 {
            DWMWCP_ROUNDSMALL
        } else {
            DWMWCP_DONOTROUND
        };
        // Unknown before Windows 11, which leaves square corners.
        let _ = unsafe {
            DwmSetWindowAttribute(
                self.window,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const corners).cast(),
                size_of_val(&corners) as u32,
            )
        };
    }

    pub fn destroy(self) {
        // Already gone if Explorer closed.
        if self.is_alive() {
            let _ = unsafe { DestroyWindow(self.window) };
        }
    }
}

fn kind(ground: &Ground, settings: &Settings) -> (bool, bool) {
    (
        // A floating one without the mouse could never be moved again.
        settings.mouse,
        ground.floats() && settings.floating_on_top,
    )
}

/// Puts a picture into a layered window, and the window at a position.
pub fn show_surface(window: HWND, surface: &Surface, corner: POINT, alpha: u8) -> Result<()> {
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
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            }),
            ULW_ALPHA,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades_in_and_turns_back() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut fade = Fade::hidden();
        assert_eq!(fade.at(after(500)), 0.0);
        fade.turn(true, true, start);
        assert!((fade.at(after(80)) - 0.5).abs() < 1e-9 && fade.is_moving(after(80)));
        fade.turn(true, true, after(100));
        assert_eq!(fade.at(after(160)), 1.0);
        assert!(!fade.is_moving(after(160)));
        fade.turn(false, true, after(200));
        fade.turn(true, true, after(280));
        assert!((fade.at(after(280)) - 0.5).abs() < 1e-9);
        fade.turn(false, false, after(300));
        assert_eq!(fade.at(after(300)), 0.0);
        assert!(!fade.is_moving(after(300)));
    }
}
