//! Turns samples into the exact text, colours and lines to draw.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use crate::action::Action;
use crate::alert::AlertLevel;
use crate::color::{Color, Palette};
use crate::explain::Missing;
use crate::flow::{item_label, ItemCells};
use crate::format;
use crate::history::{round_up, Column, History, Run};
use crate::item::{Item, Look, Stat};
use crate::lang::tr;
use crate::layout::{label_of, CapacityBudgets, Face, Layout, Rect, CPU, GPU, RAM, VRAM};
use crate::metrics::{Memory, Snapshot};
use crate::reading::{Kind, Reading, Slot, Value};
use crate::runner;
use crate::settings::{Background, GraphStyle, LayoutMode, Settings};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Start,
    End,
    Center,
}

pub type Point = (f32, f32);

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub rect: Rect,
    pub text: String,
    pub face: Face,
    pub align: Align,
    pub color: Color,
    pub opacity: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub rect: Rect,
    pub color: Color,
    pub opacity: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Graph {
    pub rect: Rect,
    /// In logical pixels from the top left of `rect`.
    pub runs: Vec<Run>,
    /// Fills the space below the lines.
    pub area: bool,
    /// Instead of lines, each with its own colour.
    pub columns: Vec<(Column, Color)>,
    pub color: Color,
    pub opacity: f64,
}

/// Anything else. Sizes are physical pixels, like all rectangles here.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Box {
        rect: Rect,
        radius: f64,
        color: Color,
        opacity: f64,
    },
    /// Only its edge, inside the rectangle.
    Frame {
        rect: Rect,
        radius: f64,
        width: f64,
        color: Color,
        opacity: f64,
    },
    /// Part of a circle. Angles are degrees, clockwise from the top.
    Arc {
        center: Point,
        radius: f64,
        start: f64,
        sweep: f64,
        width: f64,
        color: Color,
        opacity: f64,
    },
    /// Connected points with round ends.
    Line {
        points: Vec<Point>,
        width: f64,
        color: Color,
        opacity: f64,
    },
}

/// Everything the widget shows, positioned within its layout.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    /// Behind everything else.
    pub back: Vec<Shape>,
    pub bars: Vec<Bar>,
    pub graphs: Vec<Graph>,
    pub shapes: Vec<Shape>,
    pub texts: Vec<Text>,
}

/// The extremes and the average of a reading since the start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    pub lowest: f64,
    pub highest: f64,
    sum: f64,
    count: f64,
}

impl Stats {
    fn new(value: f64) -> Self {
        Self {
            lowest: value,
            highest: value,
            sum: value,
            count: 1.0,
        }
    }

    fn add(&mut self, value: f64) {
        self.lowest = self.lowest.min(value);
        self.highest = self.highest.max(value);
        self.sum += value;
        self.count += 1.0;
    }

    pub fn average(&self) -> f64 {
        self.sum / self.count
    }

    pub fn get(&self, stat: Stat) -> Option<f64> {
        match stat {
            Stat::Now => None,
            Stat::Lowest => Some(self.lowest),
            Stat::Average => Some(self.average()),
            Stat::Highest => Some(self.highest),
        }
    }
}

/// How long history is kept for the details, even if the widget shows less.
const KEPT_SECONDS: i32 = 180;
/// Where a dial starts, in degrees from the top. It ends at the opposite side.
const DIAL_START: f64 = -135.0;

pub struct WidgetState {
    /// Whether the PC is being kept awake.
    pub awake: bool,
    latest: Option<Snapshot>,
    histories: BTreeMap<Slot, History>,
    alerts: BTreeMap<Slot, AlertLevel>,
    stats: BTreeMap<Slot, Stats>,
    budgets: CapacityBudgets,
    /// How many steps the cat has run, and until when that was counted.
    steps: (f64, Instant),
    start: Instant,
}

impl Default for WidgetState {
    fn default() -> Self {
        let start = Instant::now();
        Self {
            awake: false,
            latest: None,
            histories: BTreeMap::new(),
            alerts: BTreeMap::new(),
            stats: BTreeMap::new(),
            budgets: CapacityBudgets::default(),
            steps: (0.0, start),
            start,
        }
    }
}

impl WidgetState {
    /// Adds a sample. Returns true when the columns need re-measuring.
    pub fn push(&mut self, snapshot: Snapshot, settings: &Settings) -> bool {
        let time = snapshot.captured_at;
        let kept = settings.history_seconds.max(KEPT_SECONDS);
        let values = snapshot.values();
        // A reading that is missing now leaves a gap in its graph.
        let mut slots: BTreeSet<&Slot> = self.histories.keys().collect();
        let usual = [Reading::CpuUse, Reading::GpuUse].map(Slot::from);
        slots.extend(&usual);
        slots.extend(values.keys().filter(|slot| slot.reading.has_graph()));
        let slots: Vec<Slot> = slots.into_iter().cloned().collect();
        for slot in slots {
            let number = values.get(&slot).map(|value| value.number);
            let history = self.histories.entry(slot).or_default();
            history.push(time, number, kept);
        }
        self.histories.retain(|_, history| !history.is_empty());
        for (slot, value) in values.iter().filter(|(slot, _)| slot.reading.has_graph()) {
            if value.number.is_finite() {
                self.stats
                    .entry(slot.clone())
                    .and_modify(|stats| stats.add(value.number))
                    .or_insert(Stats::new(value.number));
            }
        }
        self.update_alerts(&values, settings);
        self.latest = Some(snapshot);
        self.refresh(settings)
    }

    /// Finds out how much room the texts need. Returns true if that changed.
    pub fn refresh(&mut self, settings: &Settings) -> bool {
        let budgets = self.budgets_for(settings, &self.budgets);
        let changed = budgets != self.budgets;
        self.budgets = budgets;
        changed
    }

