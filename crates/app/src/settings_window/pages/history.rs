//! History: a graph for each reading that is kept, and how games went.
//!
//! All graphs have the same time from left to right. Pointing at one shows what
//! the others were at that moment.

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui::*;

use barometer_core::clock::Stamp;
use barometer_core::format;
use barometer_core::history::round_up;
use barometer_core::lang::{fill, tr};
use barometer_core::limits;
use barometer_core::reading::{Reading, Value};
use barometer_core::record::{self, Pair, Row, Session, KEPT};
use barometer_core::settings::Settings;

use crate::settings_window::controls::*;
use crate::settings_window::files::{self, Ask};
use crate::settings_window::{look, Window};
use crate::{chronicle, clock};

const LOOK_AGAIN: Duration = Duration::from_secs(30);
const MOST_GAMES: usize = 20;

/// How much time the graphs show.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Range {
    #[default]
    Hour,
    Day,
    Week,
}

impl Range {
    fn minutes(self) -> i64 {
        match self {
            Self::Hour => 60,
            Self::Day => 24 * 60,
            Self::Week => 7 * 24 * 60,
        }
    }

    /// How many minutes become one point, so that lines stay readable.
    fn step(self) -> i64 {
        match self {
            Self::Hour => 1,
            Self::Day => 10,
            Self::Week => 60,
        }
    }

    /// The times with a label.
    fn marks(self, now: i64) -> impl Iterator<Item = i64> {
        let every = match self {
            Self::Hour => 15,
            Self::Day => 6 * 60,
            Self::Week => 24 * 60,
        };
        let start = now - self.minutes();
        let first = start + (-start).rem_euclid(every);
        (first..=now).step_by(every as usize)
    }

    fn mark(self, minute: i64) -> String {
        if self == Self::Week {
            weekday(minute).into()
        } else {
            time_of_day(minute)
        }
    }
}

fn weekday(minute: i64) -> &'static str {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    // The first day of 1970 was a Thursday.
    tr(DAYS[minute.div_euclid(24 * 60).rem_euclid(7) as usize])
}

fn time_of_day(minute: i64) -> String {
    let stamp = Stamp::from_minutes(minute);
    format!("{:02}:{:02}", stamp.hour, stamp.minute)
}

struct Loaded {
    range: Range,
    now: i64,
    rows: Vec<Row>,
    games: Vec<Session>,
}

#[derive(Default)]
pub struct State {
    range: Range,
    loaded: Option<Loaded>,
    incoming: Option<Receiver<Loaded>>,
    looked: Option<Instant>,
    /// The minute that someone points at.
    pointed: Option<i64>,
    confirm: bool,
    /// What came of saving a spreadsheet.
    exported: Option<String>,
}

impl State {
    /// Reads the files again now and then, away from the window's thread.
    fn follow(&mut self, ctx: &Context, config: &std::path::Path) {
        if let Some(loaded) = self.incoming.as_ref().and_then(|r| r.try_recv().ok()) {
            self.loaded = Some(loaded);
            self.incoming = None;
        }
        let range = self.range;
        let other = self.loaded.as_ref().is_none_or(|l| l.range != range);
        let old = self
            .looked
            .is_none_or(|looked| looked.elapsed() > LOOK_AGAIN);
        if !(old || other) || self.incoming.is_some() {
            return;
        }
        self.looked = Some(Instant::now());
        let (sender, incoming) = mpsc::channel();
        let (ctx, config) = (ctx.clone(), config.to_owned());
        std::thread::spawn(move || {
            let now = clock::now().minutes();
            let rows = chronicle::load(&config, Stamp::from_minutes(now - range.minutes()));
            let _ = sender.send(Loaded {
                range,
                now,
                rows: record::condense(&rows, range.step()),
                games: chronicle::games(&config),
            });
            ctx.request_repaint();
        });
        self.incoming = Some(incoming);
    }
}

