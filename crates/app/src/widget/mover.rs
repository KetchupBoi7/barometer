//! Moving a widget with the mouse or the keyboard.
//!
//! While that lasts, a window on top of everything stands in for the widget.
//! It is no child of a taskbar, so it can be dragged from one to another.

use std::time::Instant;

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::color::{Color, Palette};
use barometer_core::lang::tr;
use barometer_core::layout::{CapacityBudgets, FontMetrics, Layout};
use barometer_core::placement::{self, Placement, Preferred, Spot, CLEARANCE, SNAP};
use barometer_core::positions::{Dropped, Floating, Positions};
use barometer_core::settings::{Place, Settings};

use super::view::Fade;
use super::{show_surface, with_pointer, Ground, Notify, View, Widget, CONTROL, MOVE_LEFT};
use crate::monitors::{distance, Monitor};
use crate::render::{Around, Backdrop};
use crate::taskbar::{self, Geometry};
use crate::{log, note, store};

pub const CLASS: PCWSTR = w!("BarometerMover");

const NO_ROOM: Color = Color::rgb(0xFF, 0x4D, 0x4D);
/// How far beside a taskbar the pointer may be, in logical pixels.
const REACH: f64 = 40.0;
/// How far an arrow key goes. With Ctrl it is one pixel.
const STEP: f64 = 10.0;
/// Close enough to count as being at a named place.
const EXACT: f64 = 0.5;

pub struct Mover {
    /// Which widget this is. The first one has no name.
    name: String,
    /// What counts for it wherever it is.
    base: Settings,
    frame: HWND,
    note: HWND,
    /// Gets the keyboard back afterwards.
    before: HWND,
    /// What will be saved. The widget's own ones stay as they are until then.
    positions: Positions,
    ground: Ground,
    /// What counts for it there.
    settings: Settings,
    budgets: CapacityBudgets,
    metrics: FontMetrics,
    placement: Option<Placement>,
    /// How far down a screen it is, as a share of the way.
    down: f64,
    /// For drawing where there is no room.
    last: Option<(Placement, f64)>,
    held: Option<Held>,
    /// It has had the keyboard. Windows can refuse that at first.
    active: bool,
}

/// The widget hangs on the mouse pointer.
#[derive(Clone, Copy)]
struct Held {
    /// Where it was grabbed, as a share of its width and of its height.
    grip: (f64, f64),
    pointer: POINT,
    /// The pointer is not on a taskbar.
    astray: bool,
}

impl Mover {
    /// Whether the moving picture stands in for this widget.
    pub fn replaces(&self, view: &View) -> bool {
        view.name == self.name && (!self.base.all_monitors || view.ground.is_same(&self.ground))
    }
}

enum Input {
    Grab(POINT),
    Drag(POINT),
    Release,
    Key(VIRTUAL_KEY, bool),
    Cancel,
}

pub unsafe extern "system" fn frame_proc(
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
        WM_SETCURSOR => {
            if let Ok(cursor) = LoadCursorW(None, IDC_SIZEALL) {
                SetCursor(Some(cursor));
            }
            return LRESULT(1);
        }
        WM_LBUTTONDOWN => {
            SetCapture(window);
            Input::Grab(pointer())
        }
        WM_MOUSEMOVE => Input::Drag(pointer()),
        WM_LBUTTONUP => {
            // Reports that the capture changed, which is the release.
            let _ = ReleaseCapture();
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => Input::Release,
        WM_RBUTTONUP | WM_CLOSE => Input::Cancel,
        WM_KEYDOWN => Input::Key(
            VIRTUAL_KEY(w.0 as u16),
            GetKeyState(i32::from(VK_CONTROL.0)) < 0,
        ),
        WM_ACTIVATE if w.0 & 0xffff == WA_INACTIVE as usize => {
            // Handled later: this can arrive while the widget is busy.
            Notify(CONTROL.get()).post(MOVE_LEFT);
            return LRESULT(0);
        }
        _ => return DefWindowProcW(window, message, w, l),
    };
    with_pointer(window, message, |widget| widget.move_input(input))
}

