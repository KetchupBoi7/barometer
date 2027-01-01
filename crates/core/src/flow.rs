//! The custom layout: any readings, in columns of one or two rows.
//!
//! The four usual layouts follow the original mod to the pixel. This one has
//! nothing to match, so it only has to line up with itself.

use crate::item::{Item, Look};
use crate::layout::{
    label_of, CapacityBudgets, Face, FontMetrics, Layout, Rect, BAR_CLEARANCE, BAR_HEIGHT,
    BLOCK_GAP, COLUMN_PADDING, GRAPH_HEIGHT, GRAPH_LEFT_GAP, MINIMUM_GRAPH, ROW_GAP, ROW_HEIGHT,
    WIDE_COLUMN, WIDGET_HEIGHT,
};
use crate::reading::{Kind, Reading};
use crate::settings::{Labels, Settings, WidthMode};

/// Longer texts, such as names of songs, end with an ellipsis.
const TEXT_LIMIT: f64 = 150.0;
/// Between a gauge and the text beside it.
const GAUGE_GAP: f64 = 5.0;
const BUTTON_WIDTH: f64 = 26.0;
const RUNNER_WIDTH: f64 = 46.0;
/// The largest and the smallest gauge in a taskbar at the side.
const COLUMN_GAUGE: f64 = 44.0;
const SMALLEST_GAUGE: f64 = 20.0;

/// Room that the texts of one item need.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ItemWidths {
    pub label: f64,
    pub value: f64,
    pub detail: f64,
}

impl ItemWidths {
    pub(crate) fn measure(
        settings: &Settings,
        budgets: &CapacityBudgets,
        width: &mut impl FnMut(&str, Face) -> f64,
    ) -> Vec<Self> {
        let nothing = [Vec::new(), Vec::new()];
        let mut widest = |texts: &Vec<String>| {
            texts
                .iter()
                .map(|text| {
                    // Not every digit is as wide as the others in every font.
                    let digits = if text.contains('8') {
                        '0'..='9'
                    } else {
                        '8'..='8'
                    };
                    digits
                        .map(|digit| width(&text.replace('8', &digit.to_string()), Face::Value))
                        .fold(0.0, f64::max)
                })
                .fold(0.0, f64::max)
        };
        let values: Vec<[f64; 2]> = (0..settings.items.len())
            .map(|index| {
                let texts = budgets.items.get(index).unwrap_or(&nothing);
                [widest(&texts[0]), widest(&texts[1])]
            })
            .collect();
        settings
            .items
            .iter()
            .zip(values)
            .map(|(item, [value, detail])| {
                let (label, face) = item_label(settings, item);
                // A little space before the detail, as between two words.
                let detail = if detail > 0.0 { detail + 4.0 } else { 0.0 };
                Self {
                    label: width(&label, face),
                    value,
                    detail,
                }
            })
            .collect()
    }
}

/// What stands in front of an item.
pub fn item_label(settings: &Settings, item: &Item) -> (String, Face) {
    if item.hide_label || item.reading.kind() == Kind::Extra {
        return (String::new(), Face::Label);
    }
    if !item.label.is_empty() && settings.labels != Labels::Nothing {
        return (item.label.clone(), Face::Label);
    }
    let (label, face) = label_of(settings, item.reading);
    // A sensor of another program has no usual name.
    if label.is_empty() && settings.labels != Labels::Nothing {
        return (item.reading.about().icon.into(), Face::Icon);
    }
    (label.into(), face)
}

/// Where the parts of one item are. A part that isn't shown has no width.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ItemCells {
    /// Its place in the settings.
    pub index: usize,
    /// All of it, for the mouse.
    pub area: Rect,
    pub label: Rect,
    pub value: Rect,
    pub detail: Rect,
    pub graph: Option<Rect>,
    pub bar: Option<Rect>,
    /// For a ring, a dial, a button or the runner.
    pub gauge: Option<Rect>,
    /// Text beside a ring starts at the left, unlike other values.
    pub beside_gauge: bool,
    pub centered: bool,
}

