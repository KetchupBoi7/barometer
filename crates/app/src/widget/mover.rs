//! Moving the widget with the mouse or the keyboard.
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
use barometer_core::placement::{self, Placement, Spot};
use barometer_core::positions::{Dropped, Positions};
use barometer_core::settings::Place;

use super::{show_surface, with_widget, Notify, Widget, MOVE_LEFT};
use crate::monitors::{distance, Bar};
use crate::render::Backdrop;
use crate::taskbar::Geometry;
use crate::{log, store};

pub const CLASS: PCWSTR = w!("BarometerMover");

const NO_ROOM: Color = Color::rgb(0xFF, 0x4D, 0x4D);
/// How far beside a taskbar the pointer may be, in logical pixels.
const REACH: f64 = 40.0;
/// How far an arrow key goes. With Ctrl it is one pixel.
const STEP: f64 = 10.0;

pub struct Mover {
    frame: HWND,
    note: HWND,
    /// Gets the keyboard back afterwards.
    before: HWND,
    /// What will be saved. The widget's own ones stay as they are until then.
    positions: Positions,
    bar: Bar,
    placement: Option<Placement>,
    /// For drawing where there is no room.
    last: Option<(Placement, f64)>,
    held: Option<Held>,
    /// It has had the keyboard. Windows can refuse that at first.
    active: bool,
}

/// The widget hangs on the mouse pointer.
#[derive(Clone, Copy)]
struct Held {
    /// Where it was grabbed, as a share of its length.
    grip: f64,
    pointer: POINT,
    /// The pointer is not on a taskbar.
    astray: bool,
}

impl Mover {
    /// Whether the moving picture is on this taskbar at the moment.
    pub fn is_on(&self, bar: &Bar) -> bool {
        *bar == self.bar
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
            if let Some(control) = super::running() {
                Notify(control.0 as isize).post(MOVE_LEFT);
            }
            return LRESULT(0);
        }
        _ => return DefWindowProcW(window, message, w, l),
    };
    with_widget(|widget| {
        if let Err(error) = widget.move_input(input) {
            log!("moving failed: {error}");
        }
    });
    LRESULT(0)
}