    /// The same for a widget with other settings, which remembers its own.
    pub fn budgets_for(&self, settings: &Settings, old: &CapacityBudgets) -> CapacityBudgets {
        let latest = self.latest.as_ref();
        let mut budgets = CapacityBudgets {
            items: Vec::new(),
            ..old.clone()
        };
        for (memory, vram) in [
            (latest.and_then(|s| s.ram), false),
            (latest.and_then(|s| s.vram), true),
        ] {
            if let Some(text) = widest_capacity(memory, vram) {
                *if vram {
                    &mut budgets.vram
                } else {
                    &mut budgets.ram
                } = text;
            }
        }
        if settings.preferred_layout == LayoutMode::Custom {
            let units = settings.units();
            let value = |slot: &Slot| latest.and_then(|s| s.value(slot).ok());
            for (index, item) in settings.items.iter().enumerate() {
                let slot = item.slot();
                let now = value(&slot);
                let mut texts = [
                    format::widest(item.reading, now.as_deref(), units),
                    Vec::new(),
                ];
                if item.shows_amount() {
                    let vram = item.reading == Reading::Vram;
                    let amount = now.as_ref().and_then(|v| v.amount);
                    let text = widest_capacity(amount, vram);
                    texts[1] = vec![text.unwrap_or_else(|| format::NO_CAPACITY.into())];
                } else if let Some(detail) = item.detail_slot() {
                    let now = value(&detail);
                    texts[1] = format::widest(detail.reading, now.as_deref(), units);
                }
                // A sensor with changing digits must not move everything.
                if item.reading.kind() == Kind::Other {
                    let old = old.items.get(index).map(|old| &old[0]);
                    if let Some(old) = old.filter(|old| length(old) > length(&texts[0])) {
                        texts[0].clone_from(old);
                    }
                }
                budgets.items.push(texts);
            }
        }
        budgets
    }

    /// Clears old readings if collection has stopped.
    pub fn expire(&mut self, settings: &Settings, now: Instant) {
        let fresh = self
            .latest
            .as_ref()
            .is_some_and(|s| s.is_fresh(settings.update_interval, now));
        if !fresh {
            self.latest = None;
            self.alerts.clear();
        }
        let kept = settings.history_seconds.max(KEPT_SECONDS);
        for history in self.histories.values_mut() {
            history.prune(now, kept);
        }
    }

    /// Call when the interval changes: old samples don't fit.
    pub fn clear_history(&mut self) {
        self.histories.clear();
    }

    /// Starts highs, lows and averages again.
    pub fn clear_stats(&mut self) {
        self.stats.clear();
    }

    /// The readings on display, unless they expired.
    pub fn latest(&self) -> Option<&Snapshot> {
        self.latest.as_ref()
    }

    pub fn budgets(&self) -> &CapacityBudgets {
        &self.budgets
    }

    pub fn history(&self, slot: &Slot) -> Option<&History> {
        self.histories.get(slot)
    }

    pub fn stats(&self, slot: &Slot) -> Option<&Stats> {
        self.stats.get(slot)
    }

    pub fn alert(&self, slot: &Slot) -> AlertLevel {
        self.alerts.get(slot).copied().unwrap_or_default()
    }

    fn update_alerts(&mut self, values: &BTreeMap<Slot, Value>, settings: &Settings) {
        let before = std::mem::take(&mut self.alerts);
        for (slot, value) in values {
            if let Some(threshold) = settings.alert_for(slot.reading) {
                let level = before.get(slot).copied().unwrap_or_default();
                let level = level.next(Some(value.number), threshold);
                self.alerts.insert(slot.clone(), level);
            }
        }
    }

    /// What the widget shows, in words, for screen readers.
    pub fn words(&self, settings: &Settings) -> String {
        let Some(snapshot) = &self.latest else {
            return tr("barometer: no readings").into();
        };
        let units = settings.units();
        let mut words = Vec::new();
        for slot in crate::details::shown(settings) {
            let text = match snapshot.value(&slot) {
                Ok(value) => format::value(slot.reading, Some(&value), units),
                Err(Missing::CardAsleep) => tr("asleep").into(),
                Err(why) => format::missing(slot.reading, Some(&why), units),
            };
            words.push(format!("{} {text}", tr(slot.reading.about().title)));
        }
        words.join(", ")
    }

    /// The last values of a reading from 0 to 100, where that is the most it
    /// can be. The newest one comes last.
    pub fn shares(&self, slot: &Slot, count: usize, now: Instant) -> Vec<u8> {
        let top = self.top(slot, KEPT_SECONDS, now);
        let Some(history) = self.histories.get(slot).filter(|_| top > 0.0) else {
            return Vec::new();
        };
        let share = |value: f64| (value / top * 100.0).clamp(0.0, 100.0).round() as u8;
        history.latest(count).into_iter().map(share).collect()
    }

    /// Whether the picture changes between two samples.
    pub fn is_animated(&self, settings: &Settings) -> bool {
        let custom = settings.preferred_layout == LayoutMode::Custom;
        let shown = |looks: &dyn Fn(&Item) -> bool| custom && settings.items.iter().any(looks);
        let graphs = shown(&|item| item.look.has_history())
            || (settings.preferred_layout == LayoutMode::Full
                && (settings.show_cpu_graph || settings.show_gpu_graph));
        (settings.smooth_graphs && graphs)
            || shown(&|item| item.reading == Reading::Runner)
            || (settings.pulse && self.alerts.values().any(|l| *l == AlertLevel::Critical))
    }

    /// Lets the cat run on until now.
    pub fn animate(&mut self, now: Instant) {
        let (steps, since) = &mut self.steps;
        let time = now.saturating_duration_since(*since).as_secs_f64().min(1.0);
        let load = self.latest.as_ref().and_then(|s| s.cpu).unwrap_or(0.0);
        *steps = (*steps + time * runner::speed(load)) % 1000.0;
        *since = now;
    }

