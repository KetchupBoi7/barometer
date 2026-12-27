//! Finds a free gap on the taskbar and the fullest layout that fits it.

use crate::layout::{FontMetrics, Layout, CPU, GPU, ROW_HEIGHT};
use crate::settings::{LayoutMode, Settings};

/// Space kept clear of taskbar buttons and edges.
pub const CLEARANCE: f64 = 6.0;
const TOLERANCE: f64 = 0.25;
const EPSILON: f64 = 1e-6;
/// The main font never shrinks below this.
const MINIMUM_FONT: f64 = 9.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    pub left: f64,
    pub right: f64,
}

/// The taskbar's size and the buttons on it, in logical pixels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Taskbar {
    pub width: f64,
    pub height: f64,
    pub occupied: Vec<Interval>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Preferred {
    /// Distance from the left edge, used without a saved position.
    pub left: f64,
    /// Where the widget was before, to break ties.
    pub previous_left: f64,
    /// A dragged position, as a share of the available travel.
    pub fraction: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position {
    pub left: f64,
    pub width: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub position: Position,
    pub layout: Layout,
    /// 1.0, or less when the whole widget is shrunk to fit.
    pub scale: f64,
}

/// Gaps where the widget may go, already clear of buttons and edges.
pub fn free_gaps(taskbar: &Taskbar) -> Vec<Interval> {
    let mut occupied: Vec<Interval> = taskbar
        .occupied
        .iter()
        .filter(|i| i.left.is_finite() && i.right.is_finite() && i.right > i.left)
        .map(|i| Interval {
            left: i.left - CLEARANCE,
            right: i.right + CLEARANCE,
        })
        .collect();
    occupied.sort_by(|a, b| a.left.total_cmp(&b.left));
    // A final empty interval closes the last gap.
    occupied.push(Interval {
        left: taskbar.width - CLEARANCE,
        right: taskbar.width,
    });
    let mut gaps = Vec::new();
    let mut end = CLEARANCE;
    for item in occupied {
        let left = item.left.min(taskbar.width - CLEARANCE);
        if left > end {
            gaps.push(Interval {
                left: end,
                right: left,
            });
        }
        end = end.max(item.right);
    }
    gaps
}

fn position_for(
    taskbar: &Taskbar,
    preferred: Preferred,
    layout: &Layout,
    minimum_scale: f64,
) -> Option<Position> {
    if !taskbar.width.is_finite() || taskbar.width <= 0.0 || !taskbar.height.is_finite() {
        return None;
    }
    if taskbar.height > 0.0 && taskbar.height / layout.height + EPSILON < minimum_scale {
        return None;
    }
    let gaps = free_gaps(taskbar);
    // Size matters more than distance: use the full width if any gap allows it,
    // then the widest one that keeps the text readable.
    for shrink in [false, true] {
        let mut best: Option<(Position, f64, f64)> = None;
        for gap in &gaps {
            let room = gap.right - gap.left;
            let width = if shrink {
                layout.width.min(room)
            } else {
                layout.width
            };
            if width + EPSILON < layout.width * minimum_scale || room + EPSILON < width {
                continue;
            }
            let wanted = preferred
                .fraction
                .map_or(preferred.left, |f| f * (taskbar.width - width).max(0.0));
            let left = wanted.min(gap.right - width).max(gap.left);
            let distance = (left - wanted).abs();
            let moved = (left - preferred.previous_left).abs();
            let better = best
                .as_ref()
                .is_none_or(|(position, best_distance, best_moved)| {
                    width > position.width + EPSILON
                        || ((width - position.width).abs() <= EPSILON
                            && (distance < best_distance - TOLERANCE
                                || ((distance - best_distance).abs() <= TOLERANCE
                                    && moved < best_moved - TOLERANCE)))
                });
            if better {
                best = Some((Position { left, width }, distance, moved));
            }
        }
        if let Some((position, ..)) = best {
            return Some(position);
        }
    }
    None
}

/// The fullest readable layout at or below the preferred one, or `None` when
/// nothing fits and the widget should hide.
pub fn resolve(
    settings: &Settings,
    taskbar: &Taskbar,
    preferred: Preferred,
    font: &FontMetrics,
) -> Option<Placement> {
    let evaluate = |layout: Layout, minimum_scale: f64| {
        let position = position_for(taskbar, preferred, &layout, minimum_scale)?;
        let by_height = if taskbar.height > 0.0 {
            taskbar.height / layout.height
        } else {
            1.0
        };
        let scale = (position.width / layout.width).min(by_height).min(1.0);
        Some(Placement {
            position,
            layout,
            scale,
        })
    };
    let font_scale = MINIMUM_FONT / f64::from(settings.font_size);

    // First choice: the standard full layout, shrunk to 85% at most.
    if settings.preferred_layout == LayoutMode::Full {
        let fixed = Layout::fixed(settings, font);
        let shows_graphs = fixed.graphs.iter().any(Option::is_some);
        if shows_graphs && fits_fixed_cells(&fixed, font) {
            if let Some(placement) = evaluate(fixed, font_scale.max(0.85)) {
                return Some(placement);
            }
        }
    }

    use LayoutMode::{CompactOneRow, CompactTwoRows, Full, NoGraphs};
    let modes: &[LayoutMode] = match settings.preferred_layout {
        Full => &[Full, NoGraphs, CompactTwoRows, CompactOneRow],
        NoGraphs => &[NoGraphs, CompactTwoRows, CompactOneRow],
        CompactTwoRows => &[CompactTwoRows, CompactOneRow],
        // The same readings in another shape: two rows need less width.
        CompactOneRow => &[CompactOneRow, CompactTwoRows],
    };
    let measured = |mode| Layout::measured(settings, font, mode, taskbar.height);
    if let Some(placement) = modes.iter().find_map(|mode| evaluate(measured(*mode), 1.0)) {
        return Some(placement);
    }
    // Last resort: shrink a compact layout, as far as the text stays readable.
    let mut best: Option<Placement> = None;
    for mode in &modes[modes.len() - 2..] {
        if let Some(placement) = evaluate(measured(*mode), font_scale) {
            if best
                .as_ref()
                .is_none_or(|b| placement.scale > b.scale + EPSILON)
            {
                best = Some(placement);
            }
        }
    }
    best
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
            left: left / 1.25,
            right: (left + width) / 1.25,
        };
        Taskbar {
            width: 1536.0,
            height: 48.0,
            occupied: vec![
                px(877.0, 55.0),
                px(933.0, 55.0),
                px(988.0, 55.0),
                px(1619.0, 301.0),
            ],
        }
    }

    fn bar(width: f64, height: f64, occupied: &[(f64, f64)]) -> Taskbar {
        Taskbar {
            width,
            height,
            occupied: occupied
                .iter()
                .map(|&(left, right)| Interval { left, right })
                .collect(),
        }
    }

    fn at(left: f64) -> Preferred {
        Preferred {
            left,
            ..Preferred::default()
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
                left: 10.0,
                width: 410.0
            }
        );
        assert_eq!(placement.scale, 1.0);
        assert!(placement.layout.fixed);
    }

    #[test]
    fn moves_beside_another_widget() {
        let settings = Settings {
            width: 330,
            ..Settings::default()
        };
        let mut taskbar = real_taskbar();
        taskbar.occupied.push(Interval {
            left: 16.0,
            right: 334.0,
        });
        let placement = resolve(&settings, &taskbar, at(10.0), &font(&settings)).unwrap();
        assert_eq!(placement.position.left, 340.0);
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
                    left: 6.0,
                    right: 394.0
                },
                Interval {
                    left: 606.0,
                    right: 894.0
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
        assert_eq!(placement.position.left, 906.0);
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
        assert_eq!(mode_for(&settings, &gap(60.0)), None);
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
            fraction: Some(1.0),
            ..Preferred::default()
        };
        let placement = resolve(
            &settings,
            &bar(1600.0, 48.0, &[]),
            preferred,
            &font(&settings),
        )
        .unwrap();
        // The far right, less the edge clearance.
        assert_eq!(placement.position.left, 1600.0 - 410.0 - CLEARANCE);
    }

    #[test]
    fn ties_stay_near_the_previous_position() {
        let settings = Settings::default();
        let taskbar = bar(1712.0, 48.0, &[(422.0, 1290.0)]);
        // Both gaps are equally far from the middle.
        for (previous_left, expected) in [(0.0, 6.0), (1500.0, 1296.0)] {
            let preferred = Preferred {
                left: 651.0,
                previous_left,
                fraction: None,
            };
            let placement = resolve(&settings, &taskbar, preferred, &font(&settings)).unwrap();
            assert_eq!(placement.position.left, expected);
        }
    }
}
