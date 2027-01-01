//! Draws the widget into a transparent bitmap.

use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows_numerics::{Matrix3x2, Vector2};

use barometer_core::color::Color;
use barometer_core::layout::{Face, Layout, Rect, BAR_HEIGHT};
use barometer_core::settings::{LayoutMode, Settings};
use barometer_core::state::{Align, Graph, Scene, Shape, Text};

const GRAPH_STROKE: f64 = 1.25;

/// A 32-bit image with premultiplied alpha, ready for a layered window.
pub struct Surface {
    pub dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *const u8,
    pub width: i32,
    pub height: i32,
}

impl Surface {
    fn new(width: i32, height: i32) -> Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // Top row first.
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut pixels = std::ptr::null_mut();
            match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut pixels, None, 0) {
                Ok(bitmap) => Ok(Self {
                    dc,
                    bitmap,
                    previous: SelectObject(dc, bitmap.into()),
                    pixels: pixels.cast(),
                    width,
                    height,
                }),
                Err(error) => {
                    let _ = DeleteDC(dc);
                    Err(error)
                }
            }
        }
    }

    /// A copy of the image as red, green, blue and alpha bytes, premultiplied.
    pub fn rgba(&self) -> Vec<u8> {
        let size = self.width as usize * self.height as usize * 4;
        // The bitmap owns this many bytes until it is dropped. Windows may
        // still be drawing into them, so that has to finish first.
        let bgra = unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.pixels, size)
        };
        bgra.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[blue, green, red, alpha]| [red, green, blue, alpha])
            .collect()
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub struct Renderer {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    round_line: ID2D1StrokeStyle,
    /// Windows' font of symbols: the newer one, if this Windows has it.
    icons: &'static str,
    surface: Option<Surface>,
}

/// A tinted box around the widget, for while it is being moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backdrop {
    pub color: Color,
    /// How far it reaches beyond the widget, in physical pixels.
    pub margin: i32,
}

/// What is drawn around and behind a scene.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Around {
    pub backdrop: Option<Backdrop>,
    /// Windows sends no mouse messages for fully transparent pixels. This makes
    /// them count, without anyone being able to see it.
    pub solid: bool,
    /// How much further that reaches on each side, in physical pixels.
    pub space: RECT,
}

/// How large a picture is in physical pixels, and how many of them make up a
/// logical one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Canvas {
    pub width: f64,
    pub height: f64,
    pub scale: f64,
}

impl From<&Layout> for Canvas {
    fn from(layout: &Layout) -> Self {
        Self {
            width: layout.width,
            height: layout.height,
            scale: layout.scale,
        }
    }
}

/// The text styles at one size.
pub struct Font {
    /// In the order of [`FACES`].
    formats: [IDWriteTextFormat; FACES.len()],
    size: f32,
    /// The taskbar can't read the line height of fonts such as "Segoe UI
    /// Variable Text" and assumes one. Rows must do the same to line up.
    assumed_line: bool,
    outline: bool,
}

/// Each kind of text, and how large it is compared to the others.
const FACES: [(Face, f32); 5] = [
    (Face::Value, 1.0),
    (Face::Label, 1.0),
    (Face::Icon, 1.1),
    (Face::Title, 1.25),
    (Face::Small, 0.9),
];

impl Font {
    fn index(face: Face) -> usize {
        FACES.iter().position(|(f, _)| *f == face).unwrap_or(0)
    }

    fn line(&self, layout: &IDWriteTextLayout) -> Result<(f32, f32)> {
        let mut metrics = [DWRITE_LINE_METRICS::default()];
        let mut count = 0;
        unsafe { layout.GetLineMetrics(Some(&mut metrics), &mut count)? };
        Ok((metrics[0].height, metrics[0].baseline))
    }

    /// Height of a line and the distance from its top to the baseline.
    fn shown_line(&self, layout: &IDWriteTextLayout, face: Face) -> Result<(f32, f32)> {
        if self.assumed_line && matches!(face, Face::Value | Face::Label) {
            Ok((self.size * 1.2, self.size * 0.9))
        } else {
            self.line(layout)
        }
    }
}

