//! The panel beside the widget: every reading with its lowest, average and
//! highest value, or why it is missing. The big one has graphs and apps too.

use std::time::Instant;

use crate::alert::AlertLevel;
use crate::color::Palette;
use crate::format::{self, Units};
use crate::history::History;
use crate::lang::{fill, tr};
use crate::layout::{Face, Rect};
use crate::metrics::App;
use crate::reading::{Kind, Reading, Slot, Source, Value};
use crate::settings::{LayoutMode, Settings};
use crate::state::{Align, Graph, Scene, Shape, Text, WidgetState};

/// How much time the graphs of the big panel cover.
const SECONDS: i32 = 180;
/// Apps in each of the two lists.
const LISTED: usize = 5;
/// The program itself, among the apps.
pub const OWN_NAME: &str = "barometer";

#[derive(Clone, Debug)]
pub struct Block {
    pub slot: Slot,
    pub title: String,
    pub value: String,
    pub level: AlertLevel,
    /// Smaller lines below.
    pub notes: Vec<String>,
    /// The history, and the value that reaches the top of the graph.
    graph: Option<(History, f64)>,
}

#[derive(Clone, Debug)]
pub struct Details {
    pub blocks: Vec<Block>,
    pub apps: Vec<App>,
    pub big: bool,
    units: Units,
    interval: i32,
    now: Instant,
}

/// What the widget shows, without repeating anything.
pub(crate) fn shown(settings: &Settings) -> Vec<Slot> {
    let mut slots: Vec<Slot> = Vec::new();
    if settings.preferred_layout == LayoutMode::Custom {
        for item in &settings.items {
            slots.push(item.slot());
            slots.extend(item.detail_slot());
        }
    } else {
        use Reading::{CpuTemp, CpuUse, GpuTemp, GpuUse, NetDown, NetUp, Ram, Vram};
        slots.extend([CpuUse, CpuTemp, GpuUse, GpuTemp, Ram, Vram].map(Slot::from));
        if settings.show_network {
            slots.extend([NetDown, NetUp].map(Slot::from));
        }
    }
    let mut result: Vec<Slot> = Vec::new();
    for slot in slots {
        if slot.reading.kind() != Kind::Extra && !result.contains(&slot) {
            result.push(slot);
        }
    }
    result
}

impl WidgetState {
    /// Everything about what these settings show.
    pub fn details(&self, settings: &Settings, big: bool, now: Instant) -> Details {
        let units = settings.units();
        let blocks = shown(settings)
            .into_iter()
            .map(|slot| self.block(slot, settings, big, now))
            .collect();
        let apps = self.latest().map_or(Vec::new(), |s| s.apps.clone());
        Details {
            blocks,
            apps: if big { apps } else { Vec::new() },
            big,
            units,
            interval: settings.update_interval,
            now,
        }
    }

    fn block(&self, slot: Slot, settings: &Settings, big: bool, now: Instant) -> Block {
        let units = settings.units();
        let reading = slot.reading;
        let about = reading.about();
        let mut title = tr(about.title).to_owned();
        // For a sensor of another program, its own name says more.
        if !slot.source.is_empty() && about.source != Source::Command {
            title = match reading {
                Reading::Sensor | Reading::Fan => slot.source.clone(),
                _ => format!("{title} ({})", slot.source),
            };
        }
        let mut notes = Vec::new();
        let found = self.latest().map(|snapshot| snapshot.value(&slot));
        let value = match found {
            Some(Ok(value)) => {
                if let Some(memory) = value.amount {
                    let vram = reading == Reading::Vram;
                    notes.push(format::capacity(Some(memory), vram));
                }
                let named = value.kind.unwrap_or(about.kind) != Kind::Text
                    && !value.text.is_empty()
                    && value.text != slot.source;
                if named {
                    notes.push(tr(&value.text).into());
                }
                format::value(reading, Some(&value), units)
            }
            Some(Err(missing)) => {
                notes.push(missing.why());
                notes.extend(missing.fix().map(str::to_owned));
                format::missing(reading, Some(&missing), units)
            }
            None => {
                notes.push(tr("No readings at the moment.").into());
                format::value(reading, None, units)
            }
        };
        if let Some(stats) = self.stats(&slot) {
            let text = |number: f64| format::value(reading, Some(&Value::number(number)), units);
            notes.push(fill(
                tr("Lowest {}, average {}, highest {}"),
                &[
                    &text(stats.lowest),
                    &text(stats.average()),
                    &text(stats.highest),
                ],
            ));
        }
        let graph = (big && reading.has_graph())
            .then(|| {
                let top = self.top(&slot, SECONDS, now);
                self.history(&slot).map(|history| (history.clone(), top))
            })
            .flatten();
        Block {
            level: self.alert(&slot),
            slot,
            title,
            value,
            notes,
            graph,
        }
    }
}

