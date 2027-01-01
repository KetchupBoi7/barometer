//! The widget as it will look, at the top of every page, and small pictures of
//! what there is to choose from.
//!
//! Drawn by the widget's own code, on an imaginary taskbar with plenty of room.
//! It runs down the side if the real one does.

use std::collections::{BTreeSet, HashMap};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui::*;

use barometer_core::color;
use barometer_core::lang::{fill, tr};
use barometer_core::layout::WIDGET_HEIGHT;
use barometer_core::metrics::Snapshot;
use barometer_core::reading::Slot;
use barometer_core::settings::{LayoutMode, Settings, WidthMode};
use barometer_core::state::WidgetState;

use super::controls::{focus_ring, icon_button};
use crate::log;
use crate::picture::{self, Input, Painter as WidgetPainter, Picture, TASKBAR_HEIGHT};
use crate::sensors::{Needs, Worker};
use crate::taskbar;

const PADDING: f32 = 12.0;
/// How often something that moves is drawn again.
const FRAME: Duration = Duration::from_millis(66);

/// What the preview is drawn on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Backdrop {
    /// The colours of the real taskbar.
    #[default]
    Real,
    Dark,
    Light,
    /// See-through, with something colourful behind it.
    Photo,
}

const BACKDROPS: [(Backdrop, &str); 4] = [
    (Backdrop::Real, "Your taskbar"),
    (Backdrop::Dark, "A dark taskbar"),
    (Backdrop::Light, "A light taskbar"),
    (Backdrop::Photo, "A see-through taskbar"),
];

/// What someone did to the items in the preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    Select(usize),
    /// From one place to before another one.
    Move(usize, usize),
}

pub struct Preview {
    painter: Option<WidgetPainter>,
    worker: Worker,
    samples: Receiver<Snapshot>,
    state: WidgetState,
    theme: color::Theme,
    needs: Needs,
    /// Readings that a page shows in other places.
    also: BTreeSet<Slot>,
    /// The time that graphs end at. They only move with a new reading, as they
    /// do on the taskbar.
    now: Instant,
    drawn: Option<Drawn>,
    pub backdrop: Backdrop,
    /// These settings leave no room for anything.
    empty: bool,
}

struct Drawn {
    from: (Input, Instant),
    image: TextureHandle,
    words: String,
    /// In points, from the corner of the picture.
    items: Vec<(usize, Rect)>,
}

fn load(ctx: &Context, name: &str, picture: &Picture) -> TextureHandle {
    let size = [picture.width as usize, picture.height as usize];
    let image = ColorImage::from_rgba_premultiplied(size, &picture.rgba);
    ctx.load_texture(name, image, TextureOptions::NEAREST)
}

/// The taskbar behind a picture.
fn paint_taskbar(ui: &Ui, area: Rect, light: bool, photo: bool) {
    let painter = ui.painter();
    let border = ui.visuals().widgets.inactive.bg_stroke;
    let gray = if light { 0xEE } else { 0x1C };
    if !photo {
        // Windows' own colours, without the tint of the wallpaper.
        let fill = Color32::from_gray(gray);
        painter.rect(area, 6.0, fill, border, StrokeKind::Inside);
        return;
    }
    let colors = [
        Color32::from_rgb(0x1B, 0x4F, 0x9C),
        Color32::from_rgb(0x8E, 0x4B, 0xB8),
        Color32::from_rgb(0xE0, 0x7A, 0x4F),
        Color32::from_rgb(0xF2, 0xC1, 0x5B),
    ];
    let mut mesh = Mesh::default();
    for (index, color) in colors.into_iter().enumerate() {
        let x = lerp(area.x_range(), index as f32 / (colors.len() - 1) as f32);
        mesh.colored_vertex(pos2(x, area.top()), color);
        mesh.colored_vertex(
            pos2(x, area.bottom()),
            color.gamma_multiply(0.8).to_opaque(),
        );
        if index > 0 {
            let at = index as u32 * 2;
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at, at + 1);
        }
    }
    painter.add(mesh);
    let tint = Color32::from_gray(gray).gamma_multiply(0.45);
    painter.rect(area, 0.0, tint, border, StrokeKind::Inside);
}