impl Widget {
    /// Also ends moving, when the hotkey is pressed a second time. `index` is
    /// the widget that was clicked, if any.
    pub fn start_moving(&mut self, index: Option<usize>) -> Result<()> {
        if self.mover.is_some() {
            return self.finish_moving(true);
        }
        let clicked = index.map(|index| &self.views[index]);
        let name = clicked.map_or(String::new(), |view| view.name.clone());
        let base = self.settings_of(&name);
        let mut positions = self.places.of(&name).clone();
        let home = self.home(&positions, &base);
        // With a widget on every monitor, the one that was clicked moves.
        let ground = match clicked.map(|view| view.ground.clone()) {
            Some(ground) if !home.as_ref().is_some_and(|home| home.is_same(&ground)) => {
                go_to(&mut positions, &base, &ground);
                ground
            }
            _ => match home {
                Some(home) => home,
                None => return Ok(()),
            },
        };
        let (settings, budgets, metrics) = self.fitted(&name, &ground, &Default::default())?;
        let create = |extended: WINDOW_EX_STYLE| unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | extended,
                CLASS,
                w!("Move barometer"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(self.instance),
                None,
            )
        };
        let frame = create(WINDOW_EX_STYLE(0))?;
        let note = create(WS_EX_TRANSPARENT | WS_EX_NOACTIVATE)?;
        log!("moving '{name}'");
        self.mover = Some(Mover {
            down: floating_place(&positions, ground.monitor()).y,
            name,
            base,
            frame,
            note,
            before: unsafe { GetForegroundWindow() },
            positions,
            ground,
            settings,
            budgets,
            metrics,
            placement: None,
            last: None,
            held: None,
            active: false,
        });
        // The other taskbars are looked at from now on too.
        self.listen();
        self.refresh()?;
        unsafe {
            let _ = ShowWindow(frame, SW_SHOW);
            let _ = SetForegroundWindow(frame);
        }
        // Notes whether that worked.
        self.redraw_mover()
    }

    pub fn finish_moving(&mut self, keep: bool) -> Result<()> {
        let Some(mover) = self.mover.take() else {
            return Ok(());
        };
        unsafe {
            if GetForegroundWindow() == mover.frame && IsWindow(Some(mover.before)).as_bool() {
                let _ = SetForegroundWindow(mover.before);
            }
            let _ = DestroyWindow(mover.note);
            let _ = DestroyWindow(mover.frame);
        }
        let changed = mover.positions != *self.places.of(&mover.name);
        let keep = keep && mover.placement.is_some() && changed;
        log!("moved: {keep}");
        if keep {
            *self.places.of_mut(&mover.name) = mover.positions;
            self.save_places();
        }
        for view in &mut self.views {
            view.forget_place();
            if view.name == mover.name {
                // It was there the whole time, as far as anyone could see.
                view.fade = Fade::shown();
            }
        }
        self.arrange()?;
        self.refresh()
    }

    pub fn save_places(&self) {
        // The disk could be slow, and this thread must not wait.
        let (path, places) = (self.path.clone(), self.places.clone());
        std::thread::spawn(move || {
            if let Err(error) = store::save_places(&path, &places) {
                note!("the place could not be saved: {error}");
            }
        });
    }

    /// Another window is active now. A click elsewhere means "it's fine here".
    pub fn move_left(&mut self) -> Result<()> {
        match &self.mover {
            Some(mover) if mover.active && unsafe { GetForegroundWindow() } != mover.frame => {
                self.release()?;
                self.finish_moving(true)
            }
            _ => Ok(()),
        }
    }

    /// Cancels if what the widget is on has gone.
    pub fn follow_bars(&mut self) -> Result<()> {
        let Some(mover) = &self.mover else {
            return Ok(());
        };
        let still_there = match &mover.ground {
            Ground::Bar(bar) => self.bars.iter().any(|known| known.window == bar.window),
            Ground::Screen(screen) => self.screens.iter().any(|known| known.path == screen.path),
        };
        if still_there {
            Ok(())
        } else {
            self.finish_moving(false)
        }
    }

    /// What counts for a widget on a ground, and how large its text is there.
    fn fitted(
        &self,
        name: &str,
        ground: &Ground,
        old: &CapacityBudgets,
    ) -> Result<(Settings, CapacityBudgets, FontMetrics)> {
        let settings = self.settings_for(name, ground.monitor());
        let budgets = self.state.budgets_for(&settings, old);
        let metrics = self.measure(&settings, &budgets)?;
        Ok((settings, budgets, metrics))
    }

    /// Turns to another taskbar or screen, where other settings can count.
    fn aim(&mut self, ground: Ground) -> Result<()> {
        let Some(mover) = &self.mover else {
            return Ok(());
        };
        if mover.ground.is_same(&ground) {
            return Ok(());
        }
        let fitted = self.fitted(&mover.name, &ground, &mover.budgets)?;
        if let Some(mover) = &mut self.mover {
            (mover.settings, mover.budgets, mover.metrics) = fitted;
            mover.ground = ground;
        }
        Ok(())
    }

    /// What is around the moving widget: the other ones keep their places.
    fn around_mover(&self) -> Option<Geometry> {
        let mover = self.mover.as_ref()?;
        let bar = match &mover.ground {
            Ground::Bar(bar) => bar,
            Ground::Screen(screen) => return Some(taskbar::of_screen(screen)),
        };
        let mut geometry = self.geometries.get(&bar.window)?.clone();
        let others = self
            .views
            .iter()
            .filter(|view| view.name != mover.name && view.ground.is_same(&mover.ground))
            .filter_map(|view| view.span);
        geometry.taskbar.occupied.extend(others);
        Some(geometry)
    }

    fn move_input(&mut self, input: Input) -> Result<()> {
        let geometry = self.around_mover();
        let Some(mover) = &mut self.mover else {
            return Ok(());
        };
        match input {
            Input::Grab(pointer) => {
                let mut area = RECT::default();
                unsafe { GetWindowRect(mover.frame, &mut area)? };
                let margin = geometry.map_or(0, |geometry| mover.margin(&geometry));
                let share = |at: i32, start: i32, end: i32| {
                    let length = end - start - 2 * margin;
                    f64::from(at - start - margin) / f64::from(length.max(1))
                };
                mover.held = Some(Held {
                    grip: (
                        share(pointer.x, area.left, area.right),
                        share(pointer.y, area.top, area.bottom),
                    ),
                    pointer,
                    astray: false,
                });
                Ok(())
            }
            Input::Drag(pointer) => match mover.held {
                Some(held) if held.pointer != pointer => self.drag(Held { pointer, ..held }),
                _ => Ok(()),
            },
            Input::Release => self.release(),
            Input::Key(key, precise) => self.move_key(key, precise),
            Input::Cancel => self.finish_moving(false),
        }
    }

    /// The taskbar or screen under the pointer.
    fn under(&self, pointer: POINT) -> Option<Ground> {
        let mover = self.mover.as_ref()?;
        if mover.ground.floats() {
            let nearest = self
                .screens
                .iter()
                .min_by_key(|screen| distance(&screen.bounds, pointer))?;
            return Some(Ground::Screen(nearest.clone()));
        }
        let known = self
            .bars
            .iter()
            .filter_map(|bar| Some((bar, self.geometries.get(&bar.window)?)));
        let (bar, geometry) =
            known.min_by_key(|(_, geometry)| distance(&geometry.area, pointer))?;
        let near = f64::from(distance(&geometry.area, pointer)) <= REACH * geometry.scale;
        near.then(|| Ground::Bar(bar.clone()))
    }

    fn drag(&mut self, held: Held) -> Result<()> {
        let ground = self.under(held.pointer);
        let astray = ground.is_none();
        if let Some(ground) = ground {
            self.aim(ground)?;
        }
        let geometry = self.around_mover();
        let Some(mover) = &mut self.mover else {
            return Ok(());
        };
        mover.held = Some(Held { astray, ..held });
        mover.placement = None;
        if let Some(geometry) = geometry.filter(|_| !astray) {
            let (pointer, area) = (held.pointer, geometry.area);
            let (along, grip) = if geometry.taskbar.vertical {
                (pointer.y - area.top, held.grip.1)
            } else {
                (pointer.x - area.left, held.grip.0)
            };
            let along = f64::from(along) / geometry.scale;
            // The widget can have another length there, which moves the grip.
            let mut length = mover.length();
            for _ in 0..2 {
                let start = along - grip * length;
                mover.placement = mover.resolve(&geometry, Spot::Offset(start), start);
                let new = mover.placement.as_ref();
                let new = new.map_or(length, |found| found.position.length);
                if new == length {
                    break;
                }
                length = new;
            }
            if let (Some(found), true) = (&mover.placement, mover.ground.floats()) {
                let height = found.layout.height * found.scale * geometry.scale;
                let top = f64::from(pointer.y) - held.grip.1 * height;
                mover.down = share_down(&geometry, height, top);
            }
        }
        self.redraw_mover()
    }

    fn release(&mut self) -> Result<()> {
        let geometry = self.around_mover();
        let Some(mover) = &mut self.mover else {
            return Ok(());
        };
        if mover.held.take().is_none() {
            return Ok(());
        }
        // Without room it goes back to the last place that had some.
        if let (Some(found), Some(geometry)) = (mover.placement.take(), geometry) {
            mover.record(&found, &geometry, SNAP);
            mover.placement = Some(found);
        }
        self.settle()
    }

    fn move_key(&mut self, key: VIRTUAL_KEY, precise: bool) -> Result<()> {
        let geometry = self.around_mover();
        let Some(mover) = &mut self.mover else {
            return Ok(());
        };
        let step = if precise { 1.0 } else { STEP };
        let floats = mover.ground.floats();
        let by = match key {
            VK_RETURN if mover.placement.is_some() => return self.finish_moving(true),
            VK_ESCAPE => return self.finish_moving(false),
            VK_HOME => {
                mover.positions.clear(&mover.base);
                return self.settle();
            }
            VK_TAB => {
                if let Some(ground) = self.next_ground() {
                    if let Some(mover) = &mut self.mover {
                        go_to(&mut mover.positions, &mover.base, &ground);
                    }
                }
                return self.settle();
            }
            VK_LEFT | VK_UP => -step,
            VK_RIGHT | VK_DOWN => step,
            _ => return Ok(()),
        };
        let (Some(found), Some(geometry)) = (mover.placement.clone(), geometry) else {
            return self.settle();
        };
        if floats && matches!(key, VK_UP | VK_DOWN) {
            let height = found.layout.height * found.scale * geometry.scale;
            let (top, way) = way_down(&geometry, height);
            let now = top + mover.down * way;
            mover.down = share_down(&geometry, height, now + by * geometry.scale);
            mover.record(&found, &geometry, EXACT);
        } else {
            let from = found.position.start;
            let taskbar = &geometry.taskbar;
            if let Some(next) = placement::step(&mover.settings, taskbar, from, by, &mover.metrics)
            {
                // No snapping, or it would be impossible to step away again.
                mover.record(&next, &geometry, EXACT);
            }
        }
        self.settle()
    }

    /// The taskbar or screen after the one with the moving widget.
    fn next_ground(&self) -> Option<Ground> {
        let mover = self.mover.as_ref()?;
        let all: Vec<Ground> = if mover.ground.floats() {
            self.screens.iter().cloned().map(Ground::Screen).collect()
        } else {
            self.bars.iter().cloned().map(Ground::Bar).collect()
        };
        let at = all.iter().position(|g| g.is_same(&mover.ground))?;
        all.get((at + 1) % all.len()).cloned()
    }

    /// Shows the place that would be kept now.
    fn settle(&mut self) -> Result<()> {
        let Some(mover) = &self.mover else {
            return Ok(());
        };
        let Some(ground) = self.home(&mover.positions, &mover.base) else {
            return self.finish_moving(false);
        };
        self.aim(ground)?;
        let geometry = self.around_mover();
        let Some(mover) = &mut self.mover else {
            return Ok(());
        };
        if let Some(geometry) = geometry {
            let monitor = mover.ground.monitor();
            let floating = floating_place(&mover.positions, monitor);
            let spot = if mover.ground.floats() {
                Spot::Share(floating.x)
            } else {
                mover.positions.spot(&mover.settings, &monitor.path)
            };
            let previous = mover.placement.as_ref();
            let previous = previous.map_or(0.0, |found| found.position.start);
            mover.down = floating.y;
            mover.placement = mover.resolve(&geometry, spot, previous);
        }
        self.redraw_mover()
    }

    /// New readings, or a change on a taskbar.
    pub fn refresh_mover(&mut self) -> Result<()> {
        let Some(mover) = &self.mover else {
            return Ok(());
        };
        let budgets = self.state.budgets_for(&mover.settings, &mover.budgets);
        let metrics = if budgets == mover.budgets {
            None
        } else {
            Some(self.measure(&mover.settings, &budgets)?)
        };
        let held = mover.held;
        if let (Some(mover), Some(metrics)) = (&mut self.mover, metrics) {
            mover.budgets = budgets;
            mover.metrics = metrics;
        }
        match held {
            Some(held) => self.drag(held),
            None => self.settle(),
        }
    }

    fn redraw_mover(&mut self) -> Result<()> {
        let now = Instant::now();
        for index in 0..self.views.len() {
            self.draw(index, now)?;
        }
        let Some(geometry) = self.around_mover() else {
            return Ok(()); // The scan is on its way.
        };
        let several = if self.fallback || self.mover.as_ref().is_some_and(|m| m.ground.floats()) {
            self.screens.len() > 1
        } else {
            self.bars.len() > 1
        };
        let Some(mover) = &mut self.mover else {
            return Ok(());
        };
        if let Some(placement) = &mover.placement {
            mover.last = Some((placement.clone(), geometry.scale));
        }
        mover.active |= unsafe { GetForegroundWindow() } == mover.frame;
        let Some(mover) = &self.mover else {
            return Ok(());
        };
        let mut frame = RECT::default();
        if let Some((shown, pixels)) = &mover.last {
            let (layout, font) = self.fit(&mover.settings, shown, *pixels)?;
            let palette = Palette::resolve(&mover.settings, self.theme);
            let scene = self
                .state
                .scene(&layout, &mover.settings, &palette, now, None);
            let margin = mover.margin(&geometry);
            let (color, corner) = match &mover.placement {
                Some(placement) => {
                    let color = Color {
                        a: 255,
                        ..palette.graph
                    };
                    (color, mover.corner(&geometry, placement, &layout))
                }
                None => (NO_ROOM, mover.unplaced(&geometry, &layout)),
            };
            let corner = POINT {
                x: corner.x - margin,
                y: corner.y - margin,
            };
            let around = Around {
                backdrop: Some(Backdrop { color, margin }),
                solid: false,
                ..Around::default()
            };
            let surface = self
                .renderer
                .draw((&layout).into(), &scene, &font, around)?;
            frame = RECT {
                left: corner.x,
                top: corner.y,
                right: corner.x + surface.width,
                bottom: corner.y + surface.height,
            };
            show_surface(mover.frame, surface, corner, u8::MAX)?;
        }
        let lines = mover.words(&geometry, several);
        let note = self.renderer.draw_note(
            &lines,
            &mover.settings.font_family,
            geometry.scale,
            self.theme.light,
        )?;
        let corner = beside(
            frame,
            (note.width, note.height),
            &geometry,
            mover.ground.monitor().bounds,
        );
        show_surface(mover.note, note, corner, u8::MAX)?;
        unsafe {
            SetWindowPos(
                mover.note,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
    }
}

impl Mover {
    /// How far the frame reaches beyond the widget, in pixels.
    fn margin(&self, geometry: &Geometry) -> i32 {
        match &self.last {
            Some((_, pixels)) if !geometry.taskbar.vertical => (3.0 * pixels).round() as i32,
            // A column is as wide as its taskbar: there is no space around it.
            _ => 0,
        }
    }

    fn length(&self) -> f64 {
        self.last
            .as_ref()
            .map_or(0.0, |(placement, _)| placement.position.length)
    }

    fn resolve(&self, geometry: &Geometry, spot: Spot, previous: f64) -> Option<Placement> {
        let preferred = Preferred { spot, previous };
        placement::resolve(&self.settings, &geometry.taskbar, preferred, &self.metrics)
    }

    /// Notes a place as the one to keep.
    fn record(&mut self, found: &Placement, geometry: &Geometry, within: f64) {
        let monitor = self.ground.monitor().path.clone();
        if self.ground.floats() {
            let place = Floating {
                monitor,
                x: found.share(&geometry.taskbar),
                y: self.down,
            };
            self.positions.float_at(&self.base, place);
        } else {
            let at = dropped(found, geometry, within);
            self.positions
                .record(&self.base, &self.settings, &monitor, at);
        }
    }

    /// The top left corner on the screen.
    fn corner(&self, geometry: &Geometry, found: &Placement, layout: &Layout) -> POINT {
        if self.ground.floats() {
            return floating_corner(geometry, found, layout, self.down);
        }
        let (x, y) = found.corner(&geometry.taskbar, geometry.scale);
        POINT {
            x: geometry.area.left + x as i32,
            y: geometry.area.top + y as i32,
        }
    }

    /// Without room: at the pointer, or else at the start of the taskbar.
    fn unplaced(&self, geometry: &Geometry, layout: &Layout) -> POINT {
        let (width, height) = (layout.width, layout.height);
        match self.held {
            Some(held) => {
                let (x, y) = if geometry.taskbar.vertical {
                    (width / 2.0, held.grip.1 * height)
                } else {
                    (held.grip.0 * width, height / 2.0)
                };
                POINT {
                    x: held.pointer.x - x as i32,
                    y: held.pointer.y - y as i32,
                }
            }
            None => POINT {
                x: geometry.area.left,
                y: geometry.area.top,
            },
        }
    }

    fn words(&self, geometry: &Geometry, several: bool) -> Vec<&'static str> {
        if self.held.is_some_and(|held| held.astray) {
            return vec![tr("Drop it on a taskbar")];
        }
        let Some(placement) = &self.placement else {
            return vec![tr("There is no room here")];
        };
        let within = if self.held.is_some() { SNAP } else { EXACT };
        let place = placement.place(&geometry.taskbar, within);
        let place = place.map(|place| match place {
            Place::BeforeStart => tr("Stays before the Start button"),
            Place::AfterApps => tr("Stays after the app buttons"),
            Place::BesideTray => tr("Stays beside the notification area"),
            Place::Offset => "",
        });
        if self.held.is_some() {
            return vec![place.unwrap_or(tr("Let go to put it here"))];
        }
        vec![
            place.unwrap_or(tr("Drag the widget, or use the arrow keys")),
            if several {
                tr("Enter: keep     Esc: cancel     Home: reset     Tab: next screen")
            } else {
                tr("Enter: keep     Esc: cancel     Home: reset")
            },
        ]
    }
}