/// One reading over time.
struct Series {
    reading: Reading,
    points: Vec<(i64, Pair)>,
}

impl Series {
    fn of(rows: &[Row], index: usize) -> Self {
        let points = rows.iter().filter_map(|row| {
            let pair = row.values[index]?;
            Some((row.time.minutes(), pair))
        });
        Self {
            reading: KEPT[index],
            points: points.collect(),
        }
    }

    /// The average and the highest value of all of it.
    fn whole(&self) -> Pair {
        let sum: f64 = self.points.iter().map(|(_, (average, _))| average).sum();
        let highest = self.points.iter().map(|(_, (_, highest))| *highest);
        let count = self.points.len().max(1) as f64;
        (sum / count, highest.fold(0.0, f64::max))
    }

    /// The point nearest to a time, unless there was nothing then.
    fn at(&self, minute: i64, step: i64) -> Option<(i64, Pair)> {
        let near = self.points.iter().min_by_key(|(m, _)| (m - minute).abs())?;
        ((near.0 - minute).abs() <= step * 2).then_some(*near)
    }
}

impl Window {
    pub(super) fn history(&mut self, ui: &mut Ui) {
        if !is_searching() && self.settings.record_days > 0 {
            self.past(ui);
        }
        self.keeping(ui);
    }

    /// The graphs and the games.
    fn past(&mut self, ui: &mut Ui) {
        let state = &mut self.pages.history;
        state.follow(ui.ctx(), &self.path);
        ui.ctx().request_repaint_after(LOOK_AGAIN);

        ui.add_space(8.0);
        tabs(
            ui,
            &mut state.range,
            &[
                (Range::Hour, tr("Last hour").into()),
                (Range::Day, tr("Last day").into()),
                (Range::Week, tr("Last week").into()),
            ],
        );
        let Some(loaded) = &state.loaded else {
            hint(ui, "Reading the files.");
            return;
        };
        let series: Vec<Series> = (0..KEPT.len())
            .map(|index| Series::of(&loaded.rows, index))
            .filter(|series| series.points.len() > 1)
            .collect();
        if series.is_empty() {
            hint(
                ui,
                "Nothing from this time yet. barometer writes down one line each minute while it \
                 runs.",
            );
        } else {
            hint(
                ui,
                "The line is the average, and the shade above it goes up to the highest. Point \
                 at a graph, or use the arrow keys, to see one moment.",
            );
            ui.add_space(4.0);
            graphs(ui, &series, loaded, &mut state.pointed, &self.settings);
        }
        games(ui, &loaded.games, loaded.now, &self.settings);
    }

    /// What is kept, for how long and where.
    fn keeping(&mut self, ui: &mut Ui) {
        let export = ui.make_persistent_id("export history");
        if let Some(file) = self.files.answer(export) {
            let range = self.pages.history.range;
            let since = clock::now().minutes() - range.minutes();
            let rows = chronicle::load(&self.path, Stamp::from_minutes(since));
            let mut text = format!("{}\n", record::header());
            for row in &rows {
                text += &format!("{}\n", row.to_csv());
            }
            let result = std::fs::write(&file, text);
            self.pages.history.exported = Some(match result {
                Ok(()) => fill(tr("Saved as {}"), &[&file.display().to_string()]),
                Err(error) => fill(tr("That didn't work: {}"), &[&error.to_string()]),
            });
        }
        heading(ui, "Keeping");
        card(ui, |ui| {
            let s = &mut self.settings;
            slider(
                ui,
                "Days to keep",
                "The averages and highs of each minute stay on this PC. 0 keeps nothing.",
                &mut s.record_days,
                limits::RECORD_DAYS,
                "",
            );
            toggle(
                ui,
                "Summary after a game",
                "A notification with average and highest temperatures, after 5 minutes or more.",
                &mut s.game_summary,
            );
            if s.record_days == 0 {
                return;
            }
            let state = &mut self.pages.history;
            let details: Words = match &state.exported {
                Some(result) => result.clone().into(),
                None => "Every minute of the time chosen above, for Excel and others.".into(),
            };
            if button(ui, "Spreadsheet", details, "Save") {
                let ask = Ask::Save("barometer-history.csv", "Spreadsheet", "*.csv");
                self.files.ask(ui.ctx(), export, ask);
            }
            let title = "The files";
            let details = "One for each day. Forgetting removes all of them for good.";
            row(ui, title, details, CONTROL_WIDTH + 60.0, |ui| {
                if state.confirm {
                    if ui.button(tr("Cancel")).clicked() {
                        state.confirm = false;
                    }
                    if ui.add(main_button(tr("Forget all of it"), ui)).clicked() {
                        if let Err(error) = chronicle::forget(&self.path) {
                            state.exported = Some(error.to_string());
                        }
                        state.confirm = false;
                        state.loaded = None;
                        state.looked = None;
                    }
                    return;
                }
                state.confirm = ui.button(tr("Forget")).clicked();
                if ui.button(tr("Show them")).clicked() {
                    files::open_folder(&chronicle::folder(&self.path));
                }
            });
        });
    }
}