    /// The value that reaches the top of a graph.
    pub(crate) fn top(&self, slot: &Slot, seconds: i32, now: Instant) -> f64 {
        if let Some(top) = slot.reading.top() {
            return top;
        }
        // So that a little noise doesn't look like a lot.
        let least = match slot.reading.kind() {
            Kind::Rate => 100.0 * 1024.0,
            Kind::Power => 20.0,
            Kind::Frequency => 5000.0,
            Kind::Frames => 60.0,
            Kind::Delay => 50.0,
            Kind::Fan => 3000.0,
            Kind::Size => 1.0,
            _ => 0.0,
        };
        let peak = self.histories.get(slot);
        round_up(peak.map_or(0.0, |h| h.peak(seconds, now)).max(least))
    }
}

fn length(texts: &[String]) -> usize {
    let lengths = texts.iter().map(|text| text.chars().count());
    lengths.max().unwrap_or(0)
}

/// The longest text that this memory can lead to: all of it in use.
fn widest_capacity(memory: Option<Memory>, vram: bool) -> Option<String> {
    let memory = memory.filter(|m| m.total_gib.is_finite() && m.total_gib > 0.0)?;
    let full = Memory {
        used_gib: memory.used_gib.max(memory.total_gib),
        ..memory
    };
    Some(format::capacity(Some(full), vram))
}

/// Draws one scene. Everything that several parts of it need.
struct Painter<'a> {
    state: &'a WidgetState,
    layout: &'a Layout,
    settings: &'a Settings,
    palette: &'a Palette,
    now: Instant,
    /// 1, or less while a critical value pulses.
    pulse: f64,
    scene: Scene,
}

impl WidgetState {
    /// `hover` is the item under the mouse.
    pub fn scene(
        &self,
        layout: &Layout,
        settings: &Settings,
        palette: &Palette,
        now: Instant,
        hover: Option<usize>,
    ) -> Scene {
        let pulse = if settings.pulse {
            let time = now.saturating_duration_since(self.start).as_secs_f64();
            0.7 + 0.3 * (time * std::f64::consts::TAU / 1.2).cos()
        } else {
            1.0
        };
        let mut painter = Painter {
            state: self,
            layout,
            settings,
            palette,
            now,
            pulse,
            scene: Scene::default(),
        };
        painter.background();
        if layout.mode == LayoutMode::Custom {
            for cells in &layout.items {
                if let Some(item) = settings.items.get(cells.index) {
                    painter.item(item, cells, hover == Some(cells.index));
                }
            }
        } else {
            painter.usual();
        }
        painter.scene
    }
}