/// Notes another taskbar or screen as the one with the widget.
fn go_to(positions: &mut Positions, base: &Settings, ground: &Ground) {
    let monitor = ground.monitor();
    if ground.floats() {
        let place = floating_place(positions, monitor);
        positions.float_at(base, place);
    } else {
        positions.move_to(base, &monitor.path);
    }
}

/// How to remember where a widget is on a taskbar.
pub fn dropped(placement: &Placement, geometry: &Geometry, within: f64) -> Dropped {
    match placement.place(&geometry.taskbar, within) {
        Some(place) => Dropped::At(place),
        None => Dropped::Share(placement.share(&geometry.taskbar)),
    }
}

/// Where a widget floats on a screen: at the bottom right until it is moved.
pub fn floating_place(positions: &Positions, monitor: &Monitor) -> Floating {
    let place = positions.floating();
    Floating {
        monitor: monitor.path.clone(),
        x: place.map_or(1.0, |place| place.x),
        y: place.map_or(1.0, |place| place.y),
    }
}

/// The highest place on a screen for something this tall, and how far down it
/// could go from there, in physical pixels.
fn way_down(geometry: &Geometry, height: f64) -> (f64, f64) {
    let edge = CLEARANCE * geometry.scale;
    let top = f64::from(geometry.area.top) + edge;
    let bottom = f64::from(geometry.area.bottom) - edge - height;
    (top, (bottom - top).max(0.0))
}