impl Widget {
    /// Also ends moving, when the hotkey is pressed a second time.
    pub fn start_moving(&mut self) -> Result<()> {
        if self.mover.is_some() {
            return self.finish_moving(true);
        }
        let Some(bar) = self.bar_for(&self.positions).cloned() else {
            return Ok(());
        };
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
        log!("moving");
        self.mover = Some(Mover {
            frame,
            note,
            before: unsafe { GetForegroundWindow() },
            positions: self.positions.clone(),
            bar,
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
        self.redraw()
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
        let keep = keep && mover.placement.is_some() && mover.positions != self.positions;
        log!("moved: {keep}");
        if keep {
            self.positions = mover.positions;
            // The disk could be slow, and this thread must not wait.
            let (config, positions) = (self.config.clone(), self.positions.clone());
            std::thread::spawn(move || {
                if let Err(error) = store::save_positions(&config, &positions) {
                    log!("the position could not be saved: {error}");
                }
            });
        }
        self.forget_places();
        self.arrange()?;
        self.refresh()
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

    /// Cancels if the taskbar the widget is on has gone.
    pub fn follow_bars(&mut self) -> Result<()> {
        match &self.mover {
            Some(mover) if !self.bars.contains(&mover.bar) => self.finish_moving(false),
            _ => Ok(()),
        }
    }

    fn move_input(&mut self, input: Input) -> Result<()> {
        let Some(mover) = &mut self.mover else {
            return Ok(());
        };
        match input {
            Input::Grab(pointer) => {
                let mut area = RECT::default();
                unsafe { GetWindowRect(mover.frame, &mut area)? };
                let geometry = self.geometries.get(&mover.bar.window);
                let vertical = geometry.is_some_and(|g| g.taskbar.vertical);
                let (at, start, end) = if vertical {
                    (pointer.y, area.top, area.bottom)
                } else {
                    (pointer.x, area.left, area.right)
                };
                mover.held = Some(Held {
                    grip: f64::from(at - start) / f64::from((end - start).max(1)),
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

    fn drag(&mut self, held: Held) -> Result<()> {
        let nearest = self
            .bars
            .iter()
            .filter_map(|bar| Some((bar, self.geometries.get(&bar.window)?)))
            .min_by_key(|(_, geometry)| distance(&geometry.area, held.pointer))
            .filter(|(_, geometry)| {
                f64::from(distance(&geometry.area, held.pointer)) <= REACH * geometry.scale
            })
            .map(|(bar, geometry)| (bar.clone(), geometry.clone()));
        let mut placement = None;
        if let Some((_, geometry)) = &nearest {
            let along = if geometry.taskbar.vertical {
                held.pointer.y - geometry.area.top
            } else {
                held.pointer.x - geometry.area.left
            };
            let along = f64::from(along) / geometry.scale;
            // The widget can have another length there, which moves the grip.
            let mut length = self.mover.as_ref().map_or(0.0, Mover::length);
            for _ in 0..2 {
                let start = along - held.grip * length;
                placement = self.resolve(geometry.window, Spot::Offset(start), start)?;
                let new = placement.as_ref().map_or(length, |p| p.position.length);
                if new == length {
                    break;
                }
                length = new;
            }
        }
        if let Some(mover) = &mut self.mover {
            mover.held = Some(Held {
                astray: nearest.is_none(),
                ..held
            });
            if let Some((bar, _)) = nearest {
                mover.bar = bar;
            }
            mover.placement = placement;
        }
        self.redraw()
    }

    fn release(&mut self) -> Result<()> {
        let Some(mover) = &mut self.mover else {
            return Ok(());
        };
        if mover.held.take().is_none() {
            return Ok(());
        }
        // Without room it goes back to the last place that had some.
        let geometry = self.geometries.get(&mover.bar.window);
        if let (Some(placement), Some(geometry)) = (&mover.placement, geometry) {
            let dropped = dropped(placement, geometry, placement::SNAP);
            let monitor = &mover.bar.monitor.path;
            mover.positions.record(&self.settings, monitor, dropped);
        }
        self.settle()
    }

    fn move_key(&mut self, key: VIRTUAL_KEY, precise: bool) -> Result<()> {
        let metrics = self.metrics()?;
        let Some(mover) = &mut self.mover else {
            return Ok(());
        };
        let step = if precise { 1.0 } else { STEP };
        let by = match key {
            VK_RETURN if mover.placement.is_some() => return self.finish_moving(true),
            VK_ESCAPE => return self.finish_moving(false),
            VK_HOME => {
                mover.positions.clear(&self.settings);
                return self.settle();
            }
            VK_TAB => {
                let at = self.bars.iter().position(|bar| *bar == mover.bar);
                let next = (at.unwrap_or(0) + 1) % self.bars.len().max(1);
                if let Some(bar) = self.bars.get(next) {
                    mover.positions.move_to(&self.settings, &bar.monitor.path);
                }
                return self.settle();
            }
            VK_LEFT | VK_UP => -step,
            VK_RIGHT | VK_DOWN => step,
            _ => return Ok(()),
        };
        let geometry = self.geometries.get(&mover.bar.window);
        if let (Some(placement), Some(geometry)) = (&mover.placement, geometry) {
            let from = placement.position.start;
            let taskbar = &geometry.taskbar;
            if let Some(next) = placement::step(&self.settings, taskbar, from, by, &metrics) {
                // No snapping, or it would be impossible to step away again.
                let dropped = dropped(&next, geometry, 0.5);
                let monitor = &mover.bar.monitor.path;
                mover.positions.record(&self.settings, monitor, dropped);
            }
        }
        self.settle()
    }

    /// Shows the place that would be kept now.
    fn settle(&mut self) -> Result<()> {
        let Some(mover) = &self.mover else {
            return Ok(());
        };
        let Some(bar) = self.bar_for(&mover.positions).cloned() else {
            return self.finish_moving(false);
        };
        let spot = mover.positions.spot(&self.settings, &bar.monitor.path);
        let previous = mover.placement.as_ref().map_or(0.0, |p| p.position.start);
        let placement = self.resolve(bar.window, spot, previous)?;
        if let Some(mover) = &mut self.mover {
            mover.bar = bar;
            mover.placement = placement;
        }
        self.redraw()
    }

    /// New readings, or a change on a taskbar.
    pub fn refresh_mover(&mut self) -> Result<()> {
        match &self.mover {
            None => Ok(()),
            Some(mover) => match mover.held {
                Some(held) => self.drag(held),
                None => self.settle(),
            },
        }
    }

    fn redraw(&mut self) -> Result<()> {
        for index in 0..self.views.len() {
            self.draw(index)?;
        }
        let Some(mover) = &mut self.mover else {
            return Ok(());
        };
        let Some(geometry) = self.geometries.get(&mover.bar.window) else {
            return Ok(()); // The scan is on its way.
        };
        if let Some(placement) = &mover.placement {
            mover.last = Some((placement.clone(), geometry.scale));
        }
        mover.active |= unsafe { GetForegroundWindow() } == mover.frame;
        let mover = self.mover.as_ref().expect("checked above");
        let mut frame = RECT::default();
        if let Some((shown, pixels)) = &mover.last {
            let (layout, font) = self.fit(shown, *pixels)?;
            let palette = Palette::resolve(&self.settings, self.theme);
            let scene = self
                .state
                .scene(&layout, &self.settings, &palette, Instant::now());
            // A column is as wide as its taskbar: there is no space around it.
            let margin = if geometry.taskbar.vertical {
                0
            } else {
                (3.0 * pixels).round() as i32
            };
            let (color, corner) = match &mover.placement {
                Some(placement) => {
                    let (x, y) = placement.corner(&geometry.taskbar, geometry.scale);
                    let area = geometry.area;
                    let color = Color {
                        a: 255,
                        ..palette.graph
                    };
                    (color, (area.left + x as i32, area.top + y as i32))
                }
                None => (NO_ROOM, mover.unplaced(geometry, &layout)),
            };
            let corner = POINT {
                x: corner.0 - margin,
                y: corner.1 - margin,
            };
            let surface =
                self.renderer
                    .draw(&layout, &scene, &font, Some(Backdrop { color, margin }))?;
            frame = RECT {
                left: corner.x,
                top: corner.y,
                right: corner.x + surface.width,
                bottom: corner.y + surface.height,
            };
            show_surface(mover.frame, surface, corner)?;
        }
        let lines = mover.words(geometry, self.bars.len() > 1);
        let note = self.renderer.draw_note(
            &lines,
            &self.settings.font_family,
            geometry.scale,
            self.theme.light,
        )?;
        let corner = beside(
            frame,
            (note.width, note.height),
            geometry,
            mover.bar.monitor.bounds,
        );
        show_surface(mover.note, note, corner)?;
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
    fn length(&self) -> f64 {
        self.last
            .as_ref()
            .map_or(0.0, |(placement, _)| placement.position.length)
    }

    /// Without room: at the pointer, or else at the start of the taskbar.
    fn unplaced(&self, geometry: &Geometry, layout: &barometer_core::layout::Layout) -> (i32, i32) {
        let (width, height) = (layout.width, layout.height);
        match self.held {
            Some(held) => {
                let (x, y) = if geometry.taskbar.vertical {
                    (width / 2.0, held.grip * height)
                } else {
                    (held.grip * width, height / 2.0)
                };
                (held.pointer.x - x as i32, held.pointer.y - y as i32)
            }
            None => (geometry.area.left, geometry.area.top),
        }
    }

    fn words(&self, geometry: &Geometry, several: bool) -> Vec<&'static str> {
        if self.held.is_some_and(|held| held.astray) {
            return vec!["Drop it on a taskbar"];
        }
        let Some(placement) = &self.placement else {
            return vec!["There is no room here"];
        };
        let within = if self.held.is_some() {
            placement::SNAP
        } else {
            0.5
        };
        let place = placement.place(&geometry.taskbar, within);
        let place = place.map(|place| match place {
            Place::BeforeStart => "Stays before the Start button",
            Place::AfterApps => "Stays after the app buttons",
            Place::BesideTray => "Stays beside the notification area",
            Place::Offset => "",
        });
        if self.held.is_some() {
            return vec![place.unwrap_or("Let go to put it here")];
        }
        vec![
            place.unwrap_or("Drag the widget, or use the arrow keys"),
            if several {
                "Enter: keep     Esc: cancel     Home: reset     Tab: next screen"
            } else {
                "Enter: keep     Esc: cancel     Home: reset"
            },
        ]
    }
}

fn dropped(placement: &Placement, geometry: &Geometry, within: f64) -> Dropped {
    match placement.place(&geometry.taskbar, within) {
        Some(place) => Dropped::At(place),
        None => Dropped::Share(placement.share(&geometry.taskbar)),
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
        let at_the_top = area.top <= monitor.top;
        let y = if at_the_top {
            frame.bottom + gap
        } else {
            frame.top - gap - size.1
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