impl Painter<'_> {
    fn px(&self, logical: f64) -> f64 {
        logical * self.layout.scale
    }

    fn alert_or(&self, level: AlertLevel, normal: Color) -> Color {
        match level {
            AlertLevel::Normal => normal,
            AlertLevel::Warning => self.palette.warning,
            AlertLevel::Critical => self.palette.critical,
        }
    }

    fn background(&mut self) {
        let whole = Rect {
            x: 0.0,
            y: 0.0,
            width: self.layout.width,
            height: self.layout.height,
        };
        let radius = self.px(f64::from(self.settings.corner_radius));
        if self.settings.background != Background::Nothing {
            self.scene.back.push(Shape::Box {
                rect: whole,
                radius,
                color: self.palette.card,
                opacity: f64::from(self.settings.background_opacity) / 100.0,
            });
        }
        if self.settings.border {
            self.scene.back.push(Shape::Frame {
                rect: whole,
                radius,
                width: self.px(1.0).round().max(1.0),
                color: self.palette.text,
                opacity: 0.22,
            });
        }
        if self.settings.dividers && !self.layout.column {
            for x in self.column_starts().into_iter().skip(1) {
                let x = x - self.px(f64::from(self.settings.column_gap)) / 2.0;
                self.scene.back.push(Shape::Box {
                    rect: Rect {
                        x: x.round(),
                        y: self.px(5.0),
                        width: self.px(1.0).round().max(1.0),
                        height: self.layout.height - self.px(10.0),
                    },
                    radius: 0.0,
                    color: self.palette.text,
                    opacity: 0.22,
                });
            }
        }
    }

    /// Where the columns begin, from the left.
    fn column_starts(&self) -> Vec<f64> {
        let layout = self.layout;
        let mut starts: Vec<f64> = if layout.mode == LayoutMode::Custom {
            layout.items.iter().map(|item| item.area.x).collect()
        } else {
            let first = [CPU, GPU, RAM, VRAM].map(|cell| (cell, layout.cells[cell]));
            let shown = first.into_iter().filter(|(cell, _)| {
                let group = &layout.cells[*cell..*cell + 3];
                group.iter().any(|rect| rect.width > 0.0)
            });
            let net = layout
                .net_cells
                .iter()
                .flat_map(|cells| [cells[0], cells[2]]);
            shown
                .map(|(_, rect)| rect)
                .chain(net)
                .map(|r| r.x)
                .collect()
        };
        starts.sort_by(f64::total_cmp);
        starts.dedup();
        starts
    }

    fn text(&mut self, rect: Rect, text: String, face: Face, align: Align, level: AlertLevel) {
        if rect.width <= 0.0 || text.is_empty() {
            return;
        }
        let mut opacity = if face == Face::Value {
            self.palette.opacity.value
        } else {
            self.palette.opacity.label
        };
        if level == AlertLevel::Critical {
            opacity *= self.pulse;
        }
        let color = self.alert_or(level, self.palette.text);
        if self.settings.alert_marks && level != AlertLevel::Normal {
            let line = self.px(1.0).round().max(1.0);
            self.scene.shapes.push(if level == AlertLevel::Critical {
                Shape::Frame {
                    rect,
                    radius: self.px(3.0),
                    width: line,
                    color,
                    opacity,
                }
            } else {
                Shape::Box {
                    rect: Rect {
                        y: rect.y + rect.height - line,
                        height: line,
                        ..rect
                    },
                    radius: 0.0,
                    color,
                    opacity,
                }
            });
        }
        self.scene.texts.push(Text {
            rect,
            text,
            face,
            align,
            color,
            opacity,
        });
    }

    /// The four layouts of the original mod.
    fn usual(&mut self) {
        let latest = self.state.latest.as_ref();
        let layout = self.layout;
        let settings = self.settings;
        let units = settings.units();
        let ram = latest.and_then(|s| s.ram);
        let vram = latest.and_then(|s| s.vram);
        let align = |label: bool| match (layout.centered, label) {
            (true, _) => Align::Center,
            (false, true) => Align::Start,
            (false, false) => Align::End,
        };
        let normal = AlertLevel::Normal;
        let capacity = |memory, vram| {
            if layout.short_capacity {
                format::used(memory)
            } else {
                format::capacity(memory, vram)
            }
        };
        let alert = |reading: Reading| self.state.alert(&reading.into());
        let rows = [
            (
                CPU,
                Reading::CpuUse,
                format::percent(latest.and_then(|s| s.cpu), units),
                normal,
                format::temperature(latest.and_then(|s| s.cpu_temp), units),
                alert(Reading::CpuTemp),
            ),
            (
                GPU,
                Reading::GpuUse,
                format::percent(latest.and_then(|s| s.gpu), units),
                normal,
                match latest.map(|s| s.value(&Reading::GpuTemp.into())) {
                    Some(Err(why)) => format::missing(Reading::GpuTemp, Some(&why), units),
                    _ => format::temperature(latest.and_then(|s| s.gpu_temp), units),
                },
                alert(Reading::GpuTemp),
            ),
            (
                RAM,
                Reading::Ram,
                format::percent(ram.map(|m| m.percent), units),
                alert(Reading::Ram),
                capacity(ram, false),
                normal,
            ),
            (
                VRAM,
                Reading::Vram,
                format::percent(vram.map(|m| m.percent), units),
                alert(Reading::Vram),
                capacity(vram, true),
                normal,
            ),
        ];
        let memory_alerts = [rows[2].3, rows[3].3];
        for (first, reading, percent, percent_alert, detail, detail_alert) in rows {
            let cells = &layout.cells[first..first + 3];
            let (label, face) = label_of(settings, reading);
            self.text(cells[0], label.into(), face, align(true), normal);
            self.text(cells[1], percent, Face::Value, align(false), percent_alert);
            self.text(cells[2], detail, Face::Value, align(false), detail_alert);
        }
        if let Some(cells) = layout.net_cells {
            let network = latest.and_then(|s| s.network);
            let rate = |value| format::network_rate(value, units.bits, layout.short_rates);
            let values = [network.map(|n| n.down), network.map(|n| n.up)];
            for (row, (arrow, value)) in
                ["\u{2193}", "\u{2191}"].into_iter().zip(values).enumerate()
            {
                self.text(
                    cells[2 * row],
                    arrow.into(),
                    Face::Label,
                    align(true),
                    normal,
                );
                self.text(
                    cells[2 * row + 1],
                    rate(value),
                    Face::Value,
                    align(false),
                    normal,
                );
            }
        }
        for (rect, (memory, level)) in layout
            .bars
            .into_iter()
            .zip([ram, vram].into_iter().zip(memory_alerts))
        {
            if let Some(rect) = rect {
                let share = memory.map_or(0.0, |m| m.percent.clamp(0.0, 100.0) / 100.0);
                self.bar(rect, share, level, None);
            }
        }
        for (rect, reading) in layout
            .graphs
            .into_iter()
            .zip([Reading::CpuUse, Reading::GpuUse])
        {
            if let Some(rect) = rect {
                self.graph(rect, &reading.into(), None, 1.0);
            }
        }
    }

    fn bar(&mut self, rect: Rect, share: f64, level: AlertLevel, color: Option<Color>) {
        self.scene.bars.push(Bar {
            rect,
            color: color.unwrap_or(self.palette.graph),
            opacity: self.palette.opacity.track,
        });
        if share > 0.0 {
            let usual = color.unwrap_or(self.palette.graph_at(share));
            self.scene.bars.push(Bar {
                rect: Rect {
                    width: rect.width * share,
                    ..rect
                },
                color: self.alert_or(level, usual),
                opacity: self.palette.opacity.fill,
            });
        }
    }

    /// The history of a reading. `strength` makes it fainter behind text.
    fn graph(&mut self, rect: Rect, slot: &Slot, color: Option<Color>, strength: f64) {
        let settings = self.settings;
        let seconds = settings.history_seconds;
        let interval = Duration::from_secs(settings.update_interval.max(1) as u64);
        // The newest sample slides in instead of appearing at the edge.
        let end = if settings.smooth_graphs {
            self.now.checked_sub(interval).unwrap_or(self.now)
        } else {
            self.now
        };
        let size = (
            rect.width / self.layout.scale,
            rect.height / self.layout.scale,
        );
        let top = self.state.top(slot, seconds, self.now);
        let history = self.state.histories.get(slot);
        let by_value = |share: f64| color.unwrap_or(self.palette.graph_at(share));
        let last = self.state.latest.as_ref().and_then(|s| s.value(slot).ok());
        let share = last.map_or(0.0, |value| value.number / top);
        let columns = settings.graph_style == GraphStyle::Columns;
        self.scene.graphs.push(Graph {
            rect,
            runs: history.filter(|_| !columns).map_or_else(Vec::new, |h| {
                h.runs(seconds, settings.update_interval, size, end, top)
            }),
            area: settings.graph_style == GraphStyle::Area,
            columns: history.filter(|_| columns).map_or_else(Vec::new, |h| {
                let columns = h.columns(seconds, size, self.now, top);
                let colored = columns.into_iter();
                colored
                    .map(|(rect, share)| (rect, by_value(share)))
                    .collect()
            }),
            color: by_value(share),
            opacity: self.palette.opacity.graph * strength,
        });
    }

    /// One column for each processor core.
    fn cores(&mut self, rect: Rect, parts: &[f32], color: Option<Color>, strength: f64) {
        if parts.is_empty() {
            return;
        }
        let scale = self.layout.scale;
        let (width, height) = (rect.width / scale, rect.height / scale);
        let step = width / parts.len() as f64;
        let gap = if step >= 3.0 { 1.0 } else { step * 0.25 };
        let columns = parts.iter().enumerate().map(|(index, percent)| {
            let share = f64::from(*percent / 100.0).clamp(0.0, 1.0);
            let tall = (share * height).max(1.0);
            let column = [
                (index as f64 * step) as f32,
                (height - tall) as f32,
                (step - gap) as f32,
                tall as f32,
            ];
            (column, color.unwrap_or(self.palette.graph_at(share)))
        });
        let columns = columns.collect();
        self.scene.graphs.push(Graph {
            rect,
            runs: Vec::new(),
            area: false,
            columns,
            color: self.palette.graph,
            opacity: self.palette.opacity.graph * strength,
        });
    }

    fn item(&mut self, item: &Item, cells: &ItemCells, hovered: bool) {
        if let Some(gauge) = cells.gauge {
            match item.reading {
                Reading::Button => return self.button(item, gauge, hovered),
                Reading::Runner => return self.runner(gauge),
                _ => {}
            }
        }
        let settings = self.settings;
        let units = settings.units();
        let color = Color::parse(&item.color);
        let latest = self.state.latest.as_ref();
        let slot = item.slot();
        let (found, why) = split(latest.map(|s| s.value(&slot)));
        // The highest value so far looks like any other value.
        let stat = self.state.stats.get(&slot).and_then(|s| s.get(item.stat));
        let value = found.map(|value| {
            let mut value = value.into_owned();
            value.number = stat.unwrap_or(value.number);
            value
        });
        let level = self.state.alert(&slot);

        let (label, face) = item_label(settings, item);
        let align = |start: bool| match (cells.centered, start) {
            (true, _) => Align::Center,
            (false, true) => Align::Start,
            (false, false) => Align::End,
        };
        self.text(cells.label, label, face, align(true), AlertLevel::Normal);
        let detail_align = align(cells.beside_gauge);
        if item.shows_amount() {
            let amount = value.as_ref().and_then(|v| v.amount);
            let text = format::capacity(amount, item.reading == Reading::Vram);
            self.text(
                cells.detail,
                text,
                Face::Value,
                detail_align,
                AlertLevel::Normal,
            );
        } else if let Some(detail) = item.detail_slot() {
            let (value, why) = split(latest.map(|s| s.value(&detail)));
            let text = match &value {
                Some(value) => format::value(detail.reading, Some(value), units),
                None => format::missing(detail.reading, why.as_ref(), units),
            };
            let level = self.state.alert(&detail);
            self.text(cells.detail, text, Face::Value, detail_align, level);
        }

        let text = match &value {
            Some(value) => format::value(item.reading, Some(value), units),
            None => format::missing(item.reading, why.as_ref(), units),
        };
        let top = self.state.top(&slot, settings.history_seconds, self.now);
        let share = value.as_ref().map(|v| (v.number / top).clamp(0.0, 1.0));
        let paint = color.unwrap_or(self.palette.graph_at(share.unwrap_or(0.0)));
        let paint = self.alert_or(level, paint);
        match (item.look, cells.gauge) {
            (Look::Ring, Some(gauge)) => {
                self.ring(gauge, share, paint);
                let number = inside_ring(&text);
                self.text(gauge, number, Face::Value, Align::Center, level);
            }
            (Look::Dial, Some(gauge)) => {
                self.dial(gauge, share, paint);
                self.text(
                    cells.value,
                    text,
                    Face::Value,
                    align(cells.beside_gauge),
                    level,
                );
            }
            _ => self.text(
                cells.value,
                text,
                Face::Value,
                align(cells.beside_gauge),
                level,
            ),
        }
        if let Some(bar) = cells.bar {
            self.bar(bar, share.unwrap_or(0.0), level, color);
        }
        if let Some(graph) = cells.graph {
            let strength = if item.look == Look::Behind { 0.45 } else { 1.0 };
            if item.reading == Reading::CpuCores {
                let parts = value.map_or_else(Vec::new, |v| v.parts);
                self.cores(graph, &parts, color, strength);
            } else {
                self.graph(graph, &slot, color, strength);
            }
            if let Some(detail) = item.detail_slot().filter(|_| item.look == Look::Both) {
                self.graph(graph, &detail, Some(self.palette.warning), strength);
            }
        }
    }

    fn ring(&mut self, rect: Rect, share: Option<f64>, color: Color) {
        let width = self.px(3.0);
        let arc = |sweep: f64, color: Color, opacity: f64| Shape::Arc {
            center: center(rect),
            radius: (rect.width.min(rect.height) - width) / 2.0,
            start: 0.0,
            sweep,
            width,
            color,
            opacity,
        };
        self.scene
            .shapes
            .push(arc(360.0, self.palette.graph, self.palette.opacity.track));
        if let Some(share) = share.filter(|share| *share > 0.0) {
            self.scene.shapes.push(arc(
                360.0 * share,
                color,
                self.palette.opacity.fill.max(0.85),
            ));
        }
    }

    /// A scale from the lower left to the lower right, and a needle.
    fn dial(&mut self, rect: Rect, share: Option<f64>, color: Color) {
        let size = rect.width.min(rect.height);
        let (x, y) = center(rect);
        let around = |degrees: f64, distance: f64| {
            let angle = degrees.to_radians();
            (
                x + (angle.sin() * distance) as f32,
                y - (angle.cos() * distance) as f32,
            )
        };
        let width = self.px(2.0);
        let radius = (size - width) / 2.0;
        let sweep = -2.0 * DIAL_START;
        let arc = |sweep: f64, color: Color, opacity: f64| Shape::Arc {
            center: (x, y),
            radius,
            start: DIAL_START,
            sweep,
            width,
            color,
            opacity,
        };
        let line = |points: Vec<Point>, width: f64, color: Color, opacity: f64| Shape::Line {
            points,
            width,
            color,
            opacity,
        };
        let text = self.palette.text;
        let track = arc(sweep, self.palette.graph, self.palette.opacity.track * 1.6);
        self.scene.shapes.push(track);
        for tick in 0..=6 {
            let degrees = DIAL_START + sweep * f64::from(tick) / 6.0;
            let long = if tick % 3 == 0 { 0.22 } else { 0.14 };
            let points = vec![
                around(degrees, radius - self.px(2.0)),
                around(degrees, radius - self.px(2.0) - size * long / 2.0),
            ];
            self.scene
                .shapes
                .push(line(points, self.px(1.0), text, 0.45));
        }
        if let Some(share) = share {
            if share > 0.0 {
                let opacity = self.palette.opacity.fill.max(0.85);
                self.scene.shapes.push(arc(sweep * share, color, opacity));
            }
            let degrees = DIAL_START + sweep * share;
            let needle = vec![
                around(degrees + 180.0, size * 0.08),
                around(degrees, radius * 0.72),
            ];
            let opacity = self.palette.opacity.value;
            self.scene
                .shapes
                .push(line(needle, self.px(1.6), text, opacity));
        }
        let hub = vec![(x, y), (x + 0.01, y)];
        self.scene.shapes.push(line(hub, self.px(4.5), color, 1.0));
    }

    fn button(&mut self, item: &Item, rect: Rect, hovered: bool) {
        let action = item.action().unwrap_or_default();
        self.scene.shapes.push(Shape::Box {
            rect,
            radius: self.px(5.0),
            color: self.palette.text,
            opacity: if hovered { 0.2 } else { 0.08 },
        });
        // Buttons that switch something show how it is now.
        let value = |reading: Reading| {
            let latest = self.state.latest.as_ref()?;
            latest.value(&reading.into()).ok().map(|v| v.into_owned())
        };
        let muted = |reading| value(reading).is_some_and(|v| v.text == MUTED);
        let mut on = false;
        let icon = match action {
            Action::MuteMicrophone if muted(Reading::Microphone) => {
                on = true;
                "\u{EC54}"
            }
            Action::MuteSound if muted(Reading::Volume) => {
                on = true;
                "\u{E74F}"
            }
            Action::PowerMode => match value(Reading::PowerMode).map(|v| v.number) {
                Some(mode) if mode < 0.5 => Action::Efficiency.icon(),
                Some(mode) if mode < 1.5 => Action::Balanced.icon(),
                _ => Action::Performance.icon(),
            },
            Action::Awake => {
                on = self.state.awake;
                action.icon()
            }
            _ => action.icon(),
        };
        let (text, face) = if item.label.is_empty() {
            (icon.to_owned(), Face::Icon)
        } else {
            (item.label.clone(), Face::Label)
        };
        let level = if on {
            AlertLevel::Warning
        } else {
            AlertLevel::Normal
        };
        self.text(rect, text, face, Align::Center, level);
        if let Some(text) = self.scene.texts.last_mut() {
            text.opacity = self.palette.opacity.value;
        }
    }

    fn runner(&mut self, rect: Rect) {
        let height = rect.height * 0.86;
        // The cat is a little longer than it is high.
        let width = (height * 1.25).min(rect.width);
        let left = rect.x + (rect.width - width) / 2.0;
        let top = rect.y + (rect.height - height) / 2.0;
        for (points, thickness) in runner::pose(self.state.steps.0).lines {
            let place = |(x, y): Point| {
                (
                    (left + f64::from(x) * width) as f32,
                    (top + f64::from(y) * height) as f32,
                )
            };
            self.scene.shapes.push(Shape::Line {
                points: points.into_iter().map(place).collect(),
                width: thickness * height,
                color: self.palette.text,
                opacity: 1.0,
            });
        }
    }
}