/// The share of that way at which something has its upper edge here.
pub fn share_down(geometry: &Geometry, height: f64, y: f64) -> f64 {
    let (top, way) = way_down(geometry, height);
    if way > 0.0 {
        ((y - top) / way).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The top left corner of a floating widget. `layout` is in physical pixels.
pub fn floating_corner(
    geometry: &Geometry,
    found: &Placement,
    layout: &Layout,
    down: f64,
) -> POINT {
    let (x, _) = found.corner(&geometry.taskbar, geometry.scale);
    let (top, way) = way_down(geometry, layout.height);
    POINT {
        x: geometry.area.left + x as i32,
        y: (top + way * down).round() as i32,
    }
}

/// Next to the widget, on the side away from the edge of the screen.
fn beside(frame: RECT, size: (i32, i32), geometry: &Geometry, monitor: RECT) -> POINT {
    let gap = (12.0 * geometry.scale) as i32;
    let area = geometry.area;
    let (middle_x, middle_y) = (
        (frame.left + frame.right) / 2,
        (frame.top + frame.bottom) / 2,
    );
    let (x, y) = if geometry.taskbar.vertical {
        let at_the_left = area.left <= monitor.left;
        let x = if at_the_left {
            frame.right + gap
        } else {
            frame.left - gap - size.0
        };
        (x, middle_y - size.1 / 2)
    } else {
        let above = frame.top - gap - size.1;
        let y = if above < monitor.top {
            frame.bottom + gap
        } else {
            above
        };
        (middle_x - size.0 / 2, y)
    };
    let edge = gap / 2;
    POINT {
        x: x.min(monitor.right - size.0 - edge)
            .max(monitor.left + edge),
        y: y.min(monitor.bottom - size.1 - edge)
            .max(monitor.top + edge),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Geometry {
        Geometry {
            window: 0,
            scale: 1.25,
            area: RECT {
                left: 1920,
                top: 100,
                right: 3840,
                bottom: 1140,
            },
            taskbar: Default::default(),
        }
    }

    #[test]
    fn a_floating_widget_stays_on_its_screen() {
        let screen = screen();
        let edge = 7.5;
        for share in [0.0, 0.3, 1.0] {
            let (top, way) = way_down(&screen, 60.0);
            let y = top + way * share;
            assert!(y >= 100.0 + edge && y + 60.0 <= 1140.0 - edge);
            assert!((share_down(&screen, 60.0, y) - share).abs() < 1e-9);
        }
        assert_eq!(share_down(&screen, 60.0, -500.0), 0.0);
        assert_eq!(share_down(&screen, 60.0, 5000.0), 1.0);
        // Taller than the screen.
        assert_eq!(share_down(&screen, 2000.0, 300.0), 0.0);
    }

    #[test]
    fn the_note_stays_visible() {
        let monitor = RECT {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1200,
        };
        let at = |left, top| RECT {
            left,
            top,
            right: left + 300,
            bottom: top + 60,
        };
        for frame in [at(1920, 0), at(3540, 1140), at(2500, 600)] {
            let corner = beside(frame, (250, 40), &screen(), monitor);
            assert!(corner.x >= 1920 && corner.x + 250 <= 3840);
            assert!(corner.y >= 0 && corner.y + 40 <= 1200);
            // It doesn't cover the widget.
            assert!(corner.y + 40 <= frame.top || corner.y >= frame.bottom);
        }
    }
}