/// In two columns if there is room for them.
fn graphs(
    ui: &mut Ui,
    all: &[Series],
    loaded: &Loaded,
    pointed: &mut Option<i64>,
    settings: &Settings,
) {
    const GAP: f32 = 8.0;
    const HEIGHT: f32 = 168.0;
    let full = ui.available_width();
    let columns = if full >= 620.0 { 2 } else { 1 };
    let width = (full - GAP * (columns - 1) as f32) / columns as f32;
    let shown = *pointed;
    let mut now_pointed = None;
    for line in all.chunks(columns) {
        let (area, _) = ui.allocate_exact_size(vec2(full, HEIGHT), Sense::hover());
        for (column, series) in line.iter().enumerate() {
            let left = area.left() + column as f32 * (width + GAP);
            let tile = Rect::from_min_size(pos2(left, area.top()), vec2(width, HEIGHT));
            if !ui.is_rect_visible(tile) {
                continue;
            }
            if let Some(minute) = graph(ui, tile, series, loaded, shown, settings) {
                now_pointed = Some(minute);
            }
        }
        ui.add_space(GAP - ui.spacing().item_spacing.y);
    }
    if now_pointed != shown {
        *pointed = now_pointed;
        ui.ctx().request_repaint();
    }
}

/// Draws one. Returns the minute that the pointer or the arrow keys are at.
fn graph(
    ui: &mut Ui,
    tile: Rect,
    series: &Series,
    loaded: &Loaded,
    pointed: Option<i64>,
    settings: &Settings,
) -> Option<i64> {
    let reading = series.reading;
    let text = |number: f64| {
        let value = Value::number(number);
        format::value(reading, Some(&value), settings.units())
    };
    let title = tr(reading.about().title);
    let at = pointed.and_then(|minute| series.at(minute, loaded.range.step()));
    let (average, highest) = at.map_or_else(|| series.whole(), |(_, pair)| pair);
    let numbers = fill(
        tr("{} on average, {} at most"),
        &[&text(average), &text(highest)],
    );
    let details = match (pointed, at) {
        (Some(minute), None) => {
            let time = moment(minute, loaded.range);
            fill(tr("{}: nothing"), &[&time])
        }
        (Some(_), Some((minute, _))) => {
            format!("{}: {numbers}", moment(minute, loaded.range))
        }
        (None, _) => numbers,
    };

    let id = ui.scope_id().with(("graph", reading.key()));
    let response = ui.interact(tile, id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Image, true, format!("{title}: {details}")));
    let visuals = ui.visuals().clone();
    let painter = ui.painter_at(tile);
    painter.rect(
        tile,
        4.0,
        visuals.faint_bg_color,
        visuals.window_stroke,
        StrokeKind::Inside,
    );
    let small = TextStyle::Small.resolve(ui.style());
    let (ink, quiet) = (visuals.text_color(), visuals.weak_text_color());
    let corner = tile.left_top() + vec2(14.0, 10.0);
    painter.text(corner, Align2::LEFT_TOP, title, look::semibold(14.0), ink);
    let below = corner + vec2(0.0, 20.0);
    painter.text(below, Align2::LEFT_TOP, details, small.clone(), quiet);

    let top = reading
        .top()
        .unwrap_or_else(|| round_up(series.whole().1.max(1.0)));
    let lines = [0.0, 0.5, 1.0].map(|share| {
        let label = text(top * share);
        let label = painter.layout_no_wrap(label, small.clone(), quiet);
        (top * share, label)
    });
    // As wide as the longest number, such as "500 KB/s".
    let axis = lines.iter().map(|(_, label)| label.size().x);
    let axis = axis.fold(30.0, f32::max).ceil() + 22.0;
    let plot = Rect::from_min_max(
        tile.left_top() + vec2(axis, 54.0),
        tile.right_bottom() - vec2(16.0, 26.0),
    );
    let start = loaded.now - loaded.range.minutes();
    let x = |minute: i64| {
        let share = (minute - start) as f32 / loaded.range.minutes() as f32;
        lerp(plot.x_range(), share.clamp(0.0, 1.0))
    };
    let y = |number: f64| {
        let share = (number / top).clamp(0.0, 1.0) as f32;
        lerp(plot.bottom()..=plot.top(), share)
    };
    let hairline = Stroke::new(1.0, quiet.gamma_multiply(0.25));
    for (number, label) in lines {
        let height = y(number);
        painter.hline(plot.x_range(), height, hairline);
        let place = pos2(plot.left() - 8.0, height);
        let area = Align2::RIGHT_CENTER.anchor_size(place, label.size());
        painter.galley(area.min, label, quiet);
    }
    for minute in loaded.range.marks(loaded.now) {
        let place = pos2(x(minute), plot.bottom() + 6.0);
        // One at the very edge would be cut off.
        if (plot.left() + 12.0..plot.right() - 10.0).contains(&place.x) {
            let label = loaded.range.mark(minute);
            painter.text(place, Align2::CENTER_TOP, label, small.clone(), quiet);
        }
    }

    let color = visuals.selection.bg_fill;
    let shade = color.gamma_multiply(0.18);
    // Where barometer didn't run, there is no line.
    let gap = loaded.range.step() * 2;
    for part in series.points.chunk_by(|a, b| b.0 - a.0 <= gap) {
        let mut mesh = Mesh::default();
        for (index, (minute, (average, highest))) in part.iter().enumerate() {
            mesh.colored_vertex(pos2(x(*minute), y(*highest)), shade);
            mesh.colored_vertex(pos2(x(*minute), y(*average)), shade);
            if index > 0 {
                let at = index as u32 * 2;
                mesh.add_triangle(at - 2, at - 1, at);
                mesh.add_triangle(at - 1, at, at + 1);
            }
        }
        painter.add(mesh);
        let line: Vec<Pos2> = part
            .iter()
            .map(|(minute, (average, _))| pos2(x(*minute), y(*average)))
            .collect();
        if let [single] = line[..] {
            painter.circle_filled(single, 1.5, color);
        } else {
            painter.line(line, Stroke::new(2.0, color));
        }
    }
    if let Some(minute) = pointed {
        let place = at.map_or(minute, |(minute, _)| minute);
        painter.vline(x(place), plot.y_range(), Stroke::new(1.0, quiet));
        if let Some((minute, (average, _))) = at {
            let point = pos2(x(minute), y(average));
            painter.circle_filled(point, 6.0, visuals.faint_bg_color);
            painter.circle_filled(point, 4.0, color);
        }
    }
    focus_ring(ui, &response, 6.0);
    pointed_at(ui, &response, plot, pointed, loaded)
}