/// Sizes in logical pixels.
const PADDING: f64 = 14.0;
const WIDTH: f64 = 296.0;
const GAP: f64 = 10.0;
const COLUMN_GAP: f64 = 22.0;
const ICON: f64 = 22.0;
const GRAPH: f64 = 34.0;

/// Places the parts of a panel one below the other, in as many columns as it
/// takes. Sizes in physical pixels.
struct Pen<'a, M> {
    scene: Scene,
    palette: &'a Palette,
    scale: f64,
    measure: M,
    x: f64,
    y: f64,
    lowest: f64,
    columns: usize,
}

impl<M: FnMut(&str, Face) -> (f64, f64)> Pen<'_, M> {
    fn px(&self, logical: f64) -> f64 {
        (logical * self.scale).round()
    }

    fn line(&mut self, face: Face) -> f64 {
        ((self.measure)("Ag", face).1 * 1.15).ceil()
    }

    fn text(&mut self, x: f64, width: f64, face: Face, align: Align, text: &str) -> &mut Text {
        let height = self.line(face);
        let opacity = match face {
            Face::Small => self.palette.opacity.label.max(0.6),
            Face::Icon => 0.8,
            _ => self.palette.opacity.value,
        };
        self.scene.texts.push(Text {
            rect: Rect {
                x: self.x + x,
                y: self.y,
                width,
                height,
            },
            text: text.into(),
            face,
            align,
            color: self.palette.text,
            opacity,
        });
        self.scene.texts.last_mut().expect("just added")
    }

    /// Breaks a text into lines that fit.
    fn wrap(&mut self, text: &str, face: Face, width: f64) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        for word in text.split_whitespace() {
            let longer = match lines.last() {
                Some(line) => format!("{line} {word}"),
                None => word.into(),
            };
            match lines.last_mut() {
                Some(line) if (self.measure)(&longer, face).0 <= width => *line = longer,
                _ => lines.push(word.into()),
            }
        }
        lines
    }

    /// Starts another column if this much doesn't fit below any more.
    fn make_room(&mut self, height: f64, tallest: f64) {
        let bottom = tallest - self.px(PADDING);
        if self.y > self.px(PADDING) && self.y + height > bottom {
            self.lowest = self.lowest.max(self.y);
            self.x += self.px(WIDTH + COLUMN_GAP);
            self.y = self.px(PADDING);
            self.columns += 1;
        }
    }
}

impl Details {
    /// The size and the content of the panel, in physical pixels. `measure`
    /// returns the width and height of a text at that scale.
    pub fn scene(
        &self,
        palette: &Palette,
        scale: f64,
        tallest: f64,
        measure: impl FnMut(&str, Face) -> (f64, f64),
    ) -> ((f64, f64), Scene) {
        let mut pen = Pen {
            scene: Scene::default(),
            palette,
            scale,
            measure,
            x: (PADDING * scale).round(),
            y: (PADDING * scale).round(),
            lowest: 0.0,
            columns: 1,
        };
        for block in &self.blocks {
            self.draw_block(&mut pen, block, tallest);
        }
        if self.big && !self.apps.is_empty() {
            self.draw_apps(&mut pen, tallest);
        }
        let padding = pen.px(PADDING);
        let columns = pen.columns as f64;
        let width = 2.0 * padding + columns * pen.px(WIDTH + COLUMN_GAP) + pen.px(WIDTH)
            - pen.px(WIDTH + COLUMN_GAP);
        let height = pen.lowest.max(pen.y) - pen.px(GAP) + padding;
        ((width, height.max(2.0 * padding)), pen.scene)
    }

