//! Where each label, value, graph and bar sits inside the widget.
//!
//! Sizes are logical pixels (96 per inch) until [`Layout::to_pixels`].

use crate::flow::{ItemCells, ItemWidths};
use crate::format::{self, Units};
use crate::reading::Reading;
use crate::settings::{Labels, LayoutMode, Settings, WidthMode};

pub const WIDGET_HEIGHT: f64 = 38.0;
pub const ROW_HEIGHT: f64 = 18.0;
pub(crate) const ROW_GAP: f64 = 2.0;
const LABEL_WIDTH: f64 = 28.0;
const USAGE_WIDTH: f64 = 34.0;
/// Also what the widget is narrower by without temperatures.
pub const TEMP_WIDTH: f64 = 40.0;
pub(crate) const GRAPH_LEFT_GAP: f64 = 6.0;
pub(crate) const MINIMUM_GRAPH: f64 = 24.0;
/// What RAM and VRAM get in the standard layout.
const MEMORY_WIDTH: [f64; 2] = [145.0, 170.0];
const MEMORY_LABEL_WIDTH: f64 = 43.0;
const MEMORY_PERCENT_WIDTH: f64 = 38.0;
pub const GRAPH_HEIGHT: f64 = 12.0;
pub const BAR_HEIGHT: f64 = 1.25;
/// Text in memory rows sits this much higher in measured layouts.
pub(crate) const BAR_CLEARANCE: f64 = 2.25;

/// Space at both sides of a column, on narrow and on wide taskbars.
pub(crate) const COLUMN_PADDING: [f64; 2] = [4.0, 10.0];
/// Taskbars at the side that show the names of windows are wider than this.
pub(crate) const WIDE_COLUMN: f64 = 100.0;
/// Between the readings of a column.
pub(crate) const BLOCK_GAP: f64 = 7.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Three cells per row: label, percentage, then temperature or capacity.
pub const CPU: usize = 0;
pub const RAM: usize = 3;
pub const GPU: usize = 6;
pub const VRAM: usize = 9;
/// Rows in display order: CPU and GPU stack on the left, RAM and VRAM right.
const GROUPS: [usize; 4] = [CPU, GPU, RAM, VRAM];

/// The kinds of text that the widget writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Face {
    #[default]
    Value,
    /// A name in front of a value.
    Label,
    /// One letter of Windows' icon font.
    Icon,
    /// Larger, above other text.
    Title,
    /// For what matters less.
    Small,
}

/// Room needed for the widest text each cell can show.
#[derive(Clone, Debug, PartialEq)]
pub struct FontMetrics {
    pub widths: [f64; 12],
    pub text_height: f64,
    pub net_label: f64,
    pub net_value: f64,
    /// The same without the total and the unit, for narrow columns.
    pub short_capacity: f64,
    pub short_rate: f64,
    /// For each item of the custom layout.
    pub items: Vec<ItemWidths>,
}

/// The capacity text to reserve room for, for example `23.7/24G`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapacityBudgets {
    pub ram: String,
    pub vram: String,
    /// The same for the value and the detail of each item.
    pub items: Vec<[Vec<String>; 2]>,
}

impl Default for CapacityBudgets {
    fn default() -> Self {
        Self {
            ram: format::NO_CAPACITY.into(),
            vram: format::NO_CAPACITY.into(),
            items: Vec::new(),
        }
    }
}

/// What stands in front of a reading, unless it has a name of its own.
pub fn label_of(settings: &Settings, reading: Reading) -> (&'static str, Face) {
    let about = reading.about();
    match settings.labels {
        Labels::Names => (about.label, Face::Label),
        Labels::Icons => (about.icon, Face::Icon),
        Labels::Nothing => ("", Face::Label),
    }
}

