//! Paints what egui wants to show without a screen or a graphics card, so that
//! tests can look at the window.

use std::collections::HashMap;

use eframe::egui::epaint::textures::TexturesDelta;
use eframe::egui::epaint::{ClippedPrimitive, ImageData, Mesh, Primitive, Vertex};
use eframe::egui::{Color32, ColorImage, Pos2, Rect, TextureId, Vec2};

#[derive(Default)]
pub struct Canvas {
    textures: HashMap<TextureId, ColorImage>,
}

impl Canvas {
    /// Has to see every frame, because later ones only bring what changed.
    pub fn take(&mut self, mut delta: TexturesDelta) {
        for (id, changes) in std::mem::take(&mut delta.set) {
            for change in changes {
                let ImageData::Color(image) = change.image;
                let Some([left, top]) = change.pos else {
                    self.textures.insert(id, image.as_ref().clone());
                    continue;
                };
                let whole = self.textures.get_mut(&id).unwrap();
                let (width, from) = (whole.width(), image.width());
                for (row, pixels) in image.pixels().chunks_exact(from).enumerate() {
                    let start = (top + row) * width + left;
                    whole.pixels_mut()[start..start + from].copy_from_slice(pixels);
                }
            }
        }
        for id in std::mem::take(&mut delta.free) {
            self.textures.remove(&id);
        }
    }

    /// Red, green, blue and alpha for each pixel, multiplied by alpha.
    pub fn paint(&self, shapes: &[ClippedPrimitive], size: [usize; 2], scale: f32) -> Vec<u8> {
        let mut pixels = vec![[0.0f32; 4]; size[0] * size[1]];
        for shape in shapes {
            let Primitive::Mesh(mesh) = &shape.primitive else {
                continue;
            };
            let Some(texture) = self.textures.get(&mesh.texture_id) else {
                continue;
            };
            let clip = Rect::from_min_max(
                (shape.clip_rect.min * scale).round(),
                (shape.clip_rect.max * scale).round(),
            );
            paint_mesh(&mut pixels, size, mesh, texture, clip, scale);
        }
        let bytes = pixels.into_iter().flatten();
        bytes.map(|value| (value * 255.0).round() as u8).collect()
    }
}

fn paint_mesh(
    pixels: &mut [[f32; 4]],
    [width, height]: [usize; 2],
    mesh: &Mesh,
    texture: &ColorImage,
    clip: Rect,
    scale: f32,
) {
    let (corners, _) = mesh.indices.as_chunks::<3>();
    for corners in corners {
        let [a, mut b, mut c] = corners.map(|index| mesh.vertices[index as usize]);
        let mut whole = cross(b.pos - a.pos, c.pos - a.pos) * scale * scale;
        if whole < 0.0 {
            std::mem::swap(&mut b, &mut c);
            whole = -whole;
        }
        if whole <= f32::EPSILON {
            continue;
        }
        let [pa, pb, pc] = [a, b, c].map(|corner| corner.pos * scale);
        let area = Rect::from_points(&[pa, pb, pc]).intersect(clip);
        // Most areas have one color, which is much quicker.
        let same = |other: &Vertex| other.uv == a.uv && other.color == a.color;
        let plain = (same(&b) && same(&c)).then(|| shade([a, b, c], [1.0, 0.0, 0.0], texture));
        let columns = area.left().max(0.0) as usize..(area.right().ceil() as usize).min(width);
        let rows = area.top().max(0.0) as usize..(area.bottom().ceil() as usize).min(height);
        for y in rows {
            for x in columns.clone() {
                let point = Pos2::new(x as f32 + 0.5, y as f32 + 0.5);
                if !clip.contains(point) {
                    continue;
                }
                let (Some(u), Some(v), Some(w)) = (
                    side(pb, pc, point),
                    side(pc, pa, point),
                    side(pa, pb, point),
                ) else {
                    continue;
                };
                let source = plain.unwrap_or_else(|| {
                    shade([a, b, c], [u, v, w].map(|part| part / whole), texture)
                });
                let below = &mut pixels[y * width + x];
                for (below, source_part) in below.iter_mut().zip(source) {
                    *below = source_part + *below * (1.0 - source[3]);
                }
            }
        }
    }
}

fn cross(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

/// Twice the area between an edge and a point inside of it. A point right on an
/// edge belongs to only one of the two triangles there.
fn side(from: Pos2, to: Pos2, point: Pos2) -> Option<f32> {
    let edge = to - from;
    let area = cross(edge, point - from);
    let owns = edge.y < 0.0 || (edge.y == 0.0 && edge.x > 0.0);
    (area > 0.0 || (area == 0.0 && owns)).then_some(area)
}

fn shade(corners: [Vertex; 3], parts: [f32; 3], texture: &ColorImage) -> [f32; 4] {
    let mut color = [0.0; 4];
    let mut at = Vec2::ZERO;
    for (corner, part) in corners.iter().zip(parts) {
        at += corner.uv.to_vec2() * part;
        for (sum, channel) in color.iter_mut().zip(corner.color.to_array()) {
            *sum += f32::from(channel) / 255.0 * part;
        }
    }
    let seen = sample(texture, at);
    std::array::from_fn(|i| color[i] * seen[i])
}

/// Between the four nearest pixels, as a graphics card does.
fn sample(texture: &ColorImage, at: Vec2) -> [f32; 4] {
    let [width, height] = texture.resolution();
    let at = at * Vec2::new(width as f32, height as f32) - Vec2::splat(0.5);
    let corner = at.floor();
    let part = at - corner;
    let pixel = |dx: f32, dy: f32| {
        let x = (corner.x + dx).clamp(0.0, width as f32 - 1.0) as usize;
        let y = (corner.y + dy).clamp(0.0, height as f32 - 1.0) as usize;
        Color32::to_array(&texture.pixels()[y * width + x])
    };
    let mut seen = [0.0; 4];
    for (dx, dy, share) in [
        (0.0, 0.0, (1.0 - part.x) * (1.0 - part.y)),
        (1.0, 0.0, part.x * (1.0 - part.y)),
        (0.0, 1.0, (1.0 - part.x) * part.y),
        (1.0, 1.0, part.x * part.y),
    ] {
        if share > 0.001 {
            for (sum, channel) in seen.iter_mut().zip(pixel(dx, dy)) {
                *sum += f32::from(channel) / 255.0 * share;
            }
        }
    }
    seen
}