fn split<T, E>(found: Option<Result<T, E>>) -> (Option<T>, Option<E>) {
    match found {
        Some(Ok(value)) => (Some(value), None),
        Some(Err(why)) => (None, Some(why)),
        None => (None, None),
    }
}

/// The text of the volume or the microphone while it is muted.
pub const MUTED: &str = "muted";

fn center(rect: Rect) -> Point {
    (
        (rect.x + rect.width / 2.0) as f32,
        (rect.y + rect.height / 2.0) as f32,
    )
}

/// Only the number, with the degree sign: units have no room there.
fn inside_ring(text: &str) -> String {
    if text == format::ASLEEP {
        return text.into();
    }
    let end = text.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-')));
    let number = &text[..end.unwrap_or(text.len())];
    if text[number.len()..].starts_with('°') {
        format!("{number}°")
    } else {
        number.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Theme;
    use crate::layout::tests::font;
    use std::time::Duration;

    fn sample(at: Instant) -> Snapshot {
        Snapshot {
            cpu: Some(9.0),
            gpu: Some(0.0),
            ram: Some(Memory {
                percent: 43.0,
                used_gib: 10.2,
                total_gib: 23.65,
            }),
            vram: Some(Memory {
                percent: 0.0,
                used_gib: 0.0,
                total_gib: 7.7,
            }),
            gpu_temp: Some(41.0),
            ..Snapshot::empty(at)
        }
    }

    fn render(state: &WidgetState, settings: &Settings, now: Instant) -> Scene {
        let theme = Theme::default();
        let layout = Layout::fixed(settings, &font(settings));
        state.scene(
            &layout,
            settings,
            &Palette::resolve(settings, theme),
            now,
            None,
        )
    }

    fn words(scene: &Scene) -> Vec<&str> {
        scene.texts.iter().map(|t| t.text.as_str()).collect()
    }

    #[test]
    fn reproduces_the_original_widget() {
        // The readings in the screenshot this project started from.
        let settings = Settings::default();
        let now = Instant::now();
        let mut state = WidgetState::default();
        state.push(sample(now), &settings);
        let scene = render(&state, &settings, now);
        assert_eq!(
            words(&scene),
            [
                "CPU", "9%", "--°C", "GPU", "0%", "41°C", "RAM", "43%", "10.2/24G", "VRAM", "0%",
                "0.0/7.7G"
            ]
        );
        // Two tracks, and one fill because VRAM is at zero.
        assert_eq!(scene.bars.len(), 3);
        assert!((scene.bars[1].rect.width / scene.bars[0].rect.width - 0.43).abs() < 1e-9);
    }

    #[test]
    fn alerts_colour_only_the_affected_reading() {
        let settings = Settings::default();
        let now = Instant::now();
        let mut state = WidgetState::default();
        let mut hot = sample(now);
        hot.cpu_temp = Some(90.0);
        hot.ram = hot.ram.map(|m| Memory { percent: 85.0, ..m });
        state.push(hot, &settings);
        let scene = render(&state, &settings, now);
        let color = |text: &str| scene.texts.iter().find(|t| t.text == text).unwrap().color;
        assert_eq!(color("90°C"), crate::color::DEFAULT_CRITICAL);
        assert_eq!(color("85%"), crate::color::DEFAULT_WARNING);
        assert_eq!(color("41°C"), Color::rgb(255, 255, 255));
        assert_eq!(scene.bars[1].color, crate::color::DEFAULT_WARNING);
        assert_eq!(scene.bars[0].color, crate::color::DEFAULT_GRAPH);
    }

    #[test]
    fn stopped_collection_shows_placeholders() {
        let settings = Settings::default();
        let start = Instant::now();
        let mut state = WidgetState::default();
        state.push(sample(start), &settings);
        state.expire(&settings, start + Duration::from_secs(4));
        assert!(words(&render(&state, &settings, start)).contains(&"9%"));
        let later = start + Duration::from_secs(6);
        state.expire(&settings, later);
        let scene = render(&state, &settings, later);
        assert!(words(&scene).contains(&"--/--G"));
        assert!(!words(&scene).contains(&"9%"));
    }

    #[test]
    fn capacity_budget_changes_once() {
        let settings = Settings::default();
        let mut state = WidgetState::default();
        assert!(state.push(sample(Instant::now()), &settings));
        assert_eq!(state.budgets().ram, "23.7/24G");
        assert_eq!(state.budgets().vram, "7.7/7.7G");
        assert!(!state.push(sample(Instant::now()), &settings));
    }

    #[test]
    fn narrow_columns_use_short_texts() {
        let settings = Settings {
            show_network: true,
            ..Settings::default()
        };
        let now = Instant::now();
        let mut state = WidgetState::default();
        state.push(sample(now), &settings);
        let palette = Palette::resolve(&settings, Theme::default());
        let mode = crate::settings::LayoutMode::Full;
        let words_at = |thickness| {
            let layout = Layout::column(&settings, &font(&settings), mode, thickness).unwrap();
            let scene = state.scene(&layout, &settings, &palette, now, None);
            assert_eq!(scene.graphs.len(), 2);
            let texts = scene.texts.iter().map(|t| t.text.clone());
            (texts.collect::<Vec<_>>(), scene.texts[0].align)
        };
        let (narrow, align) = words_at(48.0);
        assert!(align == Align::Center && narrow.contains(&"10.2G".into()));
        let (wide, align) = words_at(156.0);
        assert!(align == Align::Start && wide.contains(&"10.2/24G".into()));
        assert_eq!(narrow.len(), wide.len());
    }

    #[test]
    fn hidden_temperatures_are_not_drawn() {
        let settings = Settings {
            temperature_source: crate::settings::TemperatureSource::Disabled,
            ..Settings::default()
        };
        let scene = render(&WidgetState::default(), &settings, Instant::now());
        assert!(!words(&scene).iter().any(|t| t.contains("°C")));
    }

    /// Every reading in every look, with values for all of them.
    fn everything(style: GraphStyle) -> (WidgetState, Settings, Instant) {
        let items = Reading::ALL.iter().flat_map(|reading| {
            Look::ALL.map(|(look, _)| Item::new(*reading, look).with(Reading::CpuTemp))
        });
        let mut settings = Settings {
            preferred_layout: LayoutMode::Custom,
            items: items.collect(),
            graph_style: style,
            background: Background::Card,
            border: true,
            dividers: true,
            alert_marks: true,
            ..Settings::default()
        };
        settings.sanitize();
        let mut state = WidgetState::default();
        let start = Instant::now();
        for second in 0..5 {
            let mut snapshot = sample(start + Duration::from_secs(second));
            for reading in Reading::ALL {
                let mut value = Value::number(20.0 + 15.0 * second as f64).named("name");
                value.parts = vec![10.0, 95.0];
                snapshot.more.insert((*reading).into(), Ok(value));
            }
            state.push(snapshot, &settings);
        }
        (state, settings, start + Duration::from_secs(4))
    }

    #[test]
    fn draws_every_reading_in_every_look() {
        for style in [GraphStyle::Line, GraphStyle::Area, GraphStyle::Columns] {
            let (mut state, settings, now) = everything(style);
            state.animate(now);
            let font = crate::flow::tests::font(&settings);
            let reduction = crate::flow::Reduction::all(&settings)[0];
            let layout = Layout::flow(&settings, &font, reduction, (48.0, None), false).unwrap();
            let palette = Palette::resolve(&settings, Theme::default());
            let scene = state.scene(&layout.to_pixels(1.5), &settings, &palette, now, Some(0));
            let (runs, columns) = scene.graphs.iter().fold((0, 0), |(runs, columns), graph| {
                (runs + graph.runs.len(), columns + graph.columns.len())
            });
            assert_eq!(runs > 0, style != GraphStyle::Columns);
            assert!(columns > 0);
            let text = |text: &str| scene.texts.iter().any(|t| t.text == text);
            // The number in a ring has no unit, and buttons have icons.
            assert!(text("80") && text("80%") && text("80°") && text(Action::Nothing.icon()));
            let count =
                |wanted: fn(&Shape) -> bool| scene.shapes.iter().filter(|s| wanted(s)).count();
            assert!(count(|s| matches!(s, Shape::Arc { .. })) > 20);
            assert!(count(|s| matches!(s, Shape::Line { .. })) > 20);
            assert!(count(|s| matches!(s, Shape::Frame { .. })) > 0);
            assert!(scene.back.len() > 3);
        }
    }

    #[test]
    fn a_sleeping_card_looks_asleep_and_not_broken() {
        let now = Instant::now();
        let mut snapshot = Snapshot::empty(now);
        let asleep = Err(Missing::CardAsleep);
        snapshot.more.insert(Reading::GpuTemp.into(), asleep);
        for mode in [LayoutMode::Full, LayoutMode::Custom] {
            let settings = Settings {
                preferred_layout: mode,
                ..Settings::default()
            };
            let mut state = WidgetState::default();
            state.push(snapshot.clone(), &settings);
            let font = crate::flow::tests::font(&settings);
            let layout = if mode == LayoutMode::Custom {
                let reduction = crate::flow::Reduction::all(&settings)[0];
                Layout::flow(&settings, &font, reduction, (48.0, None), false).unwrap()
            } else {
                Layout::fixed(&settings, &font)
            };
            let palette = Palette::resolve(&settings, Theme::default());
            let scene = state.scene(&layout, &settings, &palette, now, None);
            let count = |text: &str| scene.texts.iter().filter(|t| t.text == text).count();
            assert_eq!((count("Zz"), count("--°C")), (1, 1), "{mode:?}");
            assert!(state.words(&settings).contains("temperature asleep"));
        }
    }

    #[test]
    fn remembers_highs_lows_and_averages() {
        let settings = Settings {
            preferred_layout: LayoutMode::Custom,
            items: [Stat::Now, Stat::Lowest, Stat::Average, Stat::Highest]
                .map(|stat| Item {
                    stat,
                    ..Item::new(Reading::CpuUse, Look::Text)
                })
                .to_vec(),
            ..Settings::default()
        };
        let mut state = WidgetState::default();
        let now = Instant::now();
        for cpu in [10.0, 40.0, 25.0] {
            let snapshot = Snapshot {
                cpu: Some(cpu),
                ..Snapshot::empty(now)
            };
            state.push(snapshot, &settings);
        }
        let font = crate::flow::tests::font(&settings);
        let reduction = crate::flow::Reduction::all(&settings)[0];
        let layout = Layout::flow(&settings, &font, reduction, (48.0, None), false).unwrap();
        let palette = Palette::resolve(&settings, Theme::default());
        let scene = state.scene(&layout, &settings, &palette, now, None);
        let values: Vec<&str> = words(&scene).into_iter().filter(|t| *t != "CPU").collect();
        assert_eq!(values, ["25%", "10%", "25%", "40%"]);
        state.clear_stats();
        assert!(state.stats(&Reading::CpuUse.into()).is_none());
    }

    #[test]
    fn graphs_follow_the_size_of_the_values() {
        let settings = Settings::default();
        let mut state = WidgetState::default();
        let now = Instant::now();
        let slot = Slot::from(Reading::NetDown);
        for down in [0.0, 900_000.0] {
            let snapshot = Snapshot {
                network: Some(crate::metrics::Network { down, up: 0.0 }),
                ..Snapshot::empty(now)
            };
            state.push(snapshot, &settings);
        }
        assert_eq!(state.top(&slot, 60, now), 1_000_000.0);
        assert_eq!(state.top(&Reading::NetUp.into(), 60, now), 200_000.0);
        assert_eq!(state.top(&Reading::CpuUse.into(), 60, now), 100.0);
    }

    #[test]
    fn moves_only_when_something_moves() {
        let still = Settings::default();
        let state = WidgetState::default();
        assert!(!state.is_animated(&still));
        let smooth = Settings {
            smooth_graphs: true,
            ..still.clone()
        };
        assert!(state.is_animated(&smooth));
        let cat = Settings {
            preferred_layout: LayoutMode::Custom,
            items: vec![Item::new(Reading::Runner, Look::Text)],
            ..still.clone()
        };
        assert!(state.is_animated(&cat));
        let pulse = Settings {
            pulse: true,
            ..still
        };
        let mut state = WidgetState::default();
        let mut hot = sample(Instant::now());
        state.push(hot.clone(), &pulse);
        assert!(!state.is_animated(&pulse));
        hot.cpu_temp = Some(99.0);
        state.push(hot, &pulse);
        assert!(state.is_animated(&pulse));
    }

    #[test]
    fn only_numbers_fit_into_a_ring() {
        for (text, inside) in [
            ("41°C", "41°"),
            ("100%", "100"),
            ("4.35 GHz", "4.35"),
            ("--%", "--"),
        ] {
            assert_eq!(inside_ring(text), inside);
        }
    }
}
