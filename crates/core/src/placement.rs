//! Finds a free gap on the taskbar and the fullest layout that fits it.
//!
//! Positions run along the taskbar: from the left on a horizontal one, and from
//! the top on one at the side of the screen.

use crate::flow::Reduction;
use crate::layout::{FontMetrics, Layout, Processors, CPU, GPU, ROW_HEIGHT, TEMP_WIDTH};
use crate::settings::{LayoutMode, Place, Settings, WidthMode};

/// Space kept clear of taskbar buttons and edges.
pub const CLEARANCE: f64 = 6.0;
const TOLERANCE: f64 = 0.25;
const EPSILON: f64 = 1e-6;
/// The main font never shrinks below this.
const MINIMUM_FONT: f64 = 9.0;
/// The tray's first icon is further inside its button than the widget's text is
/// inside the widget.
const TRAY_INSET: f64 = 4.0;
/// A widget dropped this close to a named place belongs to it.
pub const SNAP: f64 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    pub start: f64,
    pub end: f64,
}

/// The taskbar's size and the buttons on it, in logical pixels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Taskbar {
    /// At the left or right side of the screen.
    pub vertical: bool,
    pub length: f64,
    pub thickness: f64,
    pub occupied: Vec<Interval>,
    /// Where the Start button begins.
    pub start_button: Option<f64>,
    /// Where the last app button ends.
    pub apps_end: Option<f64>,
    /// Where the notification area begins.
    pub tray: Option<f64>,
}

/// Where the widget should go, if there is room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    /// This far along the taskbar.
    Offset(f64),
    /// A share of the available travel, so it suits any screen size.
    Share(f64),
    BeforeStart,
    AfterApps,
    BesideTray,
}