/// Which minute the pointer is at, or the arrow keys have gone to.
fn pointed_at(
    ui: &Ui,
    response: &Response,
    plot: Rect,
    pointed: Option<i64>,
    loaded: &Loaded,
) -> Option<i64> {
    let (length, step) = (loaded.range.minutes(), loaded.range.step());
    let start = loaded.now - length;
    if let Some(point) = response.hover_pos() {
        let share = (point.x - plot.left()) / plot.width();
        return Some(start + (share.clamp(0.0, 1.0) * length as f32) as i64);
    }
    if !response.has_focus() {
        return None;
    }
    // Without this, the arrow keys would go to the next graph.
    ui.memory_mut(|memory| {
        memory.set_focus_lock_filter(
            response.id,
            EventFilter {
                horizontal_arrows: true,
                ..EventFilter::default()
            },
        );
    });
    let steps = ui.input(|input| {
        let pressed = |key| input.num_presses(key) as i64;
        pressed(Key::ArrowRight) - pressed(Key::ArrowLeft)
    });
    match pointed {
        Some(minute) => Some((minute + steps * step).clamp(start, loaded.now)),
        None if steps != 0 => Some(loaded.now),
        None => None,
    }
}

fn moment(minute: i64, range: Range) -> String {
    match range {
        Range::Hour => time_of_day(minute),
        _ => format!("{} {}", weekday(minute), time_of_day(minute)),
    }
}

