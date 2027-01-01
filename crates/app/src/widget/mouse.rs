//! What the mouse does on a widget: resting, clicking, scrolling, and pulling
//! its edges.

use std::time::{Duration, Instant};

use windows::core::Result;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::action::Action;
use barometer_core::config::Config;
use barometer_core::flow::ItemCells;
use barometer_core::placement::{Interval, SNAP};
use barometer_core::positions::Floating;
use barometer_core::settings::{Background, Scroll, Settings, WidthMode};

use super::mover::{dropped, floating_place, share_down};
use super::{with_pointer, with_widget, Ground, Notify, Widget, CLICK, HOVER, RELOAD};
use crate::monitors::distance;
use crate::sensors::pc;
use crate::{log, note, store};

/// How far the pointer moves before it counts as dragging, in logical pixels.
const SLACK: f64 = 4.0;
/// How wide the edges are that can be pulled.
const EDGE: f64 = 5.0;
/// How long the pointer has to rest until the details appear.
const REST: u32 = 450;
/// How much louder or quieter one step of the wheel is, in percent.
const LOUDER: f32 = 2.0;
/// A click can take the keyboard from the big panel, which closes it. If that
/// was this short ago, the click was meant to close it.
const JUST_NOW: Duration = Duration::from_millis(300);
/// Narrower than this nobody could grab it any more.
const NARROWEST: f64 = 24.0;

#[derive(Default)]
pub struct Mouse {
    /// The window under the pointer.
    inside: Option<isize>,
    pressed: Option<Press>,
    /// Waits for a second click.
    waiting: Option<isize>,
    /// Parts of a step that a fine wheel has turned.
    wheel: i32,
    pub held: Option<Held>,
    stretching: Option<Stretch>,
    carrying: Option<Carry>,
    /// The widget that the big panel belongs to.
    pub details: Option<isize>,
    /// The widget whose big panel the user has closed last, and when.
    pub closed: Option<(isize, Instant)>,
    /// The big panel was open when the button went down.
    pub closes: bool,
    /// The widget that shows the small one.
    pub resting: Option<isize>,
}

#[derive(Clone, Copy)]
struct Press {
    window: isize,
    at: POINT,
}

#[derive(Clone, Copy, PartialEq)]
enum Edge {
    Left,
    Right,
}

/// Where a widget was before the wheel brought another view. The next one can
/// be smaller, and the pointer must not fall off while it goes through them.
/// So all of this counts as the widget until the pointer leaves it.
#[derive(Clone, Copy)]
pub struct Held {
    pub window: isize,
    /// In physical pixels, on its taskbar or on the screen.
    pub area: RECT,
    /// The same along the taskbar.
    pub span: Interval,
}

/// An edge is being pulled.
struct Stretch {
    window: isize,
    edge: Edge,
    /// Where the pointer began, and where the widget was then.
    at: POINT,
    start: f64,
    length: f64,
    /// Where it starts now.
    new_start: f64,
    /// The setting for the width that it has now, once something changed.
    width: Option<i32>,
}

/// A floating widget follows the pointer.
struct Carry {
    window: isize,
    /// Where it was grabbed, in physical pixels from its corner.
    grip: (i32, i32),
    place: Floating,
}

impl Mouse {
    /// Where a widget starts while its edge is being pulled.
    pub fn stretched(&self, window: HWND) -> Option<f64> {
        let stretch = self.stretching.as_ref()?;
        (stretch.window == window.0 as isize).then_some(stretch.new_start)
    }

    /// The width that it has been pulled to counts more than the saved one.
    /// Otherwise it would jump back with the next readings.
    pub fn keep_width(&self, window: HWND, settings: &mut Settings) {
        let stretch = self.stretching.as_ref();
        let stretch = stretch.filter(|stretch| stretch.window == window.0 as isize);
        if let Some(width) = stretch.and_then(|stretch| stretch.width) {
            settings.width_mode = WidthMode::Custom;
            settings.width = width;
        }
    }

    /// Where a widget is while it follows the pointer.
    pub fn carried(&self, window: HWND) -> Option<Floating> {
        let carry = self.carrying.as_ref()?;
        (carry.window == window.0 as isize).then(|| carry.place.clone())
    }
}

enum Input {
    Move(POINT),
    Leave,
    Press(POINT),
    Release(POINT),
    Double(POINT),
    Middle,
    Right,
    Wheel(i32),
    /// The mouse belongs to another window now.
    Lost,
}

