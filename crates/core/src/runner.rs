//! A little cat that runs, drawn from lines so that it fits any size.

use crate::state::Point;

/// One pose. Coordinates go from 0 to 1 in both directions.
pub struct Pose {
    /// Lines with their thickness as a share of the height.
    pub lines: Vec<(Vec<Point>, f64)>,
}

/// How far a leg swings, and how high the body jumps.
const SWING: f64 = 0.17;
const JUMP: f64 = 0.05;

/// The cat after this many steps. Whole numbers look the same.
pub fn pose(steps: f64) -> Pose {
    let turn = steps.fract() * std::f64::consts::TAU;
    let wave = |shift: f64| (turn + shift).sin();
    let lift = JUMP * (2.0 * turn).cos();
    let at = |x: f64, y: f64| (x as f32, (y - lift) as f32);
    let mut lines = Vec::new();

    // The back bends while the legs come together.
    let bend = 0.04 * (turn).cos();
    let body = vec![
        at(0.27, 0.52),
        at(0.40, 0.48 - bend),
        at(0.55, 0.48 - bend),
        at(0.68, 0.49),
    ];
    lines.push((body, 0.22));
    let tail = vec![
        at(0.25, 0.48),
        at(0.15, 0.42 - 0.04 * wave(0.6)),
        at(0.07, 0.30 - 0.08 * wave(0.0)),
        at(0.05, 0.20 - 0.10 * wave(-0.6)),
    ];
    lines.push((tail, 0.065));
    lines.push((vec![at(0.80, 0.36), at(0.83, 0.36)], 0.25));
    lines.push((vec![at(0.70, 0.45), at(0.78, 0.38)], 0.17));
    for x in [0.765, 0.865] {
        lines.push((vec![at(x, 0.28), at(x + 0.005, 0.17)], 0.075));
    }

    // The pairs of legs move against each other, and each leg a little after
    // its neighbour.
    for (hip, shift) in [(0.30, 0.0), (0.36, 0.7), (0.62, 3.3), (0.68, 4.0)] {
        let swing = SWING * wave(shift);
        let raised = 0.10 * (turn + shift).cos().max(0.0);
        let knee = at(hip + swing * 0.45 + 0.02, 0.70 - raised * 0.4);
        let foot = at(hip + swing, 0.90 - raised);
        lines.push((vec![at(hip, 0.55), knee, foot], 0.085));
    }
    Pose { lines }
}

/// Steps per second for this much processor use, in percent.
pub fn speed(percent: f64) -> f64 {
    0.6 + percent.clamp(0.0, 100.0) / 100.0 * 4.4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_in_its_box_and_repeats() {
        for step in 0..40 {
            for (points, thickness) in pose(f64::from(step) / 40.0).lines {
                for (x, y) in points {
                    let edge = thickness as f32 / 2.0;
                    assert!(x - edge > -0.03 && x + edge < 1.03, "{x}");
                    assert!(y - edge > -0.03 && y + edge < 1.03, "{y}");
                }
            }
        }
        let points = |steps| pose(steps).lines[1].0.clone();
        for (a, b) in points(0.25).iter().zip(points(3.25)) {
            assert!((a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4);
        }
        assert!(speed(100.0) > 5.0 * speed(0.0));
    }
}