impl FontMetrics {
    /// Measures every value a cell can hold, so changing readings never move
    /// the columns. `measure` returns the width and height of a text.
    pub fn measure(
        settings: &Settings,
        budgets: &CapacityBudgets,
        mut measure: impl FnMut(&str, Face) -> (f64, f64),
    ) -> Self {
        let Units { bits, .. } = settings.units();
        let units = settings.units();
        let mut text_height: f64 = 0.0;
        // Two extra pixels allow for glyphs that overhang their box.
        let mut width_in = |text: &str, face: Face| {
            if text.is_empty() {
                return 0.0;
            }
            let (width, height) = measure(text, face);
            if face != Face::Icon {
                text_height = text_height.max(height.ceil());
            }
            width.ceil() + 2.0
        };
        let mut widths = [0.0; 12];
        for (index, reading) in [
            (CPU, Reading::CpuUse),
            (GPU, Reading::GpuUse),
            (RAM, Reading::Ram),
            (VRAM, Reading::Vram),
        ] {
            let (label, face) = label_of(settings, reading);
            widths[index] = width_in(label, face);
        }
        let items = ItemWidths::measure(settings, budgets, &mut width_in);
        let mut width =
            |text: &str, label: bool| width_in(text, if label { Face::Label } else { Face::Value });
        // Tenths are as wide as any other digit.
        let percent = (0..=100)
            .map(|v| format::percent(Some(f64::from(v)), units))
            .chain([format::percent(None, units)])
            .fold(0.0, |widest: f64, text| widest.max(width(&text, false)));
        let temperature = (-74..=200)
            .map(|v| format::temperature(Some(f64::from(v)), units))
            .chain([format::temperature(None, units)])
            .fold(0.0, |widest: f64, text| widest.max(width(&text, false)));
        for group in GROUPS {
            widths[group + 1] = percent;
        }
        widths[CPU + 2] = temperature;
        widths[GPU + 2] = temperature;
        for (index, budget) in [(RAM + 2, &budgets.ram), (VRAM + 2, &budgets.vram)] {
            widths[index] = ('0'..='9')
                .map(|digit| budget.replace(|c: char| c.is_ascii_digit(), &digit.to_string()))
                .chain([format::NO_CAPACITY.into()])
                .fold(0.0, |widest: f64, text| widest.max(width(&text, false)));
        }
        let mut short_capacity = width(format::NO_USED, false);
        for budget in [&budgets.ram, &budgets.vram] {
            let used = budget.split('/').next().unwrap_or_default();
            for digit in '0'..='9' {
                let text = used.replace(|c: char| c.is_ascii_digit(), &digit.to_string());
                short_capacity = short_capacity.max(width(&format!("{text}G"), false));
            }
        }
        let net_label = width("\u{2193}", true).max(width("\u{2191}", true));
        let units = if bits {
            format::BIT_UNITS
        } else {
            format::BYTE_UNITS
        };
        let mut widest_rate = |units: [&str; 3]| {
            let mut widest = width("--", false);
            for unit in units {
                for d in '0'..='9' {
                    widest = widest
                        .max(width(&format!("{d}{d}{d}{unit}"), false))
                        .max(width(&format!("{d}.{d}{unit}"), false));
                }
            }
            widest
        };
        let net_value = widest_rate(units);
        let short_rate = widest_rate(format::SHORT_UNITS);
        Self {
            widths,
            text_height,
            net_label,
            // Separates the arrow from the widest value.
            net_value: net_value + 4.0,
            short_capacity,
            short_rate,
            items,
        }
    }
}

/// How much of CPU and GPU to show where there is no room for memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Processors {
    WithTemperatures,
    WithoutTemperatures,
    /// Not even their names. CPU is the upper one.
    OnlyPercentages,
}

impl Processors {
    pub const ALL: [Self; 3] = [
        Self::WithTemperatures,
        Self::WithoutTemperatures,
        Self::OnlyPercentages,
    ];
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub mode: LayoutMode,
    /// The standard full layout, with fixed columns.
    pub fixed: bool,
    pub width: f64,
    pub height: f64,
    pub(crate) row_height: f64,
    pub(crate) row_gap: f64,
    /// Physical pixels per logical pixel, once converted.
    pub scale: f64,
    pub cells: [Rect; 12],
    /// CPU and GPU history. `None` when hidden.
    pub graphs: [Option<Rect>; 2],
    /// RAM and VRAM bars. `None` when hidden.
    pub bars: [Option<Rect>; 2],
    /// Download arrow and rate, then upload arrow and rate.
    pub net_cells: Option<[Rect; 4]>,
    /// The custom layout has these instead of all the others.
    pub items: Vec<ItemCells>,
    pub shows_temperatures: bool,
    /// One reading below the other, for a taskbar at the side of the screen.
    pub(crate) column: bool,
    pub centered: bool,
    pub short_capacity: bool,
    pub short_rates: bool,
}

impl Layout {
    /// Whether the width setting leaves room for the standard full layout.
    pub fn fixed_fits(settings: &Settings) -> bool {
        let compute = LABEL_WIDTH + USAGE_WIDTH + TEMP_WIDTH + GRAPH_LEFT_GAP + MINIMUM_GRAPH;
        let spaces = 2 * settings.side_padding + settings.column_gap;
        f64::from(settings.width) >= f64::from(spaces) + compute + MEMORY_WIDTH[0]
    }

    /// The standard full layout. Its columns come from the width setting.
    pub fn fixed(settings: &Settings, font: &FontMetrics) -> Self {
        Self::build(settings, font, LayoutMode::Full, WIDGET_HEIGHT, true, None)
    }

    /// A layout sized from the measured font, for any mode.
    pub fn measured(
        settings: &Settings,
        font: &FontMetrics,
        mode: LayoutMode,
        height: f64,
    ) -> Self {
        Self::build(settings, font, mode, height, false, None)
    }

    /// A measured layout stretched to exactly this width, or as wide as its
    /// content if that needs more. The width setting doesn't count.
    pub fn stretched(
        settings: &Settings,
        font: &FontMetrics,
        mode: LayoutMode,
        height: f64,
        width: f64,
    ) -> Self {
        Self::build(settings, font, mode, height, false, Some(width))
    }

    /// Only CPU and GPU, for the little width that a clock on its own takes.
    /// Stretched like [`Self::stretched`].
    pub fn processors(
        settings: &Settings,
        font: &FontMetrics,
        parts: Processors,
        height: f64,
        width: f64,
    ) -> Self {
        let mode = LayoutMode::CompactTwoRows;
        let padding = f64::from(settings.side_padding);
        let mut layout = Self::build(settings, font, mode, height, false, None);
        layout.shows_temperatures &= parts == Processors::WithTemperatures;
        layout.net_cells = None;
        for first in [RAM, VRAM] {
            layout.cells[first..first + 3].fill(Rect::default());
        }
        for first in [CPU, GPU] {
            if parts == Processors::OnlyPercentages {
                let label = std::mem::take(&mut layout.cells[first].width);
                layout.cells[first + 1].x -= label;
            }
            let last = if layout.shows_temperatures {
                first + 2
            } else {
                layout.cells[first + 2].width = 0.0;
                first + 1
            };
            let cell = &mut layout.cells[last];
            layout.width = (cell.x + cell.width + padding).max(width);
            cell.width = layout.width - padding - cell.x;
        }
        layout
    }