pub unsafe extern "system" fn view_proc(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    let pointer = || {
        let mut point = POINT {
            x: i32::from(l.0 as u16 as i16),
            y: i32::from((l.0 >> 16) as u16 as i16),
        };
        let _ = ClientToScreen(window, &mut point);
        point
    };
    let input = match message {
        // Clicking must not take the keyboard away from the window in use.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            let mut point = POINT::default();
            let _ = GetCursorPos(&mut point);
            let mut shape = IDC_ARROW;
            with_widget(|widget| {
                shape = widget.cursor(window, point);
                Ok(())
            });
            if let Ok(cursor) = LoadCursorW(None, shape) {
                SetCursor(Some(cursor));
            }
            return LRESULT(1);
        }
        WM_MOUSEMOVE => Input::Move(pointer()),
        WM_MOUSELEAVE => Input::Leave,
        WM_LBUTTONDOWN => Input::Press(pointer()),
        WM_LBUTTONUP => Input::Release(pointer()),
        WM_LBUTTONDBLCLK => Input::Double(pointer()),
        WM_MBUTTONUP => Input::Middle,
        WM_RBUTTONUP => Input::Right,
        WM_MOUSEWHEEL => Input::Wheel(i32::from((w.0 >> 16) as u16 as i16)),
        WM_CAPTURECHANGED => Input::Lost,
        _ => return DefWindowProcW(window, message, w, l),
    };
    with_pointer(window, message, |widget| widget.mouse_input(window, input))
}

impl Widget {
    fn view_at(&self, window: isize) -> Option<usize> {
        self.views
            .iter()
            .position(|v| v.window.0 as isize == window)
    }

    fn mouse_input(&mut self, window: HWND, input: Input) -> Result<()> {
        let window = window.0 as isize;
        let Some(index) = self.view_at(window) else {
            return Ok(());
        };
        match input {
            Input::Move(point) => self.pointer_moved(index, point),
            Input::Leave => self.pointer_left(index),
            Input::Press(point) => {
                self.rest_no_more();
                self.mouse.closes = self.mouse.details == Some(window)
                    || self.mouse.closed.is_some_and(|(closed, when)| {
                        closed == window && when.elapsed() < JUST_NOW
                    });
                if let Some(edge) = self.edge_at(index, point) {
                    self.grab_edge(index, edge, point);
                    return Ok(());
                }
                self.mouse.pressed = Some(Press { window, at: point });
                if self.views[index].ground.floats() {
                    // It could follow the pointer, however fast that is.
                    unsafe { SetCapture(self.views[index].window) };
                }
                Ok(())
            }
            Input::Release(point) => {
                let pressed = self.mouse.pressed.take();
                // Windows reports that at once, while this widget is busy.
                let _ = unsafe { ReleaseCapture() };
                if self.mouse.stretching.is_some() {
                    return self.finish_stretch();
                }
                if self.mouse.carrying.is_some() {
                    return self.put_down();
                }
                match pressed {
                    Some(press) if press.window == window => self.click(index, point),
                    _ => Ok(()),
                }
            }
            Input::Double(point) => {
                let action = self.views[index].settings.double_click.clone();
                if action == Action::Nothing || self.item_action(index, point).is_some() {
                    // Two quick clicks, for example on a button.
                    self.mouse.pressed = Some(Press { window, at: point });
                    return Ok(());
                }
                self.stop_timer(CLICK);
                self.mouse.waiting = None;
                self.perform(&action, Some(index))
            }
            Input::Middle => {
                self.rest_no_more();
                let action = self.views[index].settings.middle_click.clone();
                self.perform(&action, Some(index))
            }
            Input::Right => {
                // The details would appear on top of the menu.
                self.rest_no_more();
                let action = self.views[index].settings.right_click.clone();
                self.perform(&action, Some(index))
            }
            Input::Wheel(delta) => self.scroll(index, delta),
            Input::Lost => {
                self.mouse.pressed = None;
                self.put_down()?;
                self.finish_stretch()
            }
        }
    }