impl ItemCells {
    pub(crate) fn scaled(&self, scale: f64) -> Self {
        let px = |value: f64| (value * scale).round();
        let whole = |rect: Rect| {
            let (x, y) = (px(rect.x), px(rect.y));
            Rect {
                x,
                y,
                width: px(rect.x + rect.width) - x,
                height: px(rect.y + rect.height) - y,
            }
        };
        Self {
            area: whole(self.area),
            label: whole(self.label),
            value: whole(self.value),
            detail: whole(self.detail),
            graph: self.graph.map(|graph| Rect {
                x: px(graph.x),
                y: px(graph.y),
                width: graph.width * scale,
                height: graph.height * scale,
            }),
            bar: self.bar.map(|bar| Rect {
                height: px(BAR_HEIGHT).max(1.0),
                ..whole(bar)
            }),
            gauge: self.gauge.map(whole),
            ..*self
        }
    }
}

/// How much of the custom layout is shown when there is little room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reduction {
    pub rows: usize,
    pub graphs: bool,
    pub details: bool,
    /// Items left out at the end.
    pub dropped: usize,
}

struct Column {
    items: Vec<usize>,
    tall: bool,
}

struct Widths {
    label: f64,
    value: f64,
    detail: f64,
    /// The least that a graph beside the text needs, with the space before it.
    graph: f64,
    total: f64,
}

fn columns(settings: &Settings, reduction: Reduction) -> Vec<Column> {
    let kept = settings.items.len().saturating_sub(reduction.dropped);
    let mut columns: Vec<Column> = Vec::new();
    for (index, item) in settings.items.iter().take(kept).enumerate() {
        let room = columns
            .last_mut()
            .filter(|column| !item.is_tall() && !column.tall)
            .filter(|column| column.items.len() < reduction.rows);
        match room {
            Some(column) => column.items.push(index),
            None => columns.push(Column {
                items: vec![index],
                tall: item.is_tall(),
            }),
        }
    }
    columns
}

/// Whether it shows a text of any length instead of a value.
fn is_free_text(reading: Reading) -> bool {
    matches!(
        reading,
        Reading::Song | Reading::Script | Reading::PowerMode
    )
}

fn graph_beside(item: &Item) -> bool {
    matches!(item.look, Look::Graph | Look::Both | Look::GraphOnly)
}

impl Reduction {
    /// From everything down to the first item, in the order in which they are
    /// tried.
    pub fn all(settings: &Settings) -> Vec<Self> {
        let rows = settings.item_rows as usize;
        let mut all = Vec::new();
        for (graphs, details) in [(true, true), (false, true), (false, false)] {
            all.push(Self {
                rows,
                graphs,
                details,
                dropped: 0,
            });
        }
        for rows in [rows, 1] {
            for dropped in 0..settings.items.len() {
                all.push(Self {
                    rows,
                    graphs: false,
                    details: false,
                    dropped,
                });
            }
        }
        all.dedup();
        all
    }
}