    fn build(
        settings: &Settings,
        font: &FontMetrics,
        mode: LayoutMode,
        available_height: f64,
        fixed: bool,
        exact_width: Option<f64>,
    ) -> Self {
        let padding = f64::from(settings.side_padding);
        let gap = f64::from(settings.column_gap);
        let full = mode == LayoutMode::Full;
        let single = mode == LayoutMode::CompactOneRow;
        let graph_visible = [
            full && settings.show_cpu_graph,
            full && settings.show_gpu_graph,
        ];
        let shows_graphs = graph_visible[0] || graph_visible[1];
        let shows_temperatures = settings.shows_temperatures();
        let shows_details = full || mode == LayoutMode::NoGraphs;

        let mut widths = font.widths;
        if fixed {
            let compute = [LABEL_WIDTH, USAGE_WIDTH, TEMP_WIDTH];
            let memory = [MEMORY_LABEL_WIDTH, MEMORY_PERCENT_WIDTH, 0.0];
            for (group, cells) in [
                (CPU, compute),
                (GPU, compute),
                (RAM, memory),
                (VRAM, memory),
            ] {
                widths[group..group + 3].copy_from_slice(&cells);
            }
        } else if !single {
            // Stacked rows share column widths. In one row each label keeps its
            // own, so RAM doesn't reserve room for the longer VRAM.
            for (a, b) in [(CPU, GPU), (RAM, VRAM)] {
                for field in 0..3 {
                    let widest = widths[a + field].max(widths[b + field]);
                    widths[a + field] = widest;
                    widths[b + field] = widest;
                }
            }
        }
        if !shows_temperatures {
            widths[CPU + 2] = 0.0;
            widths[GPU + 2] = 0.0;
        }
        if !shows_details {
            widths[RAM + 2] = 0.0;
            widths[VRAM + 2] = 0.0;
        }
        let group_width =
            |group: usize, widths: &[f64; 12]| -> f64 { widths[group..group + 3].iter().sum() };
        let mut compute = group_width(CPU, &widths);
        let mut memory = group_width(RAM, &widths);
        let mut gpu = group_width(GPU, &widths);
        let mut vram = group_width(VRAM, &widths);
        // Network is added after the configured width, so it never squeezes
        // the other columns.
        let net = if settings.show_network {
            font.net_label + font.net_value
        } else {
            0.0
        };

        let (width, height, row_height, row_gap);
        if fixed {
            let inner = f64::from(settings.width) - 2.0 * padding;
            memory = (inner * 0.38).clamp(MEMORY_WIDTH[0], MEMORY_WIDTH[1]);
            compute = inner - gap - memory;
            let graph = (compute - LABEL_WIDTH - USAGE_WIDTH - TEMP_WIDTH - GRAPH_LEFT_GAP)
                .max(MINIMUM_GRAPH);
            if !shows_temperatures {
                compute -= TEMP_WIDTH;
            }
            if !shows_graphs {
                compute -= graph + GRAPH_LEFT_GAP;
            }
            width =
                2.0 * padding + gap + compute + memory + if net > 0.0 { net + gap } else { 0.0 };
            widths[RAM + 2] = memory - widths[RAM] - widths[RAM + 1];
            widths[VRAM + 2] = widths[RAM + 2];
            height = WIDGET_HEIGHT;
            row_height = ROW_HEIGHT;
            row_gap = ROW_GAP;
        } else {
            if shows_graphs {
                compute += GRAPH_LEFT_GAP + MINIMUM_GRAPH;
                let minimum = 2.0 * padding + gap + compute + memory;
                // Hidden temperatures release space instead of lengthening graphs.
                let preferred = match exact_width {
                    Some(width) if net > 0.0 => width - net - gap,
                    Some(width) => width,
                    None if settings.width_mode == WidthMode::Content => {
                        minimum - MINIMUM_GRAPH + f64::from(settings.graph_width)
                    }
                    None if shows_temperatures => f64::from(settings.width),
                    None => f64::from(settings.width) - TEMP_WIDTH,
                };
                compute += (preferred - minimum).max(0.0);
            } else if let Some(exact) = exact_width {
                // Every group gets the same extra room, in front of its last
                // value, so both edges stay aligned.
                let groups = if single { 4.0 } else { 2.0 };
                let content = if single {
                    compute + gpu + memory + vram
                } else {
                    compute + memory
                };
                let nets = if net > 0.0 { groups / 2.0 } else { 0.0 };
                let minimum = 2.0 * padding + content + (groups - 1.0) * gap + nets * (net + gap);
                let extra = (exact - minimum).max(0.0) / groups;
                for (first, width) in [
                    (CPU, &mut compute),
                    (GPU, &mut gpu),
                    (RAM, &mut memory),
                    (VRAM, &mut vram),
                ] {
                    let detail = widths[first + 2] > 0.0;
                    widths[first + if detail { 2 } else { 1 }] += extra;
                    *width += extra;
                }
            }
            let columns = if single {
                compute + gpu + memory + vram + 3.0 * gap
            } else {
                compute + memory + gap
            };
            let net_columns = if single { 2.0 } else { 1.0 };
            width = 2.0 * padding
                + columns
                + if net > 0.0 {
                    net_columns * (net + gap)
                } else {
                    0.0
                };
            let mut minimum_row =
                font.text_height + if shows_details { BAR_CLEARANCE } else { 0.0 };
            if shows_graphs {
                minimum_row = minimum_row.max(GRAPH_HEIGHT + BAR_HEIGHT);
            }
            let nominal_row = ROW_HEIGHT.max(minimum_row);
            let available = if available_height.is_finite() && available_height > 0.0 {
                available_height
            } else {
                WIDGET_HEIGHT
            };
            if single {
                row_gap = 0.0;
                row_height = minimum_row.max(nominal_row.min(available));
                height = row_height;
            } else {
                row_gap = (available - 2.0 * nominal_row).clamp(0.0, ROW_GAP);
                row_height = minimum_row.max(nominal_row.min((available - row_gap) / 2.0));
                height = 2.0 * row_height + row_gap;
            }
        }

        let group_widths = if single {
            [compute, gpu, memory, vram]
        } else {
            [compute, compute, memory, memory]
        };
        let mut cells = [Rect::default(); 12];
        let mut graphs = [None; 2];
        let mut bars = [None; 2];
        let mut next_x = padding;
        for (index, first) in GROUPS.into_iter().enumerate() {
            let is_memory = index >= 2;
            let x = if single {
                next_x
            } else if is_memory {
                padding + compute + gap
            } else {
                padding
            };
            let y = if single {
                0.0
            } else {
                (index % 2) as f64 * (row_height + row_gap)
            };
            let text_height = row_height
                - if !fixed && shows_details && is_memory {
                    BAR_CLEARANCE
                } else {
                    0.0
                };
            let mut cell_x = x;
            for field in first..first + 3 {
                cells[field] = Rect {
                    x: cell_x,
                    y,
                    width: widths[field],
                    height: text_height,
                };
                cell_x += widths[field];
            }
            if !is_memory && graph_visible[index] {
                graphs[index] = Some(Rect {
                    x: cell_x + GRAPH_LEFT_GAP,
                    y: y + (row_height - GRAPH_HEIGHT) / 2.0,
                    width: compute - (cell_x - x) - GRAPH_LEFT_GAP,
                    height: GRAPH_HEIGHT,
                });
            }
            if is_memory && shows_details {
                bars[index - 2] = Some(Rect {
                    x,
                    y: y + row_height - BAR_HEIGHT,
                    width: memory,
                    height: BAR_HEIGHT,
                });
            }
            next_x += group_widths[index] + gap;
        }
        let net_cells = (net > 0.0).then(|| {
            let mut net_cells = [Rect::default(); 4];
            for row in 0..2 {
                let (x, y) = if single {
                    (next_x + row as f64 * (net + gap), 0.0)
                } else {
                    (
                        padding + compute + memory + 2.0 * gap,
                        row as f64 * (row_height + row_gap),
                    )
                };
                net_cells[2 * row] = Rect {
                    x,
                    y,
                    width: font.net_label,
                    height: row_height,
                };
                net_cells[2 * row + 1] = Rect {
                    x: x + font.net_label,
                    y,
                    width: font.net_value,
                    height: row_height,
                };
            }
            net_cells
        });

        Self {
            mode,
            fixed,
            width,
            height,
            row_height,
            row_gap,
            scale: 1.0,
            cells,
            graphs,
            bars,
            net_cells,
            items: Vec::new(),
            shows_temperatures,
            column: false,
            centered: false,
            short_capacity: false,
            short_rates: false,
        }
    }