/// Where a picture goes in the middle of an area. On whole pixels, or the text
/// would blur.
fn centered(ctx: &Context, area: Rect, image: &TextureHandle) -> Rect {
    let scale = ctx.pixels_per_point();
    let size = image.resolution_vec2() / scale;
    let corner = (area.center() - size / 2.0) * scale;
    let corner = pos2(corner.x.round(), corner.y.round()) / scale;
    Rect::from_min_size(corner, size)
}

const WHOLE: Rect = Rect {
    min: Pos2::ZERO,
    max: pos2(1.0, 1.0),
};

/// Before which item something dropped at a point goes.
fn target(items: &[(usize, Rect)], point: Pos2) -> Option<usize> {
    let near = |(_, area): &&(usize, Rect)| area.distance_sq_to_pos(point);
    let (index, area) = items.iter().min_by(|a, b| near(a).total_cmp(&near(b)))?;
    // Two in one column lie below each other.
    let stacked = items.iter().any(|(other, rect)| {
        other != index && rect.x_range().intersects(area.x_range().shrink(1.0))
    });
    let past = if stacked && area.x_range().contains(point.x) {
        point.y > area.center().y
    } else {
        point.x > area.center().x
    };
    Some(index + usize::from(past))
}

/// Moves one item, so that it stands before the one that was at `to`.
pub fn reorder<T>(items: &mut Vec<T>, from: usize, to: usize) {
    if from < items.len() && to <= items.len() {
        let item = items.remove(from);
        items.insert(if to > from { to - 1 } else { to }, item);
    }
}