impl Layout {
    /// The custom layout for a horizontal taskbar, or `None` if that much of it
    /// needs more room. `exact` is a width that it has to fill.
    pub fn flow(
        settings: &Settings,
        font: &FontMetrics,
        reduction: Reduction,
        available: (f64, Option<f64>),
        exact: bool,
    ) -> Option<Self> {
        let (available_height, available_width) = available;
        let columns = columns(settings, reduction);
        if columns.is_empty() || font.items.len() != settings.items.len() {
            return None;
        }
        let shown = || columns.iter().flat_map(|c| &c.items);
        let item = |index: usize| &settings.items[index];
        let has_bars = shown().any(|i| item(*i).look == Look::Bar);
        let has_graphs = shown().any(|i| item(*i).look.has_history());
        let mut minimum_row = font.text_height + if has_bars { BAR_CLEARANCE } else { 0.0 };
        if has_graphs {
            minimum_row = minimum_row.max(GRAPH_HEIGHT + BAR_HEIGHT);
        }
        let rows = reduction.rows as f64;
        // Without the size of the taskbar, take the usual one.
        let room = if available_height.is_finite() && available_height > 0.0 {
            available_height
        } else {
            WIDGET_HEIGHT
        };
        let gap = (room - rows * minimum_row).clamp(0.0, ROW_GAP) * (rows - 1.0);
        let row_height = minimum_row.max(ROW_HEIGHT.min((room - gap) / rows));
        let height = rows * row_height + gap;
        let tall = columns.iter().any(|c| c.tall);
        // Gauges in a single row still take the usual height if it is there.
        let height = if tall {
            height.max(WIDGET_HEIGHT.min(room))
        } else {
            height
        };
        if height > room + 0.5 {
            return None;
        }

        let gauge = height - 2.0;
        let widths: Vec<Widths> = columns
            .iter()
            .map(|column| {
                if column.tall {
                    gauge_widths(settings, font, column.items[0], gauge, reduction)
                } else {
                    text_widths(settings, font, &column.items, reduction)
                }
            })
            .collect();
        let padding = f64::from(settings.side_padding);
        let column_gap = f64::from(settings.column_gap);
        let least = 2.0 * padding
            + widths.iter().map(|w| w.total).sum::<f64>()
            + column_gap * (columns.len() - 1) as f64;
        if available_width.is_some_and(|width| least > width + 1e-6) {
            return None;
        }

        // More room makes the graphs longer. Without any, it only counts when
        // the width has to be exact.
        let graph_columns = widths.iter().filter(|w| w.graph > 0.0).count();
        let extra = match available_width {
            Some(width) if exact || graph_columns > 0 => width - least,
            None if settings.width_mode == WidthMode::Content => {
                (f64::from(settings.graph_width) - MINIMUM_GRAPH).max(0.0) * graph_columns as f64
            }
            _ => 0.0,
        };
        let share = extra / graph_columns.max(1) as f64;
        let (wider_graphs, wider_gaps) = if graph_columns > 0 {
            (share, 0.0)
        } else {
            (0.0, extra / columns.len() as f64)
        };

        let mut layout = Self::blank(least + extra, height);
        let mut x = padding + wider_gaps / 2.0;
        for (column, widths) in columns.iter().zip(&widths) {
            let graph = if widths.graph > 0.0 {
                widths.graph + wider_graphs
            } else {
                0.0
            };
            let width = widths.total - widths.graph + graph;
            if column.tall {
                let area = Rect {
                    x,
                    y: 0.0,
                    width,
                    height,
                };
                layout
                    .items
                    .push(gauge_cells(settings, column.items[0], area, widths, gauge));
            } else {
                let used = column.items.len() as f64;
                // One item in a column of two rows is centred between them.
                let top = if used < rows {
                    (height - used * row_height) / 2.0
                } else {
                    (height - rows * row_height - gap) / 2.0
                };
                for (row, index) in column.items.iter().enumerate() {
                    let area = Rect {
                        x,
                        y: top + row as f64 * (row_height + gap),
                        width,
                        height: row_height,
                    };
                    let item = &settings.items[*index];
                    let own = &font.items[*index];
                    layout
                        .items
                        .push(row_cells(*index, item, own, area, widths, graph, has_bars));
                }
            }
            x += width + column_gap + wider_gaps;
        }
        Some(layout)
    }