    /// For a taskbar at the side of the screen. `None` if it is too narrow for
    /// the text. The mod has nothing like it.
    ///
    /// Each reading takes one line where that fits, or up to three: its name,
    /// the percentage, and the temperature or capacity.
    pub fn column(
        settings: &Settings,
        font: &FontMetrics,
        mode: LayoutMode,
        thickness: f64,
    ) -> Option<Self> {
        let full = mode == LayoutMode::Full;
        let shows_details = full || mode == LayoutMode::NoGraphs;
        let shows_temperatures = settings.shows_temperatures();
        let padding = COLUMN_PADDING[usize::from(thickness >= WIDE_COLUMN)];
        let inner = thickness - 2.0 * padding;
        let line = font.text_height;

        let label = GROUPS
            .map(|g| font.widths[g])
            .into_iter()
            .fold(0.0, f64::max);
        let percent = font.widths[CPU + 1];
        let temperature = if shows_temperatures {
            font.widths[CPU + 2]
        } else {
            0.0
        };
        let both = font.widths[RAM + 2].max(font.widths[VRAM + 2]);
        let short_capacity = both > inner;
        let capacity = match (shows_details, short_capacity) {
            (false, _) => 0.0,
            (true, false) => both,
            (true, true) => font.short_capacity,
        };
        let detail = temperature.max(capacity);
        if label.max(percent).max(detail) > inner {
            return None;
        }
        let one_line = label + percent + detail <= inner;
        let centered = label + percent > inner;

        let mut cells = [Rect::default(); 12];
        let mut graphs = [None; 2];
        let mut bars = [None; 2];
        let mut y = 0.0;
        let right = padding + inner;
        let cell = |x: f64, y: f64, width: f64| Rect {
            x,
            y,
            width,
            height: line,
        };
        for (index, first) in GROUPS.into_iter().enumerate() {
            let is_memory = index >= 2;
            let detail = if is_memory { capacity } else { temperature };
            if one_line {
                cells[first] = cell(padding, y, label);
                cells[first + 1] = cell(padding + label, y, percent);
                cells[first + 2] = cell(right - detail, y, detail);
            } else {
                if centered {
                    cells[first] = cell(padding, y, inner);
                    y += line;
                    cells[first + 1] = cell(padding, y, inner);
                } else {
                    cells[first] = cell(padding, y, inner - percent);
                    cells[first + 1] = cell(right - percent, y, percent);
                }
                if detail > 0.0 {
                    y += line;
                    cells[first + 2] = cell(padding, y, inner);
                }
            }
            y += line;
            let graph_visible = [settings.show_cpu_graph, settings.show_gpu_graph];
            if !is_memory && full && graph_visible[index] {
                graphs[index] = Some(Rect {
                    x: padding,
                    y: y + 1.0,
                    width: inner,
                    height: GRAPH_HEIGHT,
                });
                y += GRAPH_HEIGHT + 2.0;
            }
            if is_memory && shows_details {
                bars[index - 2] = Some(Rect {
                    x: padding,
                    y: y + 1.0,
                    width: inner,
                    height: BAR_HEIGHT,
                });
                y += BAR_HEIGHT + 1.0;
            }
            y += BLOCK_GAP;
        }

        let short_rates = font.net_label + font.net_value > inner;
        let net_cells = if settings.show_network {
            let rate = if short_rates {
                font.short_rate
            } else {
                font.net_value
            };
            let beside = font.net_label + rate <= inner;
            if rate > inner {
                return None;
            }
            let mut net_cells = [Rect::default(); 4];
            for pair in net_cells.as_chunks_mut::<2>().0 {
                if beside {
                    *pair = [
                        cell(padding, y, font.net_label),
                        cell(padding + font.net_label, y, inner - font.net_label),
                    ];
                } else {
                    *pair = [cell(padding, y, inner), cell(padding, y + line, inner)];
                    y += line;
                }
                y += line;
            }
            y += BLOCK_GAP;
            Some(net_cells)
        } else {
            None
        };

        Some(Self {
            mode,
            fixed: false,
            width: thickness,
            height: y - BLOCK_GAP,
            row_height: line,
            row_gap: 0.0,
            scale: 1.0,
            cells,
            graphs,
            bars,
            net_cells,
            items: Vec::new(),
            shows_temperatures,
            column: true,
            centered,
            short_capacity,
            short_rates,
        })
    }