    fn draw_block<M>(&self, pen: &mut Pen<'_, M>, block: &Block, tallest: f64)
    where
        M: FnMut(&str, Face) -> (f64, f64),
    {
        let width = pen.px(WIDTH);
        let icon = pen.px(ICON);
        let inner = width - icon;
        let title_line = pen.line(Face::Label);
        let small_line = pen.line(Face::Small);
        let mut lines = Vec::new();
        for note in &block.notes {
            lines.extend(pen.wrap(note, Face::Small, inner));
        }
        let graph = if block.graph.is_some() {
            pen.px(GRAPH) + pen.px(6.0)
        } else {
            0.0
        };
        let height = title_line + lines.len() as f64 * small_line + graph;
        pen.make_room(height, tallest);

        let color = match block.level {
            AlertLevel::Normal => pen.palette.text,
            AlertLevel::Warning => pen.palette.warning,
            AlertLevel::Critical => pen.palette.critical,
        };
        pen.text(
            0.0,
            icon,
            Face::Icon,
            Align::Start,
            block.slot.reading.about().icon,
        )
        .rect
        .height = title_line;
        let value_width = (pen.measure)(&block.value, Face::Label).0.ceil() + pen.px(4.0);
        let value_width = value_width.min(inner * 0.6);
        pen.text(
            icon,
            inner - value_width,
            Face::Label,
            Align::Start,
            &block.title,
        );
        pen.text(
            width - value_width,
            value_width,
            Face::Label,
            Align::End,
            &block.value,
        )
        .color = color;
        pen.y += title_line;
        for line in &lines {
            pen.text(icon, inner, Face::Small, Align::Start, line);
            pen.y += small_line;
        }
        if let Some((history, top)) = &block.graph {
            let rect = Rect {
                x: pen.x + icon,
                y: pen.y + pen.px(6.0),
                width: inner,
                height: pen.px(GRAPH),
            };
            let size = (rect.width / pen.scale, rect.height / pen.scale);
            let runs = history.runs(SECONDS, self.interval, size, self.now, *top);
            let last = runs.last().and_then(|run| run.last());
            let share = last.map_or(0.0, |(_, y)| 1.0 - f64::from(*y) / size.1);
            pen.scene.back.push(Shape::Box {
                rect,
                radius: pen.px(3.0),
                color: pen.palette.text,
                opacity: 0.05,
            });
            pen.scene.graphs.push(Graph {
                rect,
                runs,
                area: true,
                columns: Vec::new(),
                color: pen.palette.graph_at(share),
                opacity: pen.palette.opacity.graph,
            });
            pen.y += graph;
        }
        pen.y += pen.px(GAP);
    }

    fn draw_apps<M>(&self, pen: &mut Pen<'_, M>, tallest: f64)
    where
        M: FnMut(&str, Face) -> (f64, f64),
    {
        let size =
            |gib: f64| format::value(Reading::RamFree, Some(&Value::number(gib)), self.units);
        let percent = |cpu: f64| {
            let units = Units {
                decimals: true,
                ..self.units
            };
            format::value(Reading::CpuUse, Some(&Value::number(cpu)), units)
        };
        type Amount<'a> = &'a dyn Fn(&App) -> f64;
        type Written<'a> = &'a dyn Fn(f64) -> String;
        let lists: [(&str, Amount, Written); 2] = [
            ("Using the processor most", &|app| app.cpu, &percent),
            ("Using the most memory", &|app| app.memory, &size),
        ];
        let width = pen.px(WIDTH);
        for (title, amount, written) in lists {
            let mut apps: Vec<&App> = self.apps.iter().filter(|app| amount(app) > 0.0).collect();
            apps.sort_by(|a, b| amount(b).total_cmp(&amount(a)));
            apps.truncate(LISTED);
            if apps.is_empty() {
                continue; // How busy they are takes two looks.
            }
            let line = pen.line(Face::Value);
            let title_line = pen.line(Face::Label);
            pen.make_room(title_line + line * apps.len() as f64, tallest);
            pen.text(0.0, width, Face::Label, Align::Start, tr(title));
            pen.y += title_line;
            for app in apps {
                let value = written(amount(app));
                let value_width = (pen.measure)(&value, Face::Value).0.ceil() + pen.px(4.0);
                let room = width - value_width;
                pen.text(0.0, room, Face::Value, Align::Start, &app.name);
                pen.text(room, value_width, Face::Value, Align::End, &value);
                pen.y += line;
            }
            pen.y += pen.px(GAP);
        }
        if let Some(own) = self.apps.iter().find(|app| app.name == OWN_NAME) {
            let line = pen.line(Face::Small);
            pen.make_room(line, tallest);
            let text = fill(
                tr("barometer itself: {} of the processor, {} of memory"),
                &[&percent(own.cpu), &size(own.memory)],
            );
            pen.text(0.0, width, Face::Small, Align::Start, &text);
            pen.y += line + pen.px(GAP);
        }
    }

    /// The same in words, for screen readers.
    pub fn words(&self) -> String {
        let mut lines = Vec::new();
        for block in &self.blocks {
            lines.push(format!("{}: {}", block.title, block.value));
            lines.extend(block.notes.iter().cloned());
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Theme;
    use crate::explain::Missing;
    use crate::metrics::{Memory, Snapshot};
    use std::time::Duration;

    fn filled(settings: &Settings) -> (WidgetState, Instant) {
        let mut state = WidgetState::default();
        let start = Instant::now();
        let mut time = start;
        for second in 0..20 {
            time = start + Duration::from_secs(second);
            let mut snapshot = Snapshot::empty(time);
            snapshot.cpu = Some(second as f64);
            snapshot.gpu = Some(50.0);
            snapshot.card = "Some card".into();
            snapshot.ram = Some(Memory {
                percent: 50.0,
                used_gib: 16.0,
                total_gib: 32.0,
            });
            let missing = Err(Missing::NoCpuTemperature);
            snapshot.more.insert(Reading::CpuTemp.into(), missing);
            snapshot.apps = (0..9)
                .map(|n| App {
                    name: format!("app {n}"),
                    cpu: f64::from(n),
                    memory: 1.0 / f64::from(n + 1),
                })
                .chain([App {
                    name: OWN_NAME.into(),
                    cpu: 0.1,
                    memory: 0.02,
                }])
                .collect();
            state.push(snapshot, settings);
        }
        (state, time)
    }

    #[test]
    fn tells_what_is_shown_and_why_something_is_missing() {
        let settings = Settings::default();
        let (state, now) = filled(&settings);
        let details = state.details(&settings, false, now);
        assert_eq!(details.blocks.len(), 6);
        assert!(details.apps.is_empty());
        let words = details.words();
        for expected in [
            "Processor use: 19%",
            "Lowest 0%, average 10%, highest 19%",
            "Windows doesn't tell apps",
            "Start HWiNFO",
            "Some card",
            "16.0/32G",
        ] {
            assert!(words.contains(expected), "{expected} in {words}");
        }
    }

    #[test]
    fn a_list_without_apps_has_no_heading() {
        let settings = Settings::default();
        let (state, now) = filled(&settings);
        let palette = Palette::resolve(&settings, Theme::default());
        let mut details = state.details(&settings, true, now);
        let headings = |details: &Details| {
            let (_, scene) = details.scene(&palette, 1.0, 2000.0, |_, _| (6.0, 15.0));
            let texts = scene.texts.into_iter().map(|text| text.text);
            let found: Vec<String> = texts.filter(|t| t.starts_with("Using the")).collect();
            found.join(", ")
        };
        let both = "Using the processor most, Using the most memory";
        assert_eq!(headings(&details), both);
        for app in &mut details.apps {
            app.cpu = 0.0;
        }
        assert_eq!(headings(&details), "Using the most memory");
    }

    #[test]
    fn everything_stays_inside() {
        let settings = Settings {
            show_network: true,
            ..Settings::default()
        };
        let (state, now) = filled(&settings);
        let palette = Palette::resolve(&settings, Theme::default());
        // Every letter takes six pixels, and every line fifteen.
        let measure = |text: &str, _: Face| (text.chars().count() as f64 * 6.0, 15.0);
        for (big, tallest, one_column) in [
            (false, 900.0, true),
            (true, 2000.0, true),
            (true, 500.0, false),
            (true, 380.0, false),
        ] {
            let details = state.details(&settings, big, now);
            let ((width, height), scene) = details.scene(&palette, 1.0, tallest, measure);
            let columns = (width - 2.0 * PADDING + COLUMN_GAP) / (WIDTH + COLUMN_GAP);
            assert_eq!(columns.fract(), 0.0, "{tallest}");
            assert_eq!(columns == 1.0, one_column, "{tallest}");
            assert!(height <= tallest, "{height} > {tallest}");
            let graphs = scene.graphs.iter().map(|g| g.rect);
            for rect in scene.texts.iter().map(|t| t.rect).chain(graphs) {
                assert!(rect.x >= PADDING && rect.y >= PADDING, "{rect:?}");
                assert!(rect.x + rect.width <= width - PADDING + 0.5, "{rect:?}");
                assert!(rect.y + rect.height <= height, "{rect:?} in {height}");
            }
            // Only the two with readings have something to draw.
            assert_eq!(scene.graphs.len(), if big { 3 } else { 0 });
            let texts: Vec<&str> = scene.texts.iter().map(|t| t.text.as_str()).collect();
            assert_eq!(texts.contains(&"app 8"), big);
            assert_eq!(texts.iter().any(|t| t.starts_with("barometer itself")), big);
        }
    }
}