    /// The custom layout for a taskbar at the side of the screen. Items that are
    /// too wide for it are left out.
    pub fn stack(settings: &Settings, font: &FontMetrics, thickness: f64) -> Option<Self> {
        if font.items.len() != settings.items.len() {
            return None;
        }
        let padding = COLUMN_PADDING[usize::from(thickness >= WIDE_COLUMN)];
        let inner = thickness - 2.0 * padding;
        let line = font.text_height;
        let mut layout = Self::blank(thickness, 0.0);
        layout.column = true;
        layout.centered = true;
        let mut y = 0.0;
        for (index, item) in settings.items.iter().enumerate() {
            let widths = &font.items[index];
            let mut cells = ItemCells {
                index,
                centered: true,
                ..ItemCells::default()
            };
            let top = y;
            let across = |y: f64, height: f64| Rect {
                x: padding,
                y,
                width: inner,
                height,
            };
            if item.is_tall() {
                let side = match item.reading {
                    Reading::Button => BUTTON_WIDTH.min(inner),
                    _ => COLUMN_GAUGE.min(inner),
                };
                if side < SMALLEST_GAUGE {
                    continue;
                }
                cells.gauge = Some(Rect {
                    x: padding + (inner - side) / 2.0,
                    y,
                    width: side,
                    height: side,
                });
                y += side;
                if widths.label > 0.0 && widths.label <= inner {
                    cells.label = across(y, line);
                    y += line;
                }
                if item.look == Look::Dial && widths.value <= inner {
                    cells.value = across(y, line);
                    y += line;
                }
            } else {
                let free = is_free_text(item.reading);
                let text = widths.label + widths.value + widths.detail;
                if !free && (widths.value > inner || widths.label > inner) {
                    continue;
                }
                if item.look == Look::GraphOnly {
                    if widths.label > 0.0 {
                        cells.label = across(y, line);
                        y += line;
                    }
                } else if text <= inner {
                    cells.centered = false;
                    cells.label = Rect {
                        width: widths.label,
                        ..across(y, line)
                    };
                    let detail = widths.detail;
                    // Without a detail, the value itself goes to the right edge.
                    let value = if detail > 0.0 {
                        widths.value
                    } else {
                        inner - widths.label
                    };
                    cells.value = Rect {
                        x: padding + widths.label,
                        width: value,
                        ..across(y, line)
                    };
                    cells.detail = Rect {
                        x: padding + inner - detail,
                        width: detail,
                        ..across(y, line)
                    };
                    y += line;
                } else {
                    let parts = [
                        (widths.label, &mut cells.label),
                        (widths.value.min(inner), &mut cells.value),
                        (widths.detail, &mut cells.detail),
                    ];
                    for (width, cell) in parts {
                        if width > 0.0 && width <= inner {
                            *cell = across(y, line);
                            y += line;
                        }
                    }
                }
                if item.look.has_history() {
                    cells.graph = Some(across(y + 1.0, GRAPH_HEIGHT));
                    y += GRAPH_HEIGHT + 2.0;
                }
                if item.look == Look::Bar {
                    cells.bar = Some(across(y + 1.0, BAR_HEIGHT));
                    y += BAR_HEIGHT + 1.0;
                }
            }
            cells.area = across(top, y - top);
            layout.items.push(cells);
            y += BLOCK_GAP;
        }
        layout.height = y - BLOCK_GAP;
        (!layout.items.is_empty()).then_some(layout)
    }
}

fn text_widths(
    settings: &Settings,
    font: &FontMetrics,
    items: &[usize],
    reduction: Reduction,
) -> Widths {
    let mut widths = Widths {
        label: 0.0,
        value: 0.0,
        detail: 0.0,
        graph: 0.0,
        total: 0.0,
    };
    let mut free: f64 = 0.0;
    for index in items {
        let (item, own) = (&settings.items[*index], &font.items[*index]);
        widths.label = widths.label.max(own.label);
        if is_free_text(item.reading) {
            free = free.max(own.value.min(TEXT_LIMIT));
        } else if item.look != Look::GraphOnly {
            widths.value = widths.value.max(own.value);
            if reduction.details {
                widths.detail = widths.detail.max(own.detail);
            }
        }
        // Without its graph, an item that is only a graph would be empty.
        if graph_beside(item) && (reduction.graphs || item.look == Look::GraphOnly) {
            widths.graph = MINIMUM_GRAPH + GRAPH_LEFT_GAP;
        }
    }
    let missing = free - widths.value - widths.detail - widths.graph;
    widths.value += missing.max(0.0);
    widths.total = widths.label + widths.value + widths.detail + widths.graph;
    widths
}