    fn pointer_moved(&mut self, index: usize, point: POINT) -> Result<()> {
        let window = self.views[index].window;
        // The widget that was held can be gone, for example with Explorer.
        if self.mouse.stretched(window).is_some() {
            return self.pull_edge(index, point);
        }
        if self.mouse.carried(window).is_some() {
            return self.carry(index, point);
        }
        if let Some(press) = self.mouse.pressed {
            let slack = SLACK * self.scale_of(index);
            let far = f64::from(
                (point.x - press.at.x)
                    .abs()
                    .max((point.y - press.at.y).abs()),
            );
            if self.views[index].ground.floats() && far > slack {
                self.mouse.pressed = None;
                self.mouse.held = None;
                let area = self.views[index].area();
                let view = &self.views[index];
                let positions = self.places.of(&view.name);
                self.mouse.carrying = Some(Carry {
                    window: press.window,
                    grip: (press.at.x - area.left, press.at.y - area.top),
                    place: floating_place(positions, view.ground.monitor()),
                });
                return self.carry(index, point);
            }
        }
        if self.mouse.inside != Some(window.0 as isize) {
            self.mouse.inside = Some(window.0 as isize);
            // Windows tells only once when the pointer leaves.
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: window,
                ..Default::default()
            };
            let _ = unsafe { TrackMouseEvent(&mut track) };
            if self.views[index].settings.hover_details && self.mouse.details.is_none() {
                self.start_timer(HOVER, REST);
            }
        }
        let hover = self.button_at(index, point);
        if hover != self.views[index].hover {
            self.views[index].hover = hover;
            self.draw(index, Instant::now())?;
        }
        Ok(())
    }

    fn pointer_left(&mut self, index: usize) -> Result<()> {
        self.mouse.inside = None;
        self.rest_no_more();
        if self.views[index].hover.take().is_some() {
            self.draw(index, Instant::now())?;
        }
        if self.mouse.held.take().is_some() {
            self.views[index].forget_place();
            self.refresh()?;
        }
        Ok(())
    }

    /// Lets the pointer stay on a widget whose next view may be smaller.
    fn hold(&mut self, index: usize) {
        let view = &self.views[index];
        let window = view.window.0 as isize;
        // There, the additional part would be seen.
        let blurred = view.ground.floats() && view.settings.background == Background::Blur;
        if self.mouse.inside != Some(window) || blurred {
            return;
        }
        if let (Some(placed), Some(span)) = (&view.placed, view.span) {
            let area = placed.area();
            self.mouse.held = Some(Held { window, area, span });
        }
    }

    /// The pointer has stayed on a widget for a while.
    pub fn rest(&mut self) -> Result<()> {
        self.stop_timer(HOVER);
        let index = self.mouse.inside.and_then(|window| self.view_at(window));
        let busy = self.mouse.details.is_some() || self.mover.is_some();
        if let Some(index) = index.filter(|_| !busy) {
            self.mouse.resting = self.mouse.inside;
            self.show_panel(index, false, true);
        }
        Ok(())
    }

    fn rest_no_more(&mut self) {
        self.stop_timer(HOVER);
        if self.mouse.resting.take().is_some() {
            self.panel.hide();
        }
    }

    fn click(&mut self, index: usize, point: POINT) -> Result<()> {
        if let Some(action) = self.item_action(index, point) {
            return self.perform(&action, Some(index));
        }
        let view = &self.views[index];
        if view.settings.double_click != Action::Nothing {
            self.mouse.waiting = Some(view.window.0 as isize);
            self.start_timer(CLICK, unsafe { GetDoubleClickTime() });
            return Ok(());
        }
        let action = view.settings.left_click.clone();
        self.perform(&action, Some(index))
    }

    /// It stayed at one click.
    pub fn first_click(&mut self) -> Result<()> {
        self.stop_timer(CLICK);
        let window = self.mouse.waiting.take();
        let Some(index) = window.and_then(|window| self.view_at(window)) else {
            return Ok(());
        };
        let action = self.views[index].settings.left_click.clone();
        self.perform(&action, Some(index))
    }

    fn scroll(&mut self, index: usize, delta: i32) -> Result<()> {
        const STEP: i32 = 120;
        self.mouse.wheel += delta;
        let steps = self.mouse.wheel / STEP;
        self.mouse.wheel %= STEP;
        if steps == 0 {
            return Ok(());
        }
        match self.views[index].settings.scroll {
            Scroll::Nothing => Ok(()),
            Scroll::Views => {
                self.hold(index);
                let action = if steps > 0 {
                    Action::PreviousView
                } else {
                    Action::NextView
                };
                self.perform(&action, Some(index))
            }
            Scroll::Volume => {
                super::actions::apart(move || pc::change_volume(steps as f32 * LOUDER));
                Ok(())
            }
        }
    }

    pub fn scale_of(&self, index: usize) -> f64 {
        match &self.views[index].ground {
            Ground::Bar(bar) => self.geometries.get(&bar.window).map_or(1.0, |g| g.scale),
            Ground::Screen(screen) => screen.scale,
        }
    }

    /// The item at a place on the screen, if a click there does something else
    /// than on the rest.
    fn button_at(&self, index: usize, point: POINT) -> Option<usize> {
        let view = &self.views[index];
        let area = view.area();
        let (x, y) = (
            f64::from(point.x - area.left),
            f64::from(point.y - area.top),
        );
        let layout = &view.placed.as_ref()?.layout;
        let inside = |cells: &&ItemCells| {
            let area = cells.area;
            x >= area.x && x < area.x + area.width && y >= area.y && y < area.y + area.height
        };
        let item = layout.items.iter().find(inside)?.index;
        view.settings.items.get(item)?.action().map(|_| item)
    }

    fn item_action(&self, index: usize, point: POINT) -> Option<Action> {
        let item = self.button_at(index, point)?;
        self.views[index].settings.items.get(item)?.action()
    }

    /// The edge at a place on the screen, if it can be pulled.
    fn edge_at(&self, index: usize, point: POINT) -> Option<Edge> {
        let view = &self.views[index];
        let upright = match &view.ground {
            Ground::Bar(bar) => self.geometries.get(&bar.window)?.taskbar.vertical,
            Ground::Screen(_) => false,
        };
        if !view.settings.drag_edges || upright {
            return None;
        }
        let area = view.area();
        let edge = (EDGE * self.scale_of(index)).round() as i32;
        // Something has to be left between them.
        let narrow = area.right - area.left < 4 * edge;
        if narrow || !(area.left..area.right).contains(&point.x) {
            return None;
        }
        if point.x < area.left + edge {
            Some(Edge::Left)
        } else if point.x >= area.right - edge {
            Some(Edge::Right)
        } else {
            None
        }
    }

    fn cursor(&self, window: HWND, point: POINT) -> windows::core::PCWSTR {
        let Some(index) = self.view_at(window.0 as isize) else {
            return IDC_ARROW;
        };
        if self.mouse.stretched(window).is_some() || self.edge_at(index, point).is_some() {
            IDC_SIZEWE
        } else if self.button_at(index, point).is_some() {
            IDC_HAND
        } else {
            IDC_ARROW
        }
    }

    /// Lets a floating widget follow the pointer, also to other screens.
    fn carry(&mut self, index: usize, point: POINT) -> Result<()> {
        let view = &self.views[index];
        let everywhere = self.settings_of(&view.name).all_monitors;
        let nearest = self
            .screens
            .iter()
            .min_by_key(|screen| distance(&screen.bounds, point));
        if let Some(screen) = nearest.filter(|_| !everywhere) {
            let ground = Ground::Screen(screen.clone());
            self.views[index].ground = ground;
        }
        let Some(geometry) = self.surroundings(index) else {
            return Ok(());
        };
        let view = &self.views[index];
        let Some(carry) = &self.mouse.carrying else {
            return Ok(());
        };
        let height = view.placed.as_ref().map_or(0.0, |p| p.layout.height);
        let length = view.span.map_or(0.0, |span| span.end - span.start);
        let (x, y) = (point.x - carry.grip.0, point.y - carry.grip.1);
        let start = f64::from(x - geometry.area.left) / geometry.scale;
        let way = (geometry.taskbar.length - length).max(1.0);
        let place = Floating {
            monitor: view.ground.monitor().path.clone(),
            x: (start / way).clamp(0.0, 1.0),
            y: share_down(&geometry, height, f64::from(y)),
        };
        if let Some(carry) = &mut self.mouse.carrying {
            carry.place = place;
        }
        self.views[index].forget_place();
        self.place(index)?;
        self.draw(index, Instant::now())
    }

    /// Keeps the place that a floating widget was carried to.
    fn put_down(&mut self) -> Result<()> {
        let Some(carry) = self.mouse.carrying.take() else {
            return Ok(());
        };
        let Some(index) = self.view_at(carry.window) else {
            return Ok(());
        };
        let name = self.views[index].name.clone();
        let base = self.settings_of(&name);
        self.places.of_mut(&name).float_at(&base, carry.place);
        self.save_places();
        for view in self.views.iter_mut().filter(|view| view.name == name) {
            view.forget_place();
        }
        self.arrange()?;
        self.refresh()
    }

    fn grab_edge(&mut self, index: usize, edge: Edge, at: POINT) {
        let view = &self.views[index];
        let Some(span) = view.span else { return };
        self.mouse.held = None;
        self.mouse.stretching = Some(Stretch {
            window: view.window.0 as isize,
            edge,
            at,
            start: span.start,
            length: span.end - span.start,
            new_start: span.start,
            width: None,
        });
        unsafe { SetCapture(view.window) };
    }

    fn pull_edge(&mut self, index: usize, point: POINT) -> Result<()> {
        let scale = self.scale_of(index);
        let Some(stretch) = &mut self.mouse.stretching else {
            return Ok(());
        };
        if point.x == stretch.at.x && stretch.width.is_none() {
            return Ok(());
        }
        let by = f64::from(point.x - stretch.at.x) / scale;
        let wanted = match stretch.edge {
            Edge::Left => stretch.length - by,
            Edge::Right => stretch.length + by,
        }
        .max(NARROWEST);
        if stretch.edge == Edge::Left {
            stretch.new_start = stretch.start + stretch.length - wanted;
        }
        // The network speed comes on top of the setting: what is too much the
        // first time is left out the second time.
        let mut width = wanted;
        for _ in 0..2 {
            let view = &mut self.views[index];
            view.settings.width_mode = WidthMode::Custom;
            view.settings.width = width.round() as i32;
            view.settings.sanitize();
            view.forget_place();
            self.place(index)?;
            let span = self.views[index].span;
            let much = span.map_or(0.0, |span| span.end - span.start - wanted);
            if much < 1.0 {
                break;
            }
            width -= much;
        }
        if let Some(stretch) = &mut self.mouse.stretching {
            stretch.width = Some(self.views[index].settings.width);
        }
        self.draw(index, Instant::now())
    }

    /// Keeps the new width and place.
    fn finish_stretch(&mut self) -> Result<()> {
        let Some(stretch) = self.mouse.stretching.take() else {
            return Ok(());
        };
        let Some((index, width)) = self.view_at(stretch.window).zip(stretch.width) else {
            return Ok(());
        };
        let view = &self.views[index];
        log!("pulled to {width}");
        let monitor = view.ground.monitor().clone();
        let name = view.name.clone();
        if let Some(geometry) = self.surroundings(index) {
            let placement = self.placement(index, &geometry, stretch.new_start)?;
            if let Some(placement) = placement {
                let base = self.settings_of(&name);
                let settings = self.views[index].settings.clone();
                let places = self.places.of_mut(&name);
                if self.views[index].ground.floats() {
                    let mut place = floating_place(places, &monitor);
                    place.x = placement.share(&geometry.taskbar);
                    places.float_at(&base, place);
                } else {
                    let dropped = dropped(&placement, &geometry, SNAP);
                    places.record(&base, &settings, &monitor.path, dropped);
                }
            }
        }
        let scope = self.scope_of(&name, &monitor.path, &["widthMode", "width"]);
        let keep = move |config: &mut Config| {
            let mut settings = config.settings(std::slice::from_ref(&scope), None);
            settings.width_mode = WidthMode::Custom;
            settings.width = width;
            config.store(&scope, &settings);
        };
        // At once, so that it doesn't jump back until the file is read again.
        keep(&mut self.config);
        let (path, places) = (self.path.clone(), self.places.clone());
        let notify = Notify(self.control.0 as isize);
        // The disk could be slow, and this thread must not wait.
        std::thread::spawn(move || {
            let saved =
                store::change(&path, keep).and_then(|()| store::save_places(&path, &places));
            if let Err(error) = saved {
                note!("the new width could not be saved: {error}");
            }
            notify.post(RELOAD);
        });
        self.take_effect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pulled_widget_keeps_its_width() {
        let window = |number: isize| HWND(number as *mut _);
        let pulled = |width| Mouse {
            stretching: Some(Stretch {
                window: 1,
                edge: Edge::Right,
                at: POINT::default(),
                start: 10.0,
                length: 80.0,
                new_start: 10.0,
                width,
            }),
            ..Mouse::default()
        };
        let saved = Settings {
            width_mode: WidthMode::Content,
            width: 80,
            ..Settings::default()
        };
        let kept = |mouse: &Mouse, number| {
            let mut settings = saved.clone();
            mouse.keep_width(window(number), &mut settings);
            (settings.width_mode, settings.width)
        };
        assert_eq!(kept(&pulled(Some(110)), 1), (WidthMode::Custom, 110));
        // The others keep theirs, and so does one that was only touched.
        assert_eq!(kept(&pulled(Some(110)), 2), (WidthMode::Content, 80));
        assert_eq!(kept(&pulled(None), 1), (WidthMode::Content, 80));
        assert_eq!(kept(&Mouse::default(), 1), (WidthMode::Content, 80));
    }
}
