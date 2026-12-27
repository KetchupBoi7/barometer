//! Draws the app's icon: a white graph line on a blue tile. Shared with the
//! build script, which puts it in the program file.

/// The line, in fractions of the icon's size.
const LINE: [(f32, f32); 5] = [
    (0.18, 0.62),
    (0.36, 0.62),
    (0.50, 0.28),
    (0.64, 0.74),
    (0.82, 0.46),
];

/// Red, green, blue and alpha for each pixel, from the top left.
pub fn rgba(size: u32) -> Vec<u8> {
    let scale = size as f32;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let point = (x as f32 + 0.5, y as f32 + 0.5);
            let tile = coverage(outside_tile(point, scale));
            let line = LINE
                .windows(2)
                .map(|ends| {
                    let place = |(x, y): (f32, f32)| (x * scale, y * scale);
                    distance(point, place(ends[0]), place(ends[1]))
                })
                .fold(f32::MAX, f32::min);
            let line = coverage(line - (scale * 0.05).max(0.8));
            let down = point.1 / scale;
            for (top, bottom) in [(0x5C, 0x2F), (0x93, 0x63), (0xF5, 0xD0)] {
                let tile_color = top as f32 + (bottom as f32 - top as f32) * down;
                pixels.push((tile_color + (255.0 - tile_color) * line).round() as u8);
            }
            pixels.push((tile * 255.0).round() as u8);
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
    let inner = size / 2.0 - size * 0.03 - radius;
    let dx = (x - size / 2.0).abs() - inner;
    let dy = (y - size / 2.0).abs() - inner;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius
}

fn distance((x, y): (f32, f32), (ax, ay): (f32, f32), (bx, by): (f32, f32)) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let along = ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy);
    let along = along.clamp(0.0, 1.0);
    (x - ax - along * dx).hypot(y - ay - along * dy)
}