fn row_cells(
    index: usize,
    item: &Item,
    own: &ItemWidths,
    area: Rect,
    widths: &Widths,
    graph: f64,
    has_bars: bool,
) -> ItemCells {
    let height = area.height - if has_bars { BAR_CLEARANCE } else { 0.0 };
    let cell = |x: f64, width: f64| Rect {
        x,
        y: area.y,
        width,
        height,
    };
    let after_label = area.x + widths.label;
    let mut cells = ItemCells {
        index,
        area,
        label: cell(area.x, own.label),
        ..ItemCells::default()
    };
    let graph_rect = |x: f64, width: f64| Rect {
        x,
        y: area.y + (area.height - GRAPH_HEIGHT) / 2.0,
        width,
        height: GRAPH_HEIGHT,
    };
    if is_free_text(item.reading) {
        cells.value = cell(after_label, area.width - widths.label);
        cells.beside_gauge = true;
    } else if item.look == Look::GraphOnly {
        cells.graph = Some(graph_rect(
            after_label + if own.label > 0.0 { 2.0 } else { 0.0 },
            area.width - widths.label - if own.label > 0.0 { 2.0 } else { 0.0 },
        ));
    } else {
        cells.value = cell(after_label, widths.value);
        if own.detail > 0.0 && widths.detail > 0.0 {
            cells.detail = cell(after_label + widths.value, widths.detail);
        }
        if graph_beside(item) && graph > 0.0 {
            let start = after_label + widths.value + widths.detail + GRAPH_LEFT_GAP;
            cells.graph = Some(graph_rect(start, graph - GRAPH_LEFT_GAP));
        }
    }
    if item.look == Look::Behind {
        cells.graph = Some(Rect {
            height: area.height - 1.0,
            ..area
        });
    }
    if item.look == Look::Bar {
        cells.bar = Some(Rect {
            y: area.y + area.height - BAR_HEIGHT,
            height: BAR_HEIGHT,
            ..area
        });
    }
    cells
}

fn gauge_widths(
    settings: &Settings,
    font: &FontMetrics,
    index: usize,
    gauge: f64,
    reduction: Reduction,
) -> Widths {
    let (item, own) = (&settings.items[index], &font.items[index]);
    let text = match (item.reading, item.look) {
        (Reading::Button | Reading::Runner, _) => 0.0,
        // The number is inside the ring.
        (_, Look::Ring) if reduction.details => own.label.max(own.detail),
        (_, Look::Ring) => own.label,
        _ => own.label.max(own.value),
    };
    let gauge = match item.reading {
        Reading::Button => BUTTON_WIDTH,
        Reading::Runner => RUNNER_WIDTH,
        _ => gauge,
    };
    let text = if text > 0.0 { text + GAUGE_GAP } else { 0.0 };
    Widths {
        label: own.label,
        value: own.value,
        detail: if reduction.details { own.detail } else { 0.0 },
        graph: 0.0,
        total: gauge + text,
    }
}