    /// The part of the width that is for network speed.
    pub fn network_width(&self, settings: &Settings) -> f64 {
        let Some([_, down, up_arrow, up]) = self.net_cells else {
            return 0.0;
        };
        let column = up.x + up.width - up_arrow.x + f64::from(settings.column_gap);
        // In one row they are next to each other.
        let columns = if up.x > down.x { 2.0 } else { 1.0 };
        columns * column
    }

    /// Size along the taskbar and across it.
    pub fn extent(&self, vertical: bool) -> (f64, f64) {
        if vertical {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    /// An empty layout, for the custom items to be put into.
    pub(crate) fn blank(width: f64, height: f64) -> Self {
        Self {
            mode: LayoutMode::Custom,
            fixed: false,
            width,
            height,
            row_height: height,
            row_gap: 0.0,
            scale: 1.0,
            cells: [Rect::default(); 12],
            graphs: [None; 2],
            bars: [None; 2],
            net_cells: None,
            items: Vec::new(),
            shows_temperatures: false,
            column: false,
            centered: false,
            short_capacity: false,
            short_rates: false,
        }
    }

    /// Each cell on its own: nothing has to line up with the mod's here.
    fn column_to_pixels(&self, scale: f64) -> Self {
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
        let mut result = self.clone();
        result.scale = scale;
        result.width = px(self.width);
        result.height = px(self.height);
        result.cells = self.cells.map(whole);
        result.net_cells = self.net_cells.map(|cells| cells.map(whole));
        result.bars = self.bars.map(|bar| {
            bar.map(|bar| Rect {
                height: px(BAR_HEIGHT).max(1.0),
                ..whole(bar)
            })
        });
        result.graphs = self.graphs.map(|graph| {
            graph.map(|graph| Rect {
                x: px(graph.x),
                y: px(graph.y),
                width: graph.width * scale,
                height: graph.height * scale,
            })
        });
        result.items = self.items.iter().map(|item| item.scaled(scale)).collect();
        // Rounding must not push the last bar over the edge.
        let bars = result.bars.iter().flatten();
        for bar in bars.chain(result.items.iter().filter_map(|item| item.bar.as_ref())) {
            result.height = result.height.max(bar.y + bar.height);
        }
        result
    }

    /// Converts to physical pixels, relative to the widget's top left.
    ///
    /// Windows' own taskbar rounds each group's start and every column's width
    /// to whole pixels. Rounding the final positions instead would leave some
    /// text a pixel or two away from where the mod draws it.
    pub fn to_pixels(&self, scale: f64) -> Self {
        if self.column || self.mode == LayoutMode::Custom {
            return self.column_to_pixels(scale);
        }
        let px = |value: f64| (value * scale).round();
        let (row_height, row_gap) = (px(self.row_height), px(self.row_gap));
        let row = |y: f64| {
            if y > 0.0 {
                row_height + row_gap
            } else {
                0.0
            }
        };
        let mut result = self.clone();
        result.scale = scale;
        result.width = px(self.width);
        result.height = px(self.height);
        result.row_height = row_height;
        result.row_gap = row_gap;

        for (index, first) in GROUPS.into_iter().enumerate() {
            let source = &self.cells[first..first + 3];
            let top = row(source[0].y);
            let start = px(source[0].x);
            let is_memory = index >= 2;
            // Memory text leaves room for its bar in measured layouts.
            let height = row_height - px(self.row_height - source[0].height);
            let mut x = start;
            for field in 0..3 {
                let width = px(source[field].width);
                result.cells[first + field] = Rect {
                    x,
                    y: top,
                    width,
                    height,
                };
                x += width;
            }
            if is_memory {
                if let Some(bar) = &mut result.bars[index - 2] {
                    let height = px(BAR_HEIGHT).max(1.0);
                    *bar = Rect {
                        x: start,
                        y: top + row_height - height,
                        width: px(bar.width),
                        height,
                    };
                }
            } else if let Some(graph) = &mut result.graphs[index] {
                // Only the position is whole: the line itself is smooth.
                *graph = Rect {
                    x: x + px(GRAPH_LEFT_GAP),
                    y: top + ((row_height - px(GRAPH_HEIGHT)) / 2.0).round(),
                    width: graph.width * scale,
                    height: graph.height * scale,
                };
            }
        }
        if let Some(cells) = &mut result.net_cells {
            for pair in cells.as_chunks_mut::<2>().0 {
                let (start, top) = (px(pair[0].x), row(pair[0].y));
                let label = px(pair[0].width);
                let value = px(pair[1].width);
                for (cell, x, width) in [(0, start, label), (1, start + label, value)] {
                    pair[cell] = Rect {
                        x,
                        y: top,
                        width,
                        height: row_height,
                    };
                }
            }
        }
        result
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::TemperatureSource;

    /// Every character six pixels wide and lines fifteen high.
    pub(crate) fn font(settings: &Settings) -> FontMetrics {
        FontMetrics::measure(
            settings,
            &CapacityBudgets {
                ram: "23.7/24G".into(),
                vram: "7.7/7.7G".into(),
                ..CapacityBudgets::default()
            },
            |text, _| (text.chars().count() as f64 * 6.0, 15.0),
        )
    }

    const PADDING: f64 = 6.0;

    fn right(rect: Rect) -> f64 {
        rect.x + rect.width
    }

    #[test]
    fn measures_the_widest_possible_values() {
        let font = font(&Settings::default());
        assert_eq!(font.widths[CPU], 20.0);
        assert_eq!(font.widths[VRAM], 26.0);
        assert_eq!(font.widths[CPU + 1], 26.0); // 100%
        assert_eq!(font.widths[CPU + 2], 32.0); // 200°C or -74°C
        assert_eq!(font.widths[RAM + 2], 50.0); // 23.7/24G
        assert_eq!(font.net_value, 54.0); // "999 KB/s" and the gap
    }

    #[test]
    fn fixed_layout_matches_the_recorded_original() {
        // Text boxes read from the running mod: width 330 (its 300 is below
        // the minimum), left offset 10, 125% scaling, in physical pixels.
        let settings = Settings {
            width: 330,
            ..Settings::default()
        };
        let layout = Layout::fixed(&settings, &font(&settings));
        assert_eq!((layout.width, layout.height), (330.0, 38.0));
        let layout = layout.to_pixels(1.25);
        let origin = (10.0_f64 * 1.25).round();
        // Left edges, and right edges measured from the pixels on screen.
        for (cell, left, right_edge) in [
            (CPU, 21.0, 56.0),
            (CPU + 1, 56.0, 99.0),
            (CPU + 2, 99.0, 149.0),
            (RAM, 237.0, 291.0),
            (RAM + 1, 291.0, 339.0),
            (RAM + 2, 339.0, 419.0),
        ] {
            let rect = layout.cells[cell];
            assert_eq!(origin + rect.x, left, "cell {cell} left");
            assert_eq!(origin + right(rect), right_edge, "cell {cell} right");
        }
        // The widget starts 6 px down a 60 px taskbar.
        assert_eq!(layout.height, 48.0);
        assert_eq!(6.0 + layout.cells[GPU].y, 32.0);
        assert_eq!(origin + layout.graphs[0].unwrap().x, 157.0);
        let [ram, vram] = layout.bars.map(Option::unwrap);
        assert_eq!((origin + ram.x, origin + right(ram)), (237.0, 418.0));
        assert_eq!((6.0 + ram.y, ram.height), (27.0, 2.0));
        // The widget's edge cuts this bar down to one pixel.
        assert_eq!((6.0 + vram.y, layout.height - vram.y), (53.0, 1.0));
    }

    #[test]
    fn whole_scales_change_nothing_but_size() {
        let settings = Settings {
            show_network: true,
            ..Settings::default()
        };
        let layout = Layout::fixed(&settings, &font(&settings));
        let double = layout.to_pixels(2.0);
        for (a, b) in layout.cells.iter().zip(double.cells) {
            // Column widths themselves can have a fraction.
            assert!((a.x * 2.0 - b.x).abs() <= 1.0 && (a.y * 2.0 - b.y).abs() < 1e-9);
        }
        assert_eq!(double.net_cells.unwrap()[2].y, 40.0);
    }
    #[test]
    fn default_width_is_410() {
        let settings = Settings::default();
        let layout = Layout::fixed(&settings, &font(&settings));
        assert_eq!(layout.width, 410.0);
        assert!((right(layout.cells[RAM + 2]) - 404.0).abs() < 1e-9);
    }

    #[test]
    fn hidden_parts_release_their_width() {
        let full = Settings::default();
        let font = font(&full);
        let no_temperatures = Settings {
            temperature_source: TemperatureSource::Disabled,
            ..full.clone()
        };
        // The mod's documentation: 410 wide, or 370 without temperatures.
        assert_eq!(Layout::fixed(&no_temperatures, &font).width, 370.0);

        let one_graph = Settings {
            show_gpu_graph: false,
            ..full.clone()
        };
        let layout = Layout::fixed(&one_graph, &font);
        assert_eq!(layout.width, 410.0);
        assert!(layout.graphs[0].is_some() && layout.graphs[1].is_none());

        let no_graphs = Settings {
            show_cpu_graph: false,
            ..one_graph
        };
        assert!(Layout::fixed(&no_graphs, &font).width < 410.0);
    }

    #[test]
    fn network_adds_width_without_moving_anything() {
        let plain = Settings::default();
        let with_net = Settings {
            show_network: true,
            ..plain.clone()
        };
        let font = font(&plain);
        let (a, b) = (
            Layout::fixed(&plain, &font),
            Layout::fixed(&with_net, &font),
        );
        assert_eq!(a.cells, b.cells);
        assert_eq!(b.width - a.width, 14.0 + font.net_label + font.net_value);
        assert!(right(b.net_cells.unwrap()[1]) <= b.width);
    }

    #[test]
    fn every_layout_stays_inside_its_bounds() {
        for show_network in [false, true] {
            for temperature_source in [TemperatureSource::Auto, TemperatureSource::Disabled] {
                let settings = Settings {
                    show_network,
                    temperature_source,
                    ..Settings::default()
                };
                let font = font(&settings);
                for mode in [
                    LayoutMode::Full,
                    LayoutMode::NoGraphs,
                    LayoutMode::CompactTwoRows,
                    LayoutMode::CompactOneRow,
                ] {
                    let layout = Layout::measured(&settings, &font, mode, 48.0);
                    let rects = layout
                        .cells
                        .iter()
                        .chain(layout.graphs.iter().flatten())
                        .chain(layout.bars.iter().flatten())
                        .chain(layout.net_cells.iter().flatten());
                    for rect in rects {
                        assert!(rect.x >= PADDING && rect.y >= 0.0, "{mode:?} {rect:?}");
                        assert!(
                            right(*rect) <= layout.width - PADDING + 1e-9
                                && rect.y + rect.height <= layout.height + 1e-9,
                            "{mode:?} {rect:?} in {}x{}",
                            layout.width,
                            layout.height
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn stretches_to_an_exact_width() {
        for show_network in [false, true] {
            for temperature_source in [TemperatureSource::Auto, TemperatureSource::Disabled] {
                let settings = Settings {
                    show_network,
                    temperature_source,
                    ..Settings::default()
                };
                let font = font(&settings);
                for mode in [
                    LayoutMode::Full,
                    LayoutMode::NoGraphs,
                    LayoutMode::CompactTwoRows,
                    LayoutMode::CompactOneRow,
                ] {
                    let with = |width| Layout::stretched(&settings, &font, mode, 48.0, width);
                    let smallest = with(0.0).width;
                    assert_eq!(with(smallest - 1.0).width, smallest);
                    let wide = with(smallest + 50.0);
                    assert!((wide.width - smallest - 50.0).abs() < 1e-9, "{mode:?}");
                    // Something ends exactly at the right edge.
                    let edge = wide
                        .cells
                        .iter()
                        .chain(wide.net_cells.iter().flatten())
                        .map(|cell| right(*cell))
                        .fold(0.0, f64::max);
                    assert!((wide.width - PADDING - edge).abs() < 1e-9, "{mode:?}");
                }
            }
        }
    }

    #[test]
    fn processors_alone_fill_a_small_width() {
        let settings = Settings {
            show_network: true,
            ..Settings::default()
        };
        let font = font(&settings);
        let with =
            |parts, width| Layout::processors(&settings, &font, parts, 48.0, width).to_pixels(1.0);
        for (parts, natural) in Processors::ALL.into_iter().zip([90.0, 58.0, 38.0]) {
            assert_eq!(with(parts, 0.0).width, natural);
            let layout = with(parts, 100.0);
            assert_eq!(layout.width, 100.0);
            let temperatures = parts == Processors::WithTemperatures;
            let last = if temperatures { 2 } else { 1 };
            for first in [CPU, GPU] {
                assert_eq!(right(layout.cells[first + last]), 94.0);
                let named = layout.cells[first].width > 0.0;
                assert_eq!(named, parts != Processors::OnlyPercentages);
            }
            assert!(layout.cells[CPU + 1].x >= PADDING);
            assert_eq!(layout.cells[CPU + 2].width > 0.0, temperatures);
            assert!(layout.cells[GPU].y > layout.cells[CPU].y);
            for hidden in [RAM, VRAM] {
                assert!(layout.cells[hidden..hidden + 3]
                    .iter()
                    .all(|c| c.width == 0.0));
            }
            assert!(layout.net_cells.is_none() && layout.bars == [None; 2]);
        }
    }

    #[test]
    fn the_standard_layout_needs_some_width() {
        let with = |width, column_gap| Settings {
            width,
            column_gap,
            ..Settings::default()
        };
        assert!(Layout::fixed_fits(&with(303, 14)) && !Layout::fixed_fits(&with(302, 14)));
        assert!(Layout::fixed_fits(&with(293, 4)) && !Layout::fixed_fits(&with(292, 4)));
        // At the limit, graphs are as short as they get and nothing overlaps.
        let settings = with(303, 14);
        let layout = Layout::fixed(&settings, &font(&settings));
        assert_eq!(layout.width, 303.0);
        assert_eq!(layout.graphs[0].unwrap().width, MINIMUM_GRAPH);
        assert!(right(layout.graphs[0].unwrap()) <= layout.cells[RAM].x);
    }

    #[test]
    fn spacing_and_graphs_have_their_own_settings() {
        let content = Settings {
            width_mode: WidthMode::Content,
            show_network: true,
            ..Settings::default()
        };
        let font = font(&content);
        let measured = |settings: &Settings, mode| Layout::measured(settings, &font, mode, 48.0);
        let plain = measured(&content, LayoutMode::Full);
        assert_eq!(plain.graphs[0].unwrap().width, 80.0);
        let longer = Settings {
            graph_width: 100,
            ..content.clone()
        };
        let longer = measured(&longer, LayoutMode::Full);
        assert_eq!(longer.width, plain.width + 20.0);
        // Two spaces between three columns, and one at each end.
        let wider = Settings {
            column_gap: 24,
            side_padding: 11,
            ..content.clone()
        };
        let roomy = measured(&wider, LayoutMode::Full);
        assert_eq!(roomy.width, plain.width + 2.0 * 10.0 + 2.0 * 5.0);
        assert_eq!(roomy.cells[CPU].x, 11.0);
        // They don't change the width that was asked for.
        let standard = |settings: &Settings| {
            let settings = Settings {
                show_network: false,
                ..settings.clone()
            };
            Layout::fixed(&settings, &font).width
        };
        assert_eq!((standard(&content), standard(&wider)), (410.0, 410.0));
        for (mode, spaces) in [(LayoutMode::Full, 1.0), (LayoutMode::CompactOneRow, 2.0)] {
            let layout = measured(&wider, mode);
            let expected = spaces * (24.0 + font.net_label + font.net_value);
            assert_eq!(layout.network_width(&wider), expected);
        }
        assert_eq!(
            measured(&Settings::default(), LayoutMode::Full).network_width(&content),
            0.0
        );
    }

    #[test]
    fn compact_modes_drop_details_and_use_the_right_row_count() {
        let settings = Settings::default();
        let font = font(&settings);
        let two = Layout::measured(&settings, &font, LayoutMode::CompactTwoRows, 48.0);
        let one = Layout::measured(&settings, &font, LayoutMode::CompactOneRow, 48.0);
        assert!(two.bars[0].is_none() && two.graphs[0].is_none());
        assert_eq!(two.cells[RAM + 2].width, 0.0);
        assert!(two.cells[GPU].y > 0.0);
        assert_eq!(one.cells[GPU].y, 0.0);
        assert!(one.width > two.width);
        assert_eq!(one.height, 18.0);
    }

    #[test]
    fn low_taskbars_tighten_the_gap_before_the_rows() {
        let settings = Settings::default();
        let font = font(&settings);
        let mode = LayoutMode::CompactTwoRows;
        assert_eq!(Layout::measured(&settings, &font, mode, 37.0).height, 37.0);
        assert_eq!(Layout::measured(&settings, &font, mode, 32.0).height, 32.0);
        // Never lower than the text itself.
        assert_eq!(Layout::measured(&settings, &font, mode, 20.0).height, 30.0);
    }

    #[test]
    fn columns_stay_inside_and_never_overlap() {
        for show_network in [false, true] {
            for thickness in [48.0, 60.0, 90.0, 156.0, 240.0] {
                for mode in [
                    LayoutMode::Full,
                    LayoutMode::NoGraphs,
                    LayoutMode::CompactTwoRows,
                ] {
                    let settings = Settings {
                        show_network,
                        ..Settings::default()
                    };
                    let layout =
                        Layout::column(&settings, &font(&settings), mode, thickness).unwrap();
                    for scale in [1.0, 1.25, 1.5] {
                        let layout = layout.to_pixels(scale);
                        let rects: Vec<Rect> = layout
                            .cells
                            .iter()
                            .chain(layout.graphs.iter().flatten())
                            .chain(layout.bars.iter().flatten())
                            .chain(layout.net_cells.iter().flatten())
                            .filter(|rect| rect.width > 0.0)
                            .copied()
                            .collect();
                        for (index, a) in rects.iter().enumerate() {
                            assert!(a.x > 0.0 && a.y >= 0.0, "{a:?}");
                            assert!(right(*a) < layout.width, "{thickness} {mode:?} {a:?}");
                            assert!(a.y + a.height <= layout.height, "{a:?}");
                            for b in &rects[index + 1..] {
                                let apart = right(*a) <= b.x
                                    || right(*b) <= a.x
                                    || a.y + a.height <= b.y
                                    || b.y + b.height <= a.y;
                                assert!(apart, "{thickness} {mode:?}: {a:?} {b:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn columns_use_the_width_they_get() {
        let settings = Settings::default();
        let font = font(&settings);
        let column = |thickness| Layout::column(&settings, &font, LayoutMode::Full, thickness);
        let narrow = column(48.0).unwrap();
        assert!(narrow.centered && narrow.short_capacity);
        assert!(narrow.cells[CPU + 1].y > narrow.cells[CPU].y);
        let labelled = column(156.0).unwrap();
        assert!(!labelled.centered && !labelled.short_capacity);
        assert_eq!(labelled.cells[CPU + 2].y, labelled.cells[CPU].y);
        assert!(labelled.height < narrow.height);
        assert_eq!(column(20.0), None);
    }
}
