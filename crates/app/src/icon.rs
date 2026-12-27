//! Draws the app's icon: a barometer's dial on a blue tile. Shared with the
//! build script, which puts it in the program file.

use std::f32::consts::PI;

/// The dial's centre and radius, in fractions of the icon's size.
const CENTER: (f32, f32) = (0.5, 0.56);
const RADIUS: f32 = 0.31;
/// The dial is open at the bottom. Angles run clockwise from the right.
const START: f32 = PI * 0.83;
const END: f32 = PI * 2.17;
/// Where the needle points. The dial is brighter up to there.
const NEEDLE: f32 = PI * 1.72;
/// How strong the rest of the dial is.
const FAINT: f32 = 0.45;

/// Red, green, blue and alpha for each pixel, from the top left.
pub fn rgba(size: u32) -> Vec<u8> {
    let scale = size as f32;
    let center = (CENTER.0 * scale, CENTER.1 * scale);
    let radius = RADIUS * scale;
    // Lines thinner than this would be a grey blur in small sizes.
    let half_line = (scale * 0.045).max(0.8);
    let tip = on_dial(center, radius * 0.62, NEEDLE);

    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let point = (x as f32 + 0.5, y as f32 + 0.5);
            let arc =
                |from, to| coverage(distance_to_arc(point, center, radius, from, to) - half_line);
            let needle = coverage(distance(point, center, tip) - half_line);
            let hub = coverage(distance(point, center, center) - half_line * 1.7);
            let white = (arc(START, END) * FAINT)
                .max(arc(START, NEEDLE))
                .max(needle)
                .max(hub);
            let down = point.1 / scale;
            for (top, bottom) in [(0x5C, 0x2F), (0x93, 0x63), (0xF5, 0xD0)] {
                let tile = top as f32 + (bottom as f32 - top as f32) * down;
                pixels.push((tile + (255.0 - tile) * white).round() as u8);
            }
            pixels.push((coverage(outside_tile(point, scale)) * 255.0).round() as u8);
        }
    }
    pixels
}

/// Turns a distance from an edge, in pixels, into how much of a pixel is inside.
fn coverage(outside: f32) -> f32 {
    (0.5 - outside).clamp(0.0, 1.0)
}

/// Distance from a square with rounded corners. Negative inside it.
fn outside_tile((x, y): (f32, f32), size: f32) -> f32 {
    let radius = size * 0.22;
    // On whole pixels, so that the straight edges are sharp.
    let margin = (size * 0.03).round();
    let inner = size / 2.0 - margin - radius;
    let dx = (x - size / 2.0).abs() - inner;
    let dy = (y - size / 2.0).abs() - inner;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius
}

fn on_dial((x, y): (f32, f32), radius: f32, angle: f32) -> (f32, f32) {
    (x + radius * angle.cos(), y + radius * angle.sin())
}

fn distance_to_arc(point: (f32, f32), center: (f32, f32), radius: f32, from: f32, to: f32) -> f32 {
    let (dx, dy) = (point.0 - center.0, point.1 - center.1);
    let angle = (dy.atan2(dx) - from).rem_euclid(2.0 * PI) + from;
    if angle <= to {
        return (dx.hypot(dy) - radius).abs();
    }
    // Beyond the ends, which are round.
    let to_end = |end| {
        let end = on_dial(center, radius, end);
        distance(point, end, end)
    };
    to_end(from).min(to_end(to))
}

/// Distance from a line between two points, which may be the same.
fn distance((x, y): (f32, f32), (ax, ay): (f32, f32), (bx, by): (f32, f32)) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let length = (dx * dx + dy * dy).max(f32::EPSILON);
    let along = (((x - ax) * dx + (y - ay) * dy) / length).clamp(0.0, 1.0);
    (x - ax - along * dx).hypot(y - ay - along * dy)
}