fn gauge_cells(
    settings: &Settings,
    index: usize,
    area: Rect,
    widths: &Widths,
    gauge: f64,
) -> ItemCells {
    let item = &settings.items[index];
    let mut cells = ItemCells {
        index,
        area,
        beside_gauge: true,
        ..ItemCells::default()
    };
    let (width, height) = match item.reading {
        Reading::Button => (BUTTON_WIDTH, BUTTON_WIDTH.min(area.height)),
        Reading::Runner => (RUNNER_WIDTH, area.height),
        _ => (gauge, gauge),
    };
    cells.gauge = Some(Rect {
        x: area.x,
        y: (area.height - height) / 2.0,
        width,
        height,
    });
    let x = area.x + width + GAUGE_GAP;
    let room = area.x + area.width - x;
    if room <= 0.0 {
        return cells;
    }
    // Beside a ring: the name and the detail. Beside a dial: the name and the
    // value. One of them alone is centred.
    let (first, second) = match item.look {
        Look::Ring => (widths.label, widths.detail),
        _ => (widths.label, widths.value),
    };
    let row = area.height / 2.0;
    let line = |y: f64, height: f64| Rect {
        x,
        y,
        width: room,
        height,
    };
    let (upper, lower) = match (first > 0.0, second > 0.0) {
        (true, true) => (line(1.0, row - 1.0), line(row - 1.0, row - 1.0)),
        (true, false) => (line(0.0, area.height), Rect::default()),
        _ => (Rect::default(), line(0.0, area.height)),
    };
    cells.label = upper;
    match item.look {
        Look::Ring => cells.detail = lower,
        _ => cells.value = lower,
    }
    cells
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::item;
    use crate::settings::LayoutMode;

    /// Every character six pixels wide and lines fifteen high.
    pub(crate) fn font(settings: &Settings) -> FontMetrics {
        let units = settings.units();
        let texts = |reading: Reading| crate::format::widest(reading, None, units);
        let budgets = CapacityBudgets {
            items: settings
                .items
                .iter()
                .map(|item| {
                    let detail = match item.detail {
                        Some(_) if item.shows_amount() => vec!["23.7/24G".into()],
                        Some(detail) => texts(detail),
                        None => Vec::new(),
                    };
                    [texts(item.reading), detail]
                })
                .collect(),
            ..CapacityBudgets::default()
        };
        FontMetrics::measure(settings, &budgets, |text, _| {
            (text.chars().count() as f64 * 6.0, 15.0)
        })
    }

    fn custom(items: Vec<Item>) -> Settings {
        let mut settings = Settings {
            preferred_layout: LayoutMode::Custom,
            items,
            ..Settings::default()
        };
        settings.sanitize();
        settings
    }

    fn all(settings: &Settings) -> Reduction {
        Reduction::all(settings)[0]
    }

    fn right(rect: Rect) -> f64 {
        rect.x + rect.width
    }

    fn check(layout: &Layout) {
        let mut areas: Vec<Rect> = layout.items.iter().map(|i| i.area).collect();
        // Graphs keep fractions of a pixel that other parts lose.
        let slack = if layout.scale == 1.0 { 0.01 } else { 1.0 };
        for item in &layout.items {
            let parts = [Some(item.label), Some(item.value), Some(item.detail)];
            for part in parts.into_iter().chain([item.graph, item.bar, item.gauge]) {
                let Some(part) = part.filter(|p| p.width > 0.0) else {
                    continue;
                };
                assert!(part.x >= item.area.x - 0.01, "{item:?}");
                assert!(right(part) <= right(item.area) + slack, "{item:?}");
                assert!(part.y >= -0.01 && part.y + part.height <= layout.height + 1.01);
            }
        }
        while let Some(a) = areas.pop() {
            assert!(a.x >= 0.0 && right(a) <= layout.width + 0.01);
            for b in &areas {
                let apart = right(a) <= b.x + 0.01
                    || right(*b) <= a.x + 0.01
                    || a.y + a.height <= b.y + 0.01
                    || b.y + b.height <= a.y + 0.01;
                assert!(apart, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn the_usual_items_fill_the_usual_width() {
        let settings = custom(item::usual());
        let font = font(&settings);
        let layout =
            Layout::flow(&settings, &font, all(&settings), (48.0, Some(410.0)), false).unwrap();
        check(&layout);
        assert_eq!((layout.width, layout.height), (410.0, 38.0));
        let [cpu, gpu, ram, vram] = layout.items[..] else {
            panic!()
        };
        // Rows below each other line up.
        assert_eq!(cpu.value.x, gpu.value.x);
        assert_eq!(right(cpu.detail), right(gpu.detail));
        assert_eq!(ram.bar.unwrap().width, vram.bar.unwrap().width);
        assert!(cpu.graph.unwrap().width > 100.0 && ram.graph.is_none());
        assert_eq!(ram.area.x, right(cpu.area) + 14.0);
    }

    #[test]
    fn leaves_out_more_and_more() {
        let settings = custom(item::usual());
        let font = font(&settings);
        let mut widths = Vec::new();
        for reduction in Reduction::all(&settings) {
            let layout = Layout::flow(&settings, &font, reduction, (48.0, None), false).unwrap();
            check(&layout);
            widths.push((layout.width, layout.items.len()));
        }
        assert!(widths[0].0 > widths[1].0 && widths[1].0 > widths[2].0);
        let counts: Vec<usize> = widths.iter().map(|(_, items)| *items).collect();
        // One item after the other, first in two rows and then in one.
        assert_eq!(counts, [4, 4, 4, 3, 2, 1, 4, 3, 2, 1]);
        // What needs more than there is, isn't offered.
        assert!(
            Layout::flow(&settings, &font, all(&settings), (48.0, Some(200.0)), false).is_none()
        );
    }

    #[test]
    fn gauges_take_both_rows() {
        let settings = custom(vec![
            Item::new(Reading::CpuUse, Look::Ring).with(Reading::CpuTemp),
            Item::new(Reading::GpuTemp, Look::Dial),
            Item {
                hide_label: true,
                ..Item::new(Reading::Ram, Look::Ring)
            },
            Item {
                source: "taskManager".into(),
                ..Item::new(Reading::Button, Look::Text)
            },
            Item::new(Reading::Runner, Look::Text),
            Item::new(Reading::Song, Look::Text),
            Item::new(Reading::Volume, Look::Behind),
        ]);
        let font = font(&settings);
        let layout = Layout::flow(&settings, &font, all(&settings), (48.0, None), false).unwrap();
        check(&layout);
        let gauges: Vec<bool> = layout.items.iter().map(|i| i.gauge.is_some()).collect();
        assert_eq!(gauges, [true, true, true, true, true, false, false]);
        assert_eq!(layout.items[0].gauge.unwrap().height, 36.0);
        // The song and the volume share a column.
        assert_eq!(layout.items[5].area.x, layout.items[6].area.x);
        // The ring without a name is nothing but a ring.
        assert_eq!(layout.items[2].area.width, 36.0);
        let pixels = layout.to_pixels(1.25);
        check(&pixels);
    }

    #[test]
    fn big_text_goes_into_one_row() {
        let settings = custom(item::usual());
        let mut font = font(&settings);
        font.text_height = 30.0;
        let two = all(&settings);
        assert!(Layout::flow(&settings, &font, two, (48.0, None), false).is_none());
        let one = Reduction { rows: 1, ..two };
        let layout = Layout::flow(&settings, &font, one, (48.0, None), false).unwrap();
        check(&layout);
        assert!(layout
            .items
            .iter()
            .all(|i| i.area.y == layout.items[0].area.y));
    }

    #[test]
    fn exact_widths_are_exact() {
        let settings = custom(vec![
            Item::new(Reading::CpuUse, Look::Text),
            Item::new(Reading::GpuUse, Look::Text),
            Item::new(Reading::Ram, Look::Ring),
        ]);
        let font = font(&settings);
        let reduction = all(&settings);
        let natural =
            Layout::flow(&settings, &font, reduction, (48.0, Some(400.0)), false).unwrap();
        assert!(natural.width < 200.0);
        let exact = Layout::flow(&settings, &font, reduction, (48.0, Some(400.0)), true).unwrap();
        assert_eq!(exact.width, 400.0);
        check(&exact);
    }

    #[test]
    fn stacks_on_a_taskbar_at_the_side() {
        let mut items = item::usual();
        items.push(Item::new(Reading::DiskTemp, Look::Dial));
        items.push(Item::new(Reading::NetDown, Look::Text));
        let settings = custom(items);
        let font = font(&settings);
        let narrow = Layout::stack(&settings, &font, 48.0).unwrap();
        check(&narrow);
        // A rate with its unit is too wide here.
        assert_eq!(narrow.items.len(), 5);
        assert!(narrow.items[0].centered);
        let wide = Layout::stack(&settings, &font, 160.0).unwrap();
        check(&wide);
        assert_eq!(wide.items.len(), 6);
        assert!(!wide.items[0].centered && wide.height < narrow.height);
        assert!(Layout::stack(&settings, &font, 10.0).is_none());
    }
}