fn games(ui: &mut Ui, all: &[Session], now: i64, settings: &Settings) {
    if all.is_empty() {
        return;
    }
    heading(ui, "Games");
    card(ui, |ui| {
        for (index, game) in all.iter().take(MOST_GAMES).enumerate() {
            let start = game.start.minutes();
            // The name of a day only tells which one within a week.
            let day = if now - start < 6 * 24 * 60 {
                weekday(start).to_owned()
            } else {
                game.start.date()
            };
            let length = fill(tr("{} min"), &[&game.minutes.to_string()]);
            let when = format!("{day} {}, {length}", time_of_day(start));
            ui.push_id(("game", index), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                folded(ui, game.name.clone(), when, |ui| {
                    for line in game.lines(settings) {
                        row(ui, line, String::new(), 0.0, |_| {});
                    }
                });
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> i64 {
        Stamp::parse(text).unwrap().minutes()
    }

    #[test]
    fn labels_whole_hours_and_days() {
        let now = at("2027-01-01 14:07");
        let labels = |range: Range| {
            let marks = range.marks(now).map(|minute| range.mark(minute));
            marks.collect::<Vec<_>>().join(" ")
        };
        assert_eq!(labels(Range::Hour), "13:15 13:30 13:45 14:00");
        assert_eq!(labels(Range::Day), "18:00 00:00 06:00 12:00");
        assert_eq!(labels(Range::Week), "Sat Sun Mon Tue Wed Thu Fri");
    }

    #[test]
    fn finds_the_nearest_point_but_not_in_a_gap() {
        let row = |time: &str, average: f64, highest: f64| {
            let mut values = [None; KEPT.len()];
            values[0] = Some((average, highest));
            Row {
                time: Stamp::parse(time).unwrap(),
                values,
            }
        };
        let rows = [
            row("2027-01-01 10:00", 10.0, 20.0),
            row("2027-01-01 10:01", 30.0, 90.0),
            row("2027-01-01 10:30", 50.0, 60.0),
        ];
        let series = Series::of(&rows, 0);
        assert_eq!(series.whole(), (30.0, 90.0));
        let near = |time: &str| series.at(at(time), 1).map(|(_, pair)| pair.0);
        assert_eq!(near("2027-01-01 10:01"), Some(30.0));
        assert_eq!(near("2027-01-01 10:03"), Some(30.0));
        assert_eq!(near("2027-01-01 10:15"), None);
        assert_eq!(near("2027-01-01 10:29"), Some(50.0));
        assert!(Series::of(&rows, 1).points.is_empty());
    }
}