impl Preview {
    pub fn new(settings: &Settings, ctx: &Context) -> Self {
        let (sender, samples) = mpsc::channel();
        let ctx = ctx.clone();
        let needs = Needs::new(settings.clone());
        let worker = Worker::start(needs.clone(), None, move |sample, _| {
            let _ = sender.send(sample);
            ctx.request_repaint();
        });
        Self {
            painter: WidgetPainter::new()
                .inspect_err(|error| log!("no preview: {error}"))
                .ok(),
            worker,
            samples,
            state: WidgetState::default(),
            theme: taskbar::theme(),
            needs,
            also: BTreeSet::new(),
            now: Instant::now(),
            drawn: None,
            backdrop: Backdrop::default(),
            empty: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.empty
    }

    /// Reads these too from now on.
    pub fn also_read(&mut self, slots: BTreeSet<Slot>) {
        if self.also != slots {
            self.also = slots;
            self.follow(&self.needs.settings.clone());
        }
    }

    /// Collects readings the way `settings` ask for. Restarting the sensors
    /// takes a moment, so this waits until a change is finished.
    pub fn follow(&mut self, settings: &Settings) {
        let mut needs = Needs::new(settings.clone());
        needs.wanted.extend(self.also.iter().cloned());
        let old = &self.needs;
        if !settings.same_history(&old.settings) {
            self.state.clear_history();
        }
        if !settings.same_sensors(&old.settings) || needs.wanted != old.wanted {
            self.worker.update(needs.clone());
        }
        self.needs = needs;
    }

    /// Made-up readings from now on, for pictures that others will see.
    #[cfg(test)]
    pub fn use_example(&mut self, settings: &Settings) {
        self.samples = mpsc::channel().1;
        self.now = Instant::now();
        self.state = picture::example(settings, self.now);
        self.drawn = None;
    }

    pub fn latest(&self) -> Option<&Snapshot> {
        self.state.latest()
    }

    /// Takes in what the sensors sent since the last frame.
    pub fn collect(&mut self, settings: &Settings) {
        while let Ok(sample) = self.samples.try_recv() {
            self.now = sample.captured_at;
            self.state.push(sample, settings);
            self.theme = taskbar::theme();
        }
    }

    /// A button to choose what the preview is drawn on.
    pub fn backdrops(&mut self, ui: &mut Ui) {
        let button = icon_button(ui, "\u{E7F4}", tr("Background of the preview"));
        Popup::menu(&button).show(|ui| {
            for (backdrop, name) in BACKDROPS {
                if ui
                    .selectable_label(self.backdrop == backdrop, tr(name))
                    .clicked()
                {
                    self.backdrop = backdrop;
                    ui.close();
                }
            }
        });
    }

    /// The colours that the preview is drawn for.
    pub fn theme(&self) -> color::Theme {
        let light = match self.backdrop {
            Backdrop::Real | Backdrop::Photo => return self.theme,
            Backdrop::Dark => false,
            Backdrop::Light => true,
        };
        let accents = taskbar::accents();
        color::Theme {
            light,
            high_contrast: None,
            accent: accents.map(|(dark, bright)| if light { bright } else { dark }),
        }
    }

    /// Draws the preview. With the custom layout, its items can be dragged.
    pub fn show(&mut self, ui: &mut Ui, settings: &Settings) -> Option<Edit> {
        let side = taskbar::side_width();
        let pixels_per_point = ui.ctx().pixels_per_point();
        // A column needs height. Readings and settings don't change it much, so
        // the page below stays where it is.
        let height = match (side, &self.drawn) {
            (Some(_), Some(drawn)) => {
                drawn.image.resolution_vec2().y / pixels_per_point + 2.0 * PADDING
            }
            _ => TASKBAR_HEIGHT as f32,
        };
        let size = vec2(ui.available_width(), height);
        let (bar, response) = ui.allocate_exact_size(size, Sense::hover());
        let theme = self.theme();
        paint_taskbar(ui, bar, theme.light, self.backdrop == Backdrop::Photo);

        if self.state.is_animated(settings) {
            self.now = Instant::now();
            self.state.animate(self.now);
            ui.ctx().request_repaint_after(FRAME);
        }
        let input = Input {
            settings: settings.clone(),
            theme,
            scale: f64::from(pixels_per_point),
            room: f64::from(bar.width() - 2.0 * PADDING),
            side,
            tray: taskbar::tray_width().filter(|_| settings.width_mode == WidthMode::MatchTray),
        };
        let from = (input, self.now);
        if self.drawn.as_ref().is_none_or(|drawn| drawn.from != from) {
            self.draw(ui.ctx(), from);
        }
        let Some(drawn) = &self.drawn else {
            if self.empty {
                let words = tr("Hidden at this width");
                let font = TextStyle::Small.resolve(ui.style());
                let gray = Color32::from_gray(0x80);
                ui.painter()
                    .text(bar.center(), Align2::CENTER_CENTER, words, font, gray);
                response.widget_info(|| {
                    let name = fill(tr("Preview: {}"), &[words]);
                    WidgetInfo::labeled(Role::Image, true, name)
                });
            }
            return None;
        };
        response.widget_info(|| {
            let name = fill(tr("Preview: {}"), &[&drawn.words]);
            WidgetInfo::labeled(Role::Image, true, name)
        });
        let place = centered(ui.ctx(), bar, &drawn.image);
        let painter = ui.painter().with_clip_rect(bar);
        painter.image(drawn.image.id(), place, WHOLE, Color32::WHITE);
        if settings.preferred_layout != LayoutMode::Custom {
            return None;
        }
        let items: Vec<(usize, Rect)> = drawn
            .items
            .iter()
            .map(|(index, area)| (*index, area.translate(place.min.to_vec2())))
            .collect();
        edit(ui, bar, &items, settings)
    }

    fn draw(&mut self, ctx: &Context, from: (Input, Instant)) {
        let Some(painter) = &mut self.painter else {
            return;
        };
        let picture = match painter.paint(&self.state, &from.0, from.1) {
            Ok(picture) => picture,
            Err(error) => {
                log!("preview failed: {error}");
                return;
            }
        };
        self.empty = picture.is_none();
        let scale = ctx.pixels_per_point();
        self.drawn = picture.map(|picture| Drawn {
            from,
            image: load(ctx, "preview", &picture),
            items: picture
                .items
                .iter()
                .map(|(index, area)| {
                    let corner = pos2(area.x as f32, area.y as f32) / scale;
                    let size = vec2(area.width as f32, area.height as f32) / scale;
                    (*index, Rect::from_min_size(corner, size))
                })
                .collect(),
            words: picture.words,
        });
    }
}

/// Lets the mouse and the keyboard pick up the items of the preview.
fn edit(ui: &mut Ui, bar: Rect, items: &[(usize, Rect)], settings: &Settings) -> Option<Edit> {
    let mut change = None;
    let accent = ui.visuals().selection.bg_fill;
    for (index, area) in items {
        let area = area.expand2(vec2(2.0, 0.0)).intersect(bar);
        let id = ui.scope_id().with(("item", *index));
        let response = ui.interact(area, id, Sense::click_and_drag());
        let name = settings
            .items
            .get(*index)
            .map_or("", |item| tr(item.reading.about().title));
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        let moving = response.dragged();
        if response.hovered() || moving {
            ui.ctx().set_cursor_icon(if moving {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Grab
            });
            let stroke = Stroke::new(1.5, accent);
            ui.painter()
                .rect_stroke(area, 4.0, stroke, StrokeKind::Inside);
        }
        focus_ring(ui, &response, 4.0);
        if response.clicked() {
            change = Some(Edit::Select(*index));
        }
        let pointer = response.interact_pointer_pos();
        let place = pointer.and_then(|point| target(items, point));
        let Some(place) = place.filter(|_| moving || response.drag_stopped()) else {
            continue;
        };
        if response.drag_stopped() {
            // Next to itself is where it was.
            if place != *index && place != *index + 1 {
                change = Some(Edit::Move(*index, place));
            }
            continue;
        }
        // A line shows where it would go.
        let before = items.iter().find(|(index, _)| *index == place);
        let last = items.iter().find(|(index, _)| *index + 1 == place);
        let line = match (before, last) {
            (Some((_, next)), Some((_, last))) if next.left() < last.right() => {
                // Below the one before it, in the same column.
                Some([next.left_top(), next.right_top()])
            }
            (Some((_, next)), _) => {
                let x = next.left() - 3.0;
                Some([pos2(x, bar.top() + 6.0), pos2(x, bar.bottom() - 6.0)])
            }
            (None, Some((_, last))) => {
                let x = last.right() + 3.0;
                Some([pos2(x, bar.top() + 6.0), pos2(x, bar.bottom() - 6.0)])
            }
            _ => None,
        };
        if let Some(line) = line {
            ui.painter().line_segment(line, Stroke::new(3.0, accent));
        }
    }
    change
}

/// Small pictures to choose from. They show made-up readings and stay as they
/// are, so they cost nothing once they are drawn.
pub struct Gallery {
    painter: Option<WidgetPainter>,
    pictures: HashMap<String, (Input, Option<TextureHandle>)>,
}

impl Gallery {
    pub fn new() -> Self {
        Self {
            painter: WidgetPainter::new().ok(),
            pictures: HashMap::new(),
        }
    }