impl Spot {
    /// The start of a widget of this length.
    fn wanted(self, taskbar: &Taskbar, length: f64) -> f64 {
        let travel = (taskbar.length - length).max(0.0);
        match self {
            Self::Offset(offset) => offset,
            Self::Share(share) => share * travel,
            Self::BeforeStart => taskbar
                .start_button
                .map_or(0.0, |start| start - CLEARANCE - length),
            Self::AfterApps => taskbar.apps_end.map_or(0.0, |end| end + CLEARANCE),
            Self::BesideTray => taskbar
                .tray
                .map_or(travel, |tray| tray - CLEARANCE - length),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preferred {
    pub spot: Spot,
    /// Where the widget was before, to break ties.
    pub previous: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub start: f64,
    pub length: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub position: Position,
    pub layout: Layout,
    /// 1.0, or less when the whole widget is shrunk to fit.
    pub scale: f64,
}

impl Placement {
    /// The position as a share of the available travel.
    pub fn share(&self, taskbar: &Taskbar) -> f64 {
        let travel = taskbar.length - self.position.length;
        if travel > 0.0 {
            (self.position.start / travel).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The named place that is at most this far away, if any.
    pub fn place(&self, taskbar: &Taskbar, within: f64) -> Option<Place> {
        let Position { start, length } = self.position;
        [
            (Place::BesideTray, taskbar.tray.is_some()),
            (Place::BeforeStart, taskbar.start_button.is_some()),
            (Place::AfterApps, taskbar.apps_end.is_some()),
        ]
        .into_iter()
        .filter(|(_, known)| *known)
        .map(|(place, _)| place)
        .find(|place| (place.spot(0).wanted(taskbar, length) - start).abs() <= within)
    }

    /// The top left corner relative to the taskbar's, in physical pixels.
    pub fn corner(&self, taskbar: &Taskbar, pixels: f64) -> (f64, f64) {
        let scale = self.scale * pixels;
        let (length, across) = self.layout.extent(taskbar.vertical);
        // A widget made smaller by a thin taskbar is centred in its space.
        let slack = (self.position.length - length * self.scale).max(0.0);
        let along = ((self.position.start + slack / 2.0) * pixels).round();
        let thickness = (taskbar.thickness * pixels).round();
        let aside = ((thickness - across * scale) / 2.0).round();
        if taskbar.vertical {
            (aside, along)
        } else {
            (along, aside)
        }
    }
}

/// Gaps where the widget may go, already clear of buttons and edges.
pub fn free_gaps(taskbar: &Taskbar) -> Vec<Interval> {
    let mut occupied: Vec<Interval> = taskbar
        .occupied
        .iter()
        .filter(|i| i.start.is_finite() && i.end.is_finite() && i.end > i.start)
        .map(|i| Interval {
            start: i.start - CLEARANCE,
            end: i.end + CLEARANCE,
        })
        .collect();
    occupied.sort_by(|a, b| a.start.total_cmp(&b.start));
    // A final empty interval closes the last gap.
    occupied.push(Interval {
        start: taskbar.length - CLEARANCE,
        end: taskbar.length,
    });
    let mut gaps = Vec::new();
    let mut free_from = CLEARANCE;
    for item in occupied {
        let end = item.start.min(taskbar.length - CLEARANCE);
        if end > free_from {
            gaps.push(Interval {
                start: free_from,
                end,
            });
        }
        free_from = free_from.max(item.end);
    }
    gaps
}

/// The most that a widget can take.
fn largest_gap(taskbar: &Taskbar) -> f64 {
    let lengths = free_gaps(taskbar)
        .into_iter()
        .map(|gap| gap.end - gap.start);
    lengths.fold(0.0, f64::max)
}

/// The best gap for a widget of this length, or of at least `minimum` of it.
fn position_for(
    taskbar: &Taskbar,
    preferred: Preferred,
    full: f64,
    minimum: f64,
) -> Option<Position> {
    if !taskbar.length.is_finite() || taskbar.length <= 0.0 || !taskbar.thickness.is_finite() {
        return None;
    }
    let gaps = free_gaps(taskbar);
    // Size matters more than distance: use the full length if any gap allows
    // it, then the longest one that keeps the text readable.
    for shrink in [false, true] {
        let mut best: Option<(Position, f64, f64)> = None;
        for gap in &gaps {
            let room = gap.end - gap.start;
            let length = if shrink { full.min(room) } else { full };
            if length + EPSILON < full * minimum || room + EPSILON < length {
                continue;
            }
            let wanted = preferred.spot.wanted(taskbar, length);
            let start = wanted.min(gap.end - length).max(gap.start);
            let distance = (start - wanted).abs();
            let moved = (start - preferred.previous).abs();
            let better = best
                .as_ref()
                .is_none_or(|(position, best_distance, best_moved)| {
                    length > position.length + EPSILON
                        || ((length - position.length).abs() <= EPSILON
                            && (distance < best_distance - TOLERANCE
                                || ((distance - best_distance).abs() <= TOLERANCE
                                    && moved < best_moved - TOLERANCE)))
                });
            if better {
                best = Some((Position { start, length }, distance, moved));
            }
        }
        if let Some((position, ..)) = best {
            return Some(position);
        }
    }
    None
}

/// How wide the widget has to be to take as much of the taskbar as the clock
/// and the tray icons do at the other end.
fn width_of_tray(settings: &Settings, taskbar: &Taskbar) -> Option<f64> {
    let tray = taskbar.length - taskbar.tray?;
    // The space before the widget counts too: the tray has some after it. This
    // must not use the actual position, or dragging would change the width.
    let before = match settings.place {
        Place::Offset => f64::from(settings.left_offset),
        _ => CLEARANCE,
    };
    Some(tray - TRAY_INSET - before)
}

/// What [`resolve_exact`] should aim for.
#[derive(Clone, Copy)]
struct Target {
    width: f64,
    /// Whether network speed comes on top of that.
    plus_network: bool,
}

/// The fullest layout with exactly this width whose text stays readable, or as
/// much of the width as the taskbar has free.
fn resolve_exact(
    settings: &Settings,
    taskbar: &Taskbar,
    preferred: Preferred,
    font: &FontMetrics,
    target: Target,
) -> Option<Placement> {
    if target.width <= 0.0 {
        return None;
    }
    // As much as the standard layout may shrink.
    let smallest = (MINIMUM_FONT / f64::from(settings.font_size)).max(0.85);
    let room = largest_gap(taskbar);
    let height = taskbar.thickness;
    let fit = |stretched: &dyn Fn(f64) -> Layout| {
        let natural = stretched(0.0);
        let network = if target.plus_network {
            natural.network_width(settings)
        } else {
            0.0
        };
        let width = (target.width + network).min(room);
        let scale = (width / natural.width)
            .min(height / natural.height)
            .min(1.0);
        if scale + EPSILON < smallest {
            return None;
        }
        Some(Placement {
            position: position_for(taskbar, preferred, width, 1.0)?,
            layout: stretched(width / scale),
            scale,
        })
    };
    modes(settings.preferred_layout)
        .iter()
        .find_map(|mode| fit(&|width| Layout::stretched(settings, font, *mode, height, width)))
        .or_else(|| {
            // Beside a clock on its own, as on most second monitors.
            Processors::ALL.into_iter().find_map(|parts| {
                fit(&|width| Layout::processors(settings, font, parts, height, width))
            })
        })
}

/// The fullest readable layout at or below the preferred one, or `None` when
/// nothing fits and the widget should hide.
pub fn resolve(
    settings: &Settings,
    taskbar: &Taskbar,
    preferred: Preferred,
    font: &FontMetrics,
) -> Option<Placement> {
    if settings.preferred_layout == LayoutMode::Custom {
        resolve_items(settings, taskbar, preferred, font)
    } else if taskbar.vertical {
        resolve_column(settings, taskbar, preferred, font)
    } else {
        resolve_rows(settings, taskbar, preferred, font)
    }
}

/// Moves the widget by some distance. Where buttons are in the way it goes to
/// their other side. Returns `None` at the end of the taskbar.
pub fn step(
    settings: &Settings,
    taskbar: &Taskbar,
    from: f64,
    by: f64,
    font: &FontMetrics,
) -> Option<Placement> {
    let mut offset = from + by;
    while (-CLEARANCE..=taskbar.length).contains(&offset) {
        let preferred = Preferred {
            spot: Spot::Offset(offset),
            previous: from,
        };
        let placement = resolve(settings, taskbar, preferred, font)?;
        if (placement.position.start - from) * by.signum() > TOLERANCE {
            return Some(placement);
        }
        offset += by.signum() * CLEARANCE;
    }
    None
}

fn modes(preferred: LayoutMode) -> &'static [LayoutMode] {
    use LayoutMode::{CompactOneRow, CompactTwoRows, Custom, Full, NoGraphs};
    match preferred {
        // Has its own way of leaving things out.
        Custom => &[],
        Full => &[Full, NoGraphs, CompactTwoRows, CompactOneRow],
        NoGraphs => &[NoGraphs, CompactTwoRows, CompactOneRow],
        CompactTwoRows => &[CompactTwoRows, CompactOneRow],
        // The same readings in another shape: two rows need less width.
        CompactOneRow => &[CompactOneRow, CompactTwoRows],
    }
}

fn resolve_rows(
    settings: &Settings,
    taskbar: &Taskbar,
    preferred: Preferred,
    font: &FontMetrics,
) -> Option<Placement> {
    if settings.width_mode == WidthMode::MatchTray {
        // On a taskbar where the adjustment leaves too little, it doesn't count.
        let found = [settings.match_adjust, 0].into_iter().find_map(|adjust| {
            let target = Target {
                width: width_of_tray(settings, taskbar)? + f64::from(adjust),
                plus_network: false,
            };
            resolve_exact(settings, taskbar, preferred, font, target)
        });
        // Without a tray, or beside one narrower than any readable widget, it
        // keeps its usual width.
        if found.is_some() {
            return found;
        }
    }

    let full = settings.preferred_layout == LayoutMode::Full;
    let graphs = full && (settings.show_cpu_graph || settings.show_gpu_graph);
    let target = Target {
        width: match settings.width_mode {
            WidthMode::Content => f64::INFINITY,
            // Hidden temperatures release their space.
            _ if graphs && !settings.shows_temperatures() => f64::from(settings.width) - TEMP_WIDTH,
            _ => f64::from(settings.width),
        },
        plus_network: true,
    };
    let within =
        |layout: &Layout| layout.width <= target.width + layout.network_width(settings) + EPSILON;
    let evaluate = |layout: Layout, minimum_scale: f64| {
        let by_height = if taskbar.thickness > 0.0 {
            taskbar.thickness / layout.height
        } else {
            1.0
        };
        if by_height + EPSILON < minimum_scale {
            return None;
        }
        let position = position_for(taskbar, preferred, layout.width, minimum_scale)?;
        let scale = (position.length / layout.width).min(by_height).min(1.0);
        Some(Placement {
            position,
            layout,
            scale,
        })
    };
    let font_scale = MINIMUM_FONT / f64::from(settings.font_size);

    // First choice: the standard full layout, shrunk to 85% at most.
    let standard = full && settings.width_mode != WidthMode::Content;
    if standard && Layout::fixed_fits(settings) {
        let fixed = Layout::fixed(settings, font);
        let shows_graphs = fixed.graphs.iter().any(Option::is_some);
        if shows_graphs && fits_fixed_cells(&fixed, font) {
            if let Some(placement) = evaluate(fixed, font_scale.max(0.85)) {
                return Some(placement);
            }
        }
    }

    let modes = modes(settings.preferred_layout);
    let measured = |mode| Layout::measured(settings, font, mode, taskbar.thickness);
    if !within(&measured(settings.preferred_layout)) {
        // Asked to be narrower than its content.
        return resolve_exact(settings, taskbar, preferred, font, target);
    }
    let allowed = |mode: &LayoutMode| Some(measured(*mode)).filter(|layout| within(layout));
    if let Some(placement) = modes
        .iter()
        .filter_map(allowed)
        .find_map(|layout| evaluate(layout, 1.0))
    {
        return Some(placement);
    }
    // Then shrink a compact layout, as far as the text stays readable.
    let mut best: Option<Placement> = None;
    for layout in modes[modes.len() - 2..].iter().filter_map(allowed) {
        if let Some(placement) = evaluate(layout, font_scale) {
            if best
                .as_ref()
                .is_none_or(|b| placement.scale > b.scale + EPSILON)
            {
                best = Some(placement);
            }
        }
    }
    // Last resort: only CPU and GPU, in whatever is free.
    best.or_else(|| resolve_exact(settings, taskbar, preferred, font, target))
}

/// For a taskbar at the side of the screen, which the mod doesn't support.
fn resolve_column(
    settings: &Settings,
    taskbar: &Taskbar,
    preferred: Preferred,
    font: &FontMetrics,
) -> Option<Placement> {
    let font_scale = (MINIMUM_FONT / f64::from(settings.font_size)).min(1.0);
    // Dropping detail comes before smaller text, as on a horizontal taskbar.
    const STEPS: i32 = 6;
    (0..=STEPS).find_map(|step| {
        let scale = 1.0 - (1.0 - font_scale) * f64::from(step) / f64::from(STEPS);
        modes(settings.preferred_layout).iter().find_map(|mode| {
            let layout = Layout::column(settings, font, *mode, taskbar.thickness / scale)?;
            let position = position_for(taskbar, preferred, layout.height * scale, 1.0)?;
            Some(Placement {
                position,
                layout,
                scale,
            })
        })
    })
}

/// The custom layout with as much in it as fits. Slightly smaller text comes
/// before leaving out something that was chosen on purpose.
fn resolve_items(
    settings: &Settings,
    taskbar: &Taskbar,
    preferred: Preferred,
    font: &FontMetrics,
) -> Option<Placement> {
    let smallest = (MINIMUM_FONT / f64::from(settings.font_size)).min(1.0);
    let scales = [1.0, 0.92, 0.85].map(|scale: f64| scale.max(smallest));
    if taskbar.vertical {
        return scales.into_iter().chain([smallest]).find_map(|scale| {
            let layout = Layout::stack(settings, font, taskbar.thickness / scale)?;
            let position = position_for(taskbar, preferred, layout.height * scale, 1.0)?;
            Some(Placement {
                position,
                layout,
                scale,
            })
        });
    }
    let own = Some(f64::from(settings.width));
    let (width, exact) = match settings.width_mode {
        WidthMode::Custom => (own, false),
        WidthMode::Content => (None, false),
        WidthMode::MatchTray => match width_of_tray(settings, taskbar) {
            Some(width) => (Some(width + f64::from(settings.match_adjust)), true),
            None => (own, false),
        },
    };
    if width.is_some_and(|width| width <= 0.0) {
        return None;
    }
    let attempt = |reduction: Reduction, scale: f64| {
        let within = |width: Option<f64>| {
            let room = (taskbar.thickness / scale, width.map(|width| width / scale));
            let layout = Layout::flow(settings, font, reduction, room, exact)?;
            let position = position_for(taskbar, preferred, layout.width * scale, 1.0)?;
            Some(Placement {
                position,
                layout,
                scale,
            })
        };
        // Graphs take all of a width. If that were more than is free, they would
        // not fit anywhere, although shorter ones do.
        let most = largest_gap(taskbar);
        match width {
            Some(width) => within(Some(width.min(most))),
            None => within(None).or_else(|| within(Some(most))),
        }
    };
    let reductions = Reduction::all(settings);
    reductions
        .iter()
        .find_map(|reduction| scales.iter().find_map(|scale| attempt(*reduction, *scale)))
        .or_else(|| attempt(*reductions.last()?, smallest))
}

fn fits_fixed_cells(layout: &Layout, font: &FontMetrics) -> bool {
    font.text_height <= ROW_HEIGHT
        && (0..12).all(|index| {
            let hidden = (index == CPU + 2 || index == GPU + 2) && !layout.shows_temperatures;
            hidden || font.widths[index] - 2.0 <= layout.cells[index].width
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::tests::font;

    /// The taskbar this was developed on: 1920x60 physical pixels at 125%.
    fn real_taskbar() -> Taskbar {
        let px = |left: f64, width: f64| Interval {
            start: left / 1.25,
            end: (left + width) / 1.25,
        };
        Taskbar {
            vertical: false,
            length: 1536.0,
            thickness: 48.0,
            start_button: Some(877.0 / 1.25),
            apps_end: Some(1043.0 / 1.25),
            tray: Some(1619.0 / 1.25),
            occupied: vec![
                px(877.0, 55.0),
                px(933.0, 55.0),
                px(988.0, 55.0),
                px(1619.0, 301.0),
            ],
        }
    }

    fn bar(length: f64, thickness: f64, occupied: &[(f64, f64)]) -> Taskbar {
        Taskbar {
            length,
            thickness,
            occupied: occupied
                .iter()
                .map(|&(start, end)| Interval { start, end })
                .collect(),
            ..Taskbar::default()
        }
    }

    fn at(offset: f64) -> Preferred {
        Preferred {
            spot: Spot::Offset(offset),
            previous: 0.0,
        }
    }

    fn mode_for(settings: &Settings, taskbar: &Taskbar) -> Option<(LayoutMode, bool)> {
        resolve(settings, taskbar, at(10.0), &font(settings))
            .map(|p| (p.layout.mode, p.layout.fixed))
    }

    #[test]
    fn sits_at_the_left_offset_on_the_real_taskbar() {
        let settings = Settings::default();
        let placement = resolve(&settings, &real_taskbar(), at(10.0), &font(&settings)).unwrap();
        assert_eq!(
            placement.position,
            Position {
                start: 10.0,
                length: 410.0
            }
        );
        assert_eq!(placement.scale, 1.0);
        assert!(placement.layout.fixed);
    }

    #[test]
    fn custom_items_give_way_step_by_step() {
        let settings = |width| Settings {
            preferred_layout: LayoutMode::Custom,
            width,
            ..Settings::default()
        };
        let place = |width, taskbar: &Taskbar| {
            let settings = settings(width);
            let font = crate::flow::tests::font(&settings);
            resolve(&settings, taskbar, at(10.0), &font)
        };
        let taskbar = real_taskbar();
        let wide = place(410, &taskbar).unwrap();
        assert_eq!((wide.position.length, wide.layout.items.len()), (410.0, 4));
        assert!(wide.layout.items[0].graph.is_some());
        let narrow = place(200, &taskbar).unwrap();
        assert!(narrow.position.length <= 200.0 && narrow.layout.items[0].graph.is_none());
        let tiny = place(50, &taskbar).unwrap();
        assert!(tiny.position.length <= 50.0 && tiny.layout.items.len() < 4);
        assert!(place(0, &taskbar).is_none());
        // Every width has room for something, and more of it for more.
        let mut shown = Vec::new();
        for width in (30..=410).rev() {
            shown.push(place(width, &taskbar).map_or(0, |place| place.layout.items.len()));
        }
        assert!(
            shown.is_sorted_by(|wide, narrow| wide >= narrow),
            "{shown:?}"
        );
        shown.dedup();
        assert_eq!(shown, [4, 3, 2, 1, 0]);
        let mut side = bar(1000.0, 60.0, &[]);
        side.vertical = true;
        let side = place(410, &side).unwrap();
        assert_eq!(side.layout.items.len(), 4);
    }

    #[test]
    fn custom_graphs_take_the_room_there_is() {
        for width_mode in [WidthMode::Custom, WidthMode::Content] {
            let settings = Settings {
                preferred_layout: LayoutMode::Custom,
                width_mode,
                graph_width: 200,
                ..Settings::default()
            };
            let font = crate::flow::tests::font(&settings);
            let place = |length| {
                let taskbar = bar(length, 48.0, &[]);
                resolve(&settings, &taskbar, at(10.0), &font).unwrap()
            };
            let wide = place(1000.0);
            for length in [400.0, 350.0, 320.0] {
                let found = place(length);
                assert!(found.position.length < wide.position.length);
                // Six pixels stay free at both ends.
                assert!((found.position.length - (length - 12.0)).abs() < 0.01);
                assert_eq!(found.layout.items.len(), 4);
                let graph = |place: &Placement| place.layout.items[0].graph.unwrap().width;
                assert!(graph(&found) < graph(&wide));
            }
        }
    }

    #[test]
    fn moves_beside_another_widget() {
        let settings = Settings {
            width: 330,
            ..Settings::default()
        };
        let mut taskbar = real_taskbar();
        taskbar.occupied.push(Interval {
            start: 16.0,
            end: 334.0,
        });
        let placement = resolve(&settings, &taskbar, at(10.0), &font(&settings)).unwrap();
        assert_eq!(placement.position.start, 340.0);
        assert_eq!(placement.scale, 1.0);
    }

    #[test]
    fn keeps_clear_of_buttons_and_edges() {
        let gaps = free_gaps(&bar(
            1000.0,
            48.0,
            &[(400.0, 500.0), (450.0, 600.0), (900.0, 1000.0)],
        ));
        assert_eq!(
            gaps,
            vec![
                Interval {
                    start: 6.0,
                    end: 394.0
                },
                Interval {
                    start: 606.0,
                    end: 894.0
                },
            ]
        );
        assert_eq!(free_gaps(&bar(1000.0, 48.0, &[])).len(), 1);
        assert!(free_gaps(&bar(1000.0, 48.0, &[(0.0, 1000.0)])).is_empty());
        // Unusable rectangles are ignored.
        assert_eq!(
            free_gaps(&bar(1000.0, 48.0, &[(5.0, 5.0), (f64::NAN, 9.0)])).len(),
            1
        );
    }

    #[test]
    fn full_size_beats_a_closer_gap() {
        let settings = Settings::default();
        // 380 px free on the left would need shrinking; the right gap doesn't.
        let taskbar = bar(1600.0, 48.0, &[(392.0, 900.0), (1500.0, 1600.0)]);
        let placement = resolve(&settings, &taskbar, at(10.0), &font(&settings)).unwrap();
        assert_eq!(placement.position.start, 906.0);
        assert_eq!(placement.scale, 1.0);
    }

    #[test]
    fn shrinks_then_drops_detail_then_hides() {
        let settings = Settings::default();
        let gap = |room: f64| bar(1600.0, 48.0, &[(12.0 + room, 1600.0)]);

        let shrunk = resolve(&settings, &gap(360.0), at(10.0), &font(&settings)).unwrap();
        assert!(shrunk.layout.fixed && shrunk.scale > 0.85 && shrunk.scale < 1.0);

        assert_eq!(
            mode_for(&settings, &gap(300.0)),
            Some((LayoutMode::NoGraphs, false))
        );
        assert_eq!(
            mode_for(&settings, &gap(180.0)),
            Some((LayoutMode::CompactTwoRows, false))
        );
        // Only CPU and GPU are left, and at last nothing.
        let processors = |room| resolve(&settings, &gap(room), at(10.0), &font(&settings));
        let found = processors(60.0).unwrap();
        assert_eq!(found.position.length, 60.0);
        assert_eq!(found.layout.cells[crate::layout::RAM].width, 0.0);
        assert_eq!(processors(30.0), None);
    }

    #[test]
    fn any_width_works_down_to_nothing() {
        for (preferred_layout, temperatures, show_network, font_size) in [
            (LayoutMode::Full, true, false, 11),
            (LayoutMode::Full, true, true, 11),
            (LayoutMode::Full, false, false, 11),
            (LayoutMode::Full, true, false, 13),
            (LayoutMode::NoGraphs, true, false, 11),
            (LayoutMode::CompactTwoRows, true, true, 11),
            (LayoutMode::CompactOneRow, true, false, 11),
        ] {
            let mut settings = Settings {
                preferred_layout,
                show_network,
                font_size,
                ..Settings::default()
            };
            if !temperatures {
                settings.temperature_source = crate::settings::TemperatureSource::Disabled;
            }
            let font = font(&settings);
            let mut shown = 0;
            let mut before = 0.0;
            for width in 0..=600 {
                settings.width = width;
                let Some(found) = resolve(&settings, &real_taskbar(), at(10.0), &font) else {
                    assert_eq!(shown, 0, "gone again at {width}");
                    continue;
                };
                shown += 1;
                let network = found.layout.network_width(&settings);
                let own = found.position.length - network;
                // Never wider than asked, and a wider setting never shrinks it.
                assert!(own <= f64::from(width) + 1e-6, "{width}: {own}");
                assert!(own >= before - 1.0, "{width}: {own} after {before}");
                assert!(found.scale * f64::from(font_size) >= MINIMUM_FONT - 1e-6);
                if preferred_layout == LayoutMode::Full && temperatures {
                    assert!((own - f64::from(width)).abs() < 1e-6, "{width}: {own}");
                }
                before = own;
            }
            // Percentages alone need 33 pixels when shrunk, and 40 more go to
            // temperatures even while those are hidden.
            assert_eq!(shown, if temperatures { 568 } else { 528 });
        }
    }

    #[test]
    fn fits_the_content() {
        let settings = Settings {
            width_mode: WidthMode::Content,
            // Doesn't count.
            width: 0,
            ..Settings::default()
        };
        let font = font(&settings);
        let found = resolve(&settings, &real_taskbar(), at(10.0), &font).unwrap();
        assert_eq!((found.layout.mode, found.scale), (LayoutMode::Full, 1.0));
        assert_eq!(found.layout.graphs[0].unwrap().width, 80.0);
    }

    #[test]
    fn low_taskbars_use_one_row() {
        let settings = Settings::default();
        assert_eq!(
            mode_for(&settings, &bar(1600.0, 20.0, &[])),
            Some((LayoutMode::CompactOneRow, false))
        );
    }

    #[test]
    fn preferences_never_restore_hidden_detail() {
        let settings = Settings {
            preferred_layout: LayoutMode::CompactOneRow,
            ..Settings::default()
        };
        let wide = bar(1600.0, 48.0, &[]);
        assert_eq!(
            mode_for(&settings, &wide),
            Some((LayoutMode::CompactOneRow, false))
        );
        let narrow = bar(1600.0, 48.0, &[(200.0, 1600.0)]);
        assert_eq!(
            mode_for(&settings, &narrow),
            Some((LayoutMode::CompactTwoRows, false))
        );
    }

    #[test]
    fn wide_fonts_use_measured_cells() {
        let settings = Settings::default();
        let mut wide = font(&settings);
        wide.widths[RAM_PERCENT] = 60.0;
        let placement = resolve(&settings, &real_taskbar(), at(10.0), &wide).unwrap();
        assert!(!placement.layout.fixed);
        assert_eq!(placement.layout.mode, LayoutMode::Full);
    }
    const RAM_PERCENT: usize = crate::layout::RAM + 1;

    #[test]
    fn a_dragged_position_is_a_share_of_the_travel() {
        let settings = Settings::default();
        let preferred = Preferred {
            spot: Spot::Share(1.0),
            previous: 0.0,
        };
        let placement = resolve(
            &settings,
            &bar(1600.0, 48.0, &[]),
            preferred,
            &font(&settings),
        )
        .unwrap();
        // The far right, less the edge clearance.
        assert_eq!(placement.position.start, 1600.0 - 410.0 - CLEARANCE);
    }

    #[test]
    fn ties_stay_near_the_previous_position() {
        let settings = Settings::default();
        let taskbar = bar(1712.0, 48.0, &[(422.0, 1290.0)]);
        // Both gaps are equally far from the middle.
        for (previous, expected) in [(0.0, 6.0), (1500.0, 1296.0)] {
            let preferred = Preferred {
                spot: Spot::Offset(651.0),
                previous,
            };
            let placement = resolve(&settings, &taskbar, preferred, &font(&settings)).unwrap();
            assert_eq!(placement.position.start, expected);
        }
    }

    /// A 1080p screen with the taskbar on its left: Start and four apps in the
    /// middle, the clock at the bottom.
    fn side(thickness: f64) -> Taskbar {
        Taskbar {
            vertical: true,
            start_button: Some(430.0),
            apps_end: Some(650.0),
            tray: Some(900.0),
            ..bar(1080.0, thickness, &[(430.0, 650.0), (900.0, 1080.0)])
        }
    }

    fn place(spot: Spot) -> Preferred {
        Preferred {
            spot,
            previous: 0.0,
        }
    }

    #[test]
    fn named_places_touch_what_they_are_named_after() {
        let settings = Settings::default();
        let font = font(&settings);
        let taskbar = real_taskbar();
        let start = |spot| {
            let found = resolve(&settings, &taskbar, place(spot), &font).unwrap();
            assert_eq!(found.scale, 1.0);
            (found.position.start, found.place(&taskbar, SNAP))
        };
        let (before, name) = start(Spot::BeforeStart);
        assert!((before - (877.0 / 1.25 - CLEARANCE - 410.0)).abs() < 1e-9);
        assert_eq!(name, Some(Place::BeforeStart));
        let (tray, name) = start(Spot::BesideTray);
        assert!((tray - (1619.0 / 1.25 - CLEARANCE - 410.0)).abs() < 1e-9);
        assert_eq!(name, Some(Place::BesideTray));
        let (after, name) = start(Spot::AfterApps);
        assert!((after - (1043.0 / 1.25 + CLEARANCE)).abs() < 1e-9);
        assert_eq!(name, Some(Place::AfterApps));
        // Somewhere in between has no name.
        assert_eq!(start(Spot::Offset(10.0)).1, None);
    }

    #[test]
    fn named_places_work_without_their_neighbour() {
        let settings = Settings::default();
        let font = font(&settings);
        let empty = bar(1600.0, 48.0, &[]);
        let start = |spot| {
            let found = resolve(&settings, &empty, place(spot), &font).unwrap();
            (found.position.start, found.place(&empty, SNAP))
        };
        assert_eq!(start(Spot::BeforeStart), (CLEARANCE, None));
        assert_eq!(start(Spot::AfterApps), (CLEARANCE, None));
        assert_eq!(start(Spot::BesideTray), (1600.0 - 410.0 - CLEARANCE, None));
    }

    #[test]
    fn a_left_aligned_start_button_leaves_one_gap() {
        let settings = Settings::default();
        let font = font(&settings);
        let taskbar = Taskbar {
            start_button: Some(0.0),
            apps_end: Some(300.0),
            tray: Some(1400.0),
            ..bar(1600.0, 48.0, &[(0.0, 300.0), (1400.0, 1600.0)])
        };
        // There is no room before Start, so the nearest place is after the apps.
        for spot in [Spot::BeforeStart, Spot::AfterApps, Spot::Offset(10.0)] {
            let found = resolve(&settings, &taskbar, place(spot), &font).unwrap();
            assert_eq!(found.position.start, 306.0);
        }
    }

    #[test]
    fn matches_the_width_of_the_tray() {
        let settings = Settings {
            width_mode: WidthMode::MatchTray,
            ..Settings::default()
        };
        let font = font(&settings);
        let with_tray = |width: f64| Taskbar {
            start_button: Some(890.0),
            apps_end: Some(1030.0),
            tray: Some(1920.0 - width),
            ..bar(1920.0, 48.0, &[(890.0, 1030.0), (1920.0 - width, 1920.0)])
        };
        let found = |width: f64, spot| {
            let found = resolve(&settings, &with_tray(width), place(spot), &font).unwrap();
            assert!((found.layout.width * found.scale - found.position.length).abs() < 1e-9);
            assert!(found.scale * 11.0 >= 9.0);
            (found.position, found.layout.mode)
        };
        let offset = Spot::Offset(10.0);
        // From 10 to the inside of the tray's first icon, seen from the other end.
        let (position, mode) = found(241.0, offset);
        assert_eq!((position.start, position.length), (10.0, 227.0));
        assert_eq!(mode, LayoutMode::Full);
        assert_eq!(found(400.0, offset).0.length, 386.0);
        assert_eq!(found(200.0, offset).1, LayoutMode::NoGraphs);
        // Moving it doesn't change its width.
        for spot in [Spot::Offset(300.0), Spot::BesideTray, Spot::Share(0.7)] {
            assert_eq!(found(241.0, spot).0.length, 227.0);
        }
        // A clock and a bell: only CPU and GPU, then without temperatures.
        for (width, temperatures) in [(106.0, true), (78.0, false)] {
            let taskbar = with_tray(width);
            let found = resolve(&settings, &taskbar, place(offset), &font).unwrap();
            assert_eq!(found.position.length, width - 14.0);
            assert_eq!(found.layout.shows_temperatures, temperatures);
            assert_eq!(found.layout.cells[crate::layout::RAM].width, 0.0);
        }
        // The adjustment counts where it leaves a readable widget.
        for (adjust, width, expected) in
            [(30, 241.0, 257.0), (-30, 241.0, 197.0), (-60, 106.0, 92.0)]
        {
            let settings = Settings {
                match_adjust: adjust,
                ..settings.clone()
            };
            let found = resolve(&settings, &with_tray(width), place(offset), &font).unwrap();
            assert_eq!(found.position.length, expected);
        }
        // Too narrow to read, or no tray at all: the usual width.
        assert_eq!(found(50.0, offset).0.length, 36.0);
        assert_eq!(found(40.0, offset).0.length, 410.0);
        let none = resolve(&settings, &bar(1600.0, 48.0, &[]), place(offset), &font);
        assert_eq!(none.unwrap().position.length, 410.0);
    }

    #[test]
    fn arrow_keys_pass_over_buttons_and_stop_at_the_end() {
        let settings = Settings::default();
        let font = font(&settings);
        let taskbar = bar(1600.0, 48.0, &[(500.0, 700.0)]);
        let go =
            |from, by| step(&settings, &taskbar, from, by, &font).map(|found| found.position.start);
        assert_eq!(go(20.0, 10.0), Some(30.0));
        // 494 - 410 is the last place before the buttons, 706 the first after.
        assert_eq!(go(80.0, 10.0), Some(84.0));
        assert_eq!(go(84.0, 10.0), Some(706.0));
        assert_eq!(go(706.0, -10.0), Some(84.0));
        assert_eq!(go(6.0, -10.0), None);
        assert_eq!(go(1600.0 - 410.0 - CLEARANCE, 10.0), None);
    }

    #[test]
    fn a_side_taskbar_gets_a_column() {
        let settings = Settings::default();
        let font = font(&settings);
        for thickness in [48.0, 72.0, 156.0] {
            let taskbar = side(thickness);
            let found = resolve(&settings, &taskbar, place(Spot::Offset(10.0)), &font).unwrap();
            assert_eq!(found.scale, 1.0, "{thickness}");
            assert_eq!(found.layout.mode, LayoutMode::Full);
            assert_eq!(found.layout.width, thickness);
            assert_eq!(found.position.start, 10.0);
            assert_eq!(found.position.length, found.layout.height);
            assert_eq!(found.corner(&taskbar, 1.25), (0.0, 13.0));
        }
    }

    #[test]
    fn a_column_drops_detail_then_shrinks_then_hides() {
        let settings = Settings::default();
        let font = font(&settings);
        let found = |room: f64, thickness: f64| {
            let taskbar = Taskbar {
                vertical: true,
                ..bar(1080.0, thickness, &[(12.0 + room, 1080.0)])
            };
            resolve(&settings, &taskbar, place(Spot::Offset(0.0)), &font)
                .map(|found| (found.layout.mode, found.scale))
        };
        assert_eq!(found(300.0, 48.0), Some((LayoutMode::Full, 1.0)));
        assert_eq!(found(230.0, 48.0), Some((LayoutMode::NoGraphs, 1.0)));
        assert_eq!(found(190.0, 48.0), Some((LayoutMode::CompactTwoRows, 1.0)));
        assert_eq!(found(60.0, 48.0), None);
        // Too thin for the text at its full size.
        let (mode, scale) = found(600.0, 36.0).unwrap();
        assert!(mode == LayoutMode::Full && scale < 1.0 && scale * 11.0 >= 9.0);
        assert_eq!(found(600.0, 20.0), None);
    }

    #[test]
    fn a_share_round_trips() {
        let settings = Settings::default();
        let font = font(&settings);
        for taskbar in [bar(1600.0, 48.0, &[]), side(48.0)] {
            let first = resolve(&settings, &taskbar, place(Spot::Offset(123.0)), &font).unwrap();
            let spot = Spot::Share(first.share(&taskbar));
            let again = resolve(&settings, &taskbar, place(spot), &font).unwrap();
            assert!((first.position.start - again.position.start).abs() < 1e-9);
        }
    }
}