/// What a font is made of.
#[derive(Clone, Copy, Debug)]
pub struct FontStyle<'a> {
    pub family: &'a str,
    pub bold: bool,
    pub outline: bool,
}

impl<'a> From<&'a Settings> for FontStyle<'a> {
    fn from(settings: &'a Settings) -> Self {
        Self {
            family: &settings.font_family,
            bold: settings.bold_text,
            outline: settings.text_outline,
        }
    }
}

impl Renderer {
    pub fn new() -> Result<Self> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                // Drawing this little on the GPU would load its whole driver, and
                // could keep a laptop's second GPU awake.
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                // One unit is one pixel. Layouts arrive already scaled.
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            })?;
            // Coloured sub-pixel text can't be blended onto a taskbar.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let round_line = d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 1.0,
                    ..Default::default()
                },
                None,
            )?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Self {
                icons: icon_family(&dwrite),
                dwrite,
                d2d,
                target,
                round_line,
                surface: None,
            })
        }
    }

    pub fn font(&self, style: FontStyle, size: f64, mode: LayoutMode) -> Result<Font> {
        let family = HSTRING::from(style.family);
        let icons = HSTRING::from(self.icons);
        let create = |(face, factor): (Face, f32)| unsafe {
            let weight = match face {
                Face::Icon => DWRITE_FONT_WEIGHT_NORMAL,
                Face::Label | Face::Title if style.bold => DWRITE_FONT_WEIGHT_BOLD,
                Face::Label | Face::Title => DWRITE_FONT_WEIGHT_SEMI_BOLD,
                _ if style.bold => DWRITE_FONT_WEIGHT_SEMI_BOLD,
                _ => DWRITE_FONT_WEIGHT_NORMAL,
            };
            let format = self.dwrite.CreateTextFormat(
                if face == Face::Icon { &icons } else { &family },
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size as f32 * factor,
                w!("en-us"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let ellipsis = self.dwrite.CreateEllipsisTrimmingSign(&format)?;
            format.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                },
                &ellipsis,
            )?;
            Result::Ok(format)
        };
        let [value, label, icon, title, small] = FACES;
        Ok(Font {
            formats: [
                create(value)?,
                create(label)?,
                create(icon)?,
                create(title)?,
                create(small)?,
            ],
            size: size as f32,
            assumed_line: mode != LayoutMode::CompactOneRow
                && style
                    .family
                    .to_lowercase()
                    .starts_with("segoe ui variable "),
            outline: style.outline,
        })
    }

    fn text_layout(
        &self,
        font: &Font,
        text: &str,
        face: Face,
        width: f32,
    ) -> Result<IDWriteTextLayout> {
        let text: Vec<u16> = text.encode_utf16().collect();
        let format = &font.formats[Font::index(face)];
        unsafe { self.dwrite.CreateTextLayout(&text, format, width, 1000.0) }
    }

    /// Width and height of some text, or zero if it can't be measured.
    pub fn measure(&self, font: &Font, text: &str, face: Face) -> (f64, f64) {
        let measure = || {
            let layout = self.text_layout(font, text, face, 10_000.0)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            unsafe { layout.GetMetrics(&mut metrics)? };
            let (height, _) = font.shown_line(&layout, face)?;
            Result::Ok((f64::from(metrics.width), f64::from(height)))
        };
        measure().unwrap_or_default()
    }

    /// What was drawn last.
    pub fn last(&self) -> Option<&Surface> {
        self.surface.as_ref()
    }

    /// Everything in `scene` is in physical pixels.
    pub fn draw(
        &mut self,
        canvas: Canvas,
        scene: &Scene,
        font: &Font,
        around: Around,
    ) -> Result<&Surface> {
        let margin = around.backdrop.map_or(0, |backdrop| backdrop.margin);
        let space = around.space;
        let (left, top) = (margin + space.left, margin + space.top);
        let width = left + canvas.width as i32 + margin + space.right;
        let height = top + canvas.height as i32 + margin + space.bottom;
        self.paint(width, height, |this| unsafe {
            if around.solid {
                this.target.Clear(Some(&D2D1_COLOR_F {
                    a: 1.0 / 255.0,
                    ..Default::default()
                }));
            }
            if let Some(Backdrop { color, .. }) = around.backdrop {
                this.fill_box(width, height, canvas.scale, color, 0.3, color)?;
            }
            this.target
                .SetTransform(&Matrix3x2::translation(left as f32, top as f32));
            for shape in &scene.back {
                this.draw_shape(shape)?;
            }
            for bar in &scene.bars {
                let radius = (BAR_HEIGHT / 2.0 * canvas.scale) as f32;
                this.target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: rect(Rect {
                            width: bar.rect.width.round(),
                            ..bar.rect
                        }),
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &this.brush(bar.color, bar.opacity)?,
                );
            }
            for graph in &scene.graphs {
                this.draw_graph(graph, canvas.scale)?;
            }
            for shape in &scene.shapes {
                this.draw_shape(shape)?;
            }
            for text in &scene.texts {
                this.draw_text(text, font, canvas.scale)?;
            }
            Ok(())
        })
    }

    /// A small box with a few lines of text. The first one is emphasised.
    pub fn draw_note(
        &mut self,
        lines: &[&str],
        family: &str,
        scale: f64,
        light: bool,
    ) -> Result<&Surface> {
        let style = FontStyle {
            family,
            bold: false,
            outline: false,
        };
        let font = self.font(style, 12.0 * scale, LayoutMode::Full)?;
        let face = |index: usize| {
            if index == 0 {
                Face::Label
            } else {
                Face::Value
            }
        };
        let sizes: Vec<_> = lines
            .iter()
            .enumerate()
            .map(|(index, line)| self.measure(&font, line, face(index)))
            .collect();
        let padding = (10.0 * scale).round();
        let widest = sizes
            .iter()
            .fold(0.0, |widest: f64, size| widest.max(size.0));
        let line_height = sizes.iter().fold(0.0, |tallest: f64, s| tallest.max(s.1)) * 1.3;
        let width = (widest + 2.0 * padding).ceil() as i32 + 2;
        let height = (line_height * lines.len() as f64 + 1.4 * padding).ceil() as i32;
        let gray = |level| Color::rgb(level, level, level);
        let (fill, line, text) = if light {
            (gray(0xF9), gray(0xC8), gray(0x1A))
        } else {
            (gray(0x2C), gray(0x55), gray(0xFF))
        };
        self.paint(width, height, |this| {
            this.fill_box(width, height, scale, fill, 1.0, line)?;
            for (index, words) in lines.iter().enumerate() {
                let words = Text {
                    rect: Rect {
                        x: padding,
                        y: 0.7 * padding + index as f64 * line_height,
                        width: f64::from(width) - 2.0 * padding,
                        height: line_height,
                    },
                    text: (*words).to_owned(),
                    // Values align to the right, and a note reads from the left.
                    face: face(index),
                    align: Align::Start,
                    color: text,
                    opacity: if index == 0 { 1.0 } else { 0.8 },
                };
                this.draw_text(&words, &font, scale)?;
            }
            Ok(())
        })
    }

    fn fill_box(
        &self,
        width: i32,
        height: i32,
        scale: f64,
        fill: Color,
        opacity: f64,
        line: Color,
    ) -> Result<()> {
        let radius = (4.0 * scale) as f32;
        let shape = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 0.5,
                top: 0.5,
                right: width as f32 - 0.5,
                bottom: height as f32 - 0.5,
            },
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            self.target
                .FillRoundedRectangle(&shape, &self.brush(fill, opacity)?);
            self.target.DrawRoundedRectangle(
                &shape,
                &self.brush(line, 1.0)?,
                scale.round().max(1.0) as f32,
                None,
            );
        }
        Ok(())
    }

    /// Runs `contents` on an empty surface of this size.
    fn paint(
        &mut self,
        width: i32,
        height: i32,
        contents: impl FnOnce(&Self) -> Result<()>,
    ) -> Result<&Surface> {
        let surface = match self.surface.take() {
            Some(surface) if (surface.width, surface.height) == (width, height) => surface,
            _ => Surface::new(width, height)?,
        };
        let bounds = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        unsafe {
            self.target.BindDC(surface.dc, &bounds)?;
            self.target.BeginDraw();
            self.target.SetTransform(&Matrix3x2::identity());
            self.target.Clear(Some(&D2D1_COLOR_F::default()));
            // Drawing has to end even after a failure, or it never starts again.
            let painted = contents(self);
            self.target.EndDraw(None, None)?;
            painted?;
        }
        Ok(self.surface.insert(surface))
    }

    fn brush(&self, color: Color, opacity: f64) -> Result<ID2D1SolidColorBrush> {
        let channel = |value: u8| f32::from(value) / 255.0;
        unsafe {
            self.target.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: channel(color.r),
                    g: channel(color.g),
                    b: channel(color.b),
                    a: channel(color.a) * opacity as f32,
                },
                None,
            )
        }
    }

    fn draw_text(&self, text: &Text, font: &Font, scale: f64) -> Result<()> {
        let layout = self.text_layout(font, &text.text, text.face, text.rect.width as f32)?;
        let alignment = match text.align {
            Align::Start => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::End => DWRITE_TEXT_ALIGNMENT_TRAILING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
        };
        unsafe { layout.SetTextAlignment(alignment)? };
        let (_, own_baseline) = font.line(&layout)?;
        let (height, baseline) = font.shown_line(&layout, text.face)?;
        let top = text.rect.y as f32 + ((text.rect.height as f32 - height.round()) / 2.0).round();
        // Letters stand on a whole pixel, which keeps them sharp.
        let origin = Vector2 {
            x: text.rect.x as f32,
            y: top + baseline.ceil() - own_baseline,
        };
        let draw = |x: f32, y: f32, brush: &ID2D1SolidColorBrush| unsafe {
            let origin = Vector2 {
                x: origin.x + x,
                y: origin.y + y,
            };
            self.target
                .DrawTextLayout(origin, &layout, brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        };
        if font.outline {
            let behind = if text.color.is_light() {
                Color::rgb(0, 0, 0)
            } else {
                Color::rgb(255, 255, 255)
            };
            // Eight faint copies all around add up to a soft edge.
            let brush = self.brush(behind, 0.35 * text.opacity)?;
            let far = scale.round().max(1.0) as f32;
            for (x, y) in [
                (0, 1),
                (1, 0),
                (0, -1),
                (-1, 0),
                (1, 1),
                (1, -1),
                (-1, 1),
                (-1, -1),
            ] {
                draw(x as f32 * far, y as f32 * far, &brush);
            }
        }
        draw(0.0, 0.0, &self.brush(text.color, text.opacity)?);
        Ok(())
    }

    fn draw_shape(&self, shape: &Shape) -> Result<()> {
        let rounded = |area: Rect, radius: f64| D2D1_ROUNDED_RECT {
            rect: rect(area),
            radiusX: radius as f32,
            radiusY: radius as f32,
        };
        let vector = |(x, y): (f32, f32)| Vector2 { x, y };
        match shape {
            Shape::Box {
                rect: area,
                radius,
                color,
                opacity,
            } => unsafe {
                let brush = self.brush(*color, *opacity)?;
                self.target
                    .FillRoundedRectangle(&rounded(*area, *radius), &brush);
            },
            Shape::Frame {
                rect: area,
                radius,
                width,
                color,
                opacity,
            } => unsafe {
                let inside = Rect {
                    x: area.x + width / 2.0,
                    y: area.y + width / 2.0,
                    width: area.width - width,
                    height: area.height - width,
                };
                let shape = rounded(inside, (radius - width / 2.0).max(0.0));
                let brush = self.brush(*color, *opacity)?;
                self.target
                    .DrawRoundedRectangle(&shape, &brush, *width as f32, None);
            },
            Shape::Arc {
                center,
                radius,
                start,
                sweep,
                width,
                color,
                opacity,
            } => unsafe {
                let brush = self.brush(*color, *opacity)?;
                let (width, radius) = (*width as f32, *radius as f32);
                if *sweep >= 359.9 {
                    let circle = D2D1_ELLIPSE {
                        point: vector(*center),
                        radiusX: radius,
                        radiusY: radius,
                    };
                    self.target.DrawEllipse(&circle, &brush, width, None);
                    return Ok(());
                }
                let on_circle = |degrees: f64| {
                    let angle = degrees.to_radians();
                    vector((
                        center.0 + angle.sin() as f32 * radius,
                        center.1 - angle.cos() as f32 * radius,
                    ))
                };
                let path = self.d2d.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(on_circle(*start), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: on_circle(start + sweep),
                    size: D2D_SIZE_F {
                        width: radius,
                        height: radius,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: if *sweep > 180.0 {
                        D2D1_ARC_SIZE_LARGE
                    } else {
                        D2D1_ARC_SIZE_SMALL
                    },
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                self.target
                    .DrawGeometry(&path, &brush, width, &self.round_line);
            },
            Shape::Line {
                points,
                width,
                color,
                opacity,
            } => unsafe {
                let Some((first, rest)) = points.split_first() else {
                    return Ok(());
                };
                let rest: Vec<Vector2> = rest.iter().copied().map(vector).collect();
                let path = self.d2d.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(vector(*first), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddLines(&rest);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                let brush = self.brush(*color, *opacity)?;
                self.target
                    .DrawGeometry(&path, &brush, *width as f32, &self.round_line);
            },
        }
        Ok(())
    }

    fn draw_graph(&self, graph: &Graph, scale: f64) -> Result<()> {
        let area = graph.rect;
        for ([x, y, width, height], color) in &graph.columns {
            let logical = |value: f32| f64::from(value) * scale;
            let column = Rect {
                x: area.x + logical(*x),
                y: area.y + logical(*y),
                width: logical(*width),
                height: logical(*height),
            };
            unsafe {
                self.target
                    .FillRectangle(&rect(column), &self.brush(*color, graph.opacity)?);
            }
        }
        if graph.runs.is_empty() {
            return Ok(());
        }
        let point = |&(x, y): &(f32, f32)| Vector2 {
            x: (area.x + f64::from(x) * scale) as f32,
            y: (area.y + f64::from(y) * scale) as f32,
        };
        let bottom = (area.y + area.height) as f32;
        unsafe {
            let path = self.d2d.CreatePathGeometry()?;
            let sink = path.Open()?;
            let below = self.d2d.CreatePathGeometry()?;
            let below_sink = below.Open()?;
            for run in &graph.runs {
                let points: Vec<Vector2> = run.iter().map(point).collect();
                sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddLines(&points[1..]);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                let last = points[points.len() - 1];
                let start = Vector2 {
                    x: points[0].x,
                    y: bottom,
                };
                below_sink.BeginFigure(start, D2D1_FIGURE_BEGIN_FILLED);
                below_sink.AddLines(&points);
                below_sink.AddLine(Vector2 {
                    x: last.x,
                    y: bottom,
                });
                below_sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
            sink.Close()?;
            below_sink.Close()?;
            // The newest point is at the very edge: cut its line off there.
            self.target.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: (area.x + area.width).floor() as f32,
                    bottom: f32::MAX,
                },
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            if graph.area {
                let brush = self.brush(graph.color, graph.opacity * 0.35)?;
                self.target.FillGeometry(&below, &brush, None);
            }
            self.target.DrawGeometry(
                &path,
                &self.brush(graph.color, graph.opacity)?,
                (GRAPH_STROKE * scale) as f32,
                &self.round_line,
            );
            self.target.PopAxisAlignedClip();
        }
        Ok(())
    }
}

/// The first of Windows' symbol fonts that is installed.
fn icon_family(dwrite: &IDWriteFactory) -> &'static str {
    const NAMES: [&str; 2] = ["Segoe Fluent Icons", "Segoe MDL2 Assets"];
    let installed = |name: &str| unsafe {
        let mut fonts = None;
        dwrite.GetSystemFontCollection(&mut fonts, false).ok()?;
        let (mut index, mut exists) = (0, false.into());
        fonts?
            .FindFamilyName(&HSTRING::from(name), &mut index, &mut exists)
            .ok()?;
        exists.as_bool().then_some(())
    };
    NAMES
        .into_iter()
        .find(|name| installed(name).is_some())
        .unwrap_or(NAMES[1])
}

fn rect(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.x as f32,
        top: rect.y as f32,
        right: (rect.x + rect.width) as f32,
        bottom: (rect.y + rect.height) as f32,
    }
}