    fn picture(&mut self, ctx: &Context, name: &str, input: Input) -> Option<&TextureHandle> {
        let known = self.pictures.get(name);
        if known.is_none_or(|(from, _)| *from != input) {
            let now = Instant::now();
            let state = picture::example(&input.settings, now);
            let painter = self.painter.as_mut();
            let picture = painter.and_then(|painter| painter.paint(&state, &input, now).ok()?);
            let picture = picture.map(|picture| load(ctx, name, &picture));
            self.pictures.insert(name.into(), (input, picture));
        }
        self.pictures.get(name)?.1.as_ref()
    }

    /// Shows them side by side, as many as fit. Returns the one that was
    /// clicked.
    pub fn choose(
        &mut self,
        ui: &mut Ui,
        narrowest: f32,
        choices: &[(&'static str, Settings)],
        chosen: Option<usize>,
        theme: color::Theme,
    ) -> Option<usize> {
        const GAP: f32 = 8.0;
        const HEIGHT: f32 = 84.0;
        let full = ui.available_width();
        let columns = ((full + GAP) / (narrowest + GAP)).floor().clamp(1.0, 4.0);
        let width = (full - (columns - 1.0) * GAP) / columns;
        let mut clicked = None;
        for (row, line) in choices.chunks(columns as usize).enumerate() {
            let (area, _) = ui.allocate_exact_size(vec2(full, HEIGHT), Sense::hover());
            for (column, (name, settings)) in line.iter().enumerate() {
                let index = row * columns as usize + column;
                let left = area.left() + column as f32 * (width + GAP);
                let tile = Rect::from_min_size(pos2(left, area.top()), vec2(width, HEIGHT));
                if self.tile(ui, tile, name, settings, chosen == Some(index), theme) {
                    clicked = Some(index);
                }
            }
            ui.add_space(GAP - ui.spacing().item_spacing.y);
        }
        clicked
    }

    fn tile(
        &mut self,
        ui: &mut Ui,
        tile: Rect,
        name: &'static str,
        settings: &Settings,
        chosen: bool,
        theme: color::Theme,
    ) -> bool {
        let id = ui.scope_id().with(name);
        let response = ui.interact(tile, id, Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, chosen, tr(name)));
        let visuals = ui.visuals();
        let border = if chosen {
            Stroke::new(2.0, visuals.selection.bg_fill)
        } else if response.hovered() {
            Stroke::new(1.0, visuals.weak_text_color())
        } else {
            visuals.window_stroke
        };
        ui.painter().rect(
            tile,
            6.0,
            visuals.faint_bg_color,
            border,
            StrokeKind::Inside,
        );
        let (bar, label) = tile
            .shrink(6.0)
            .split_top_bottom_at_y(tile.top() + 6.0 + TASKBAR_HEIGHT as f32);
        paint_taskbar(ui, bar, theme.light, false);
        let input = Input {
            settings: settings.clone(),
            theme,
            scale: f64::from(ui.ctx().pixels_per_point()),
            room: f64::from(bar.width() - 12.0),
            side: None,
            tray: None,
        };
        let ctx = ui.ctx().clone();
        if let Some(image) = self.picture(&ctx, name, input) {
            let place = centered(&ctx, bar, image);
            let painter = ui.painter().with_clip_rect(bar);
            painter.image(image.id(), place, WHOLE, Color32::WHITE);
        }
        let font = TextStyle::Small.resolve(ui.style());
        let color = ui.visuals().text_color();
        ui.painter()
            .text(label.center(), Align2::CENTER_CENTER, tr(name), font, color);
        focus_ring(ui, &response, 8.0);
        response.clicked()
    }
}

const _: () = assert!(WIDGET_HEIGHT <= TASKBAR_HEIGHT);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_where_something_is_dropped() {
        let item = |index: usize, x: f32, y: f32, width: f32, height: f32| {
            let corner = pos2(x, y);
            (index, Rect::from_min_size(corner, vec2(width, height)))
        };
        // Two stacked ones, then a tall one, then one alone.
        let items = [
            item(0, 0.0, 0.0, 100.0, 20.0),
            item(1, 0.0, 22.0, 100.0, 20.0),
            item(2, 110.0, 0.0, 40.0, 42.0),
            item(3, 160.0, 0.0, 60.0, 20.0),
        ];
        for (x, y, before) in [
            (10.0, 5.0, 0),
            (90.0, 15.0, 1),
            (50.0, 25.0, 1),
            (50.0, 40.0, 2),
            (115.0, 30.0, 2),
            (145.0, 10.0, 3),
            (165.0, 10.0, 3),
            (300.0, 10.0, 4),
        ] {
            assert_eq!(target(&items, pos2(x, y)), Some(before), "{x}, {y}");
        }
        assert_eq!(target(&[], Pos2::ZERO), None);
    }

    #[test]
    fn puts_items_in_another_order() {
        let moved = |from, to| {
            let mut items = vec!['a', 'b', 'c', 'd'];
            reorder(&mut items, from, to);
            items.into_iter().collect::<String>()
        };
        assert_eq!(moved(0, 2), "bacd");
        assert_eq!(moved(0, 4), "bcda");
        assert_eq!(moved(3, 0), "dabc");
        assert_eq!(moved(2, 2), "abcd");
        assert_eq!(moved(2, 3), "abcd");
        assert_eq!(moved(9, 0), "abcd");
    }
}
