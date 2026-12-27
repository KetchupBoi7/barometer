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
use barometer_core::layout::{Layout, Rect, BAR_HEIGHT};
use barometer_core::settings::LayoutMode;
use barometer_core::state::{Align, Graph, Scene, Text};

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
    surface: Option<Surface>,
}

/// A tinted box around the widget, for while it is being moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backdrop {
    pub color: Color,
    /// How far it reaches beyond the widget, in physical pixels.
    pub margin: i32,
}

/// A text style at one size, for labels (semi-bold) and values (regular).
pub struct Font {
    label: IDWriteTextFormat,
    value: IDWriteTextFormat,
    size: f32,
    /// The taskbar can't read the line height of fonts such as "Segoe UI
    /// Variable Text" and assumes one. Rows must do the same to line up.
    assumed_line: bool,
}

impl Font {
    fn line(&self, layout: &IDWriteTextLayout) -> Result<(f32, f32)> {
        let mut metrics = [DWRITE_LINE_METRICS::default()];
        let mut count = 0;
        unsafe { layout.GetLineMetrics(Some(&mut metrics), &mut count)? };
        Ok((metrics[0].height, metrics[0].baseline))
    }

    /// Height of a line and the distance from its top to the baseline.
    fn shown_line(&self, layout: &IDWriteTextLayout) -> Result<(f32, f32)> {
        if self.assumed_line {
            Ok((self.size * 1.2, self.size * 0.9))
        } else {
            self.line(layout)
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
            Ok(Self {
                dwrite: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                d2d,
                target,
                round_line,
                surface: None,
            })
        }
    }

    pub fn font(&self, family: &str, size: f64, mode: LayoutMode) -> Result<Font> {
        let create = |weight| unsafe {
            let format = self.dwrite.CreateTextFormat(
                &HSTRING::from(family),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size as f32,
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
        Ok(Font {
            label: create(DWRITE_FONT_WEIGHT_SEMI_BOLD)?,
            value: create(DWRITE_FONT_WEIGHT_NORMAL)?,
            size: size as f32,
            assumed_line: mode != LayoutMode::CompactOneRow
                && family.to_lowercase().starts_with("segoe ui variable "),
        })
    }

    fn text_layout(
        &self,
        font: &Font,
        text: &str,
        label: bool,
        width: f32,
    ) -> Result<IDWriteTextLayout> {
        let text: Vec<u16> = text.encode_utf16().collect();
        let format = if label { &font.label } else { &font.value };
        unsafe { self.dwrite.CreateTextLayout(&text, format, width, 1000.0) }
    }

    /// Width and height of some text, or zero if it can't be measured.
    pub fn measure(&self, font: &Font, text: &str, label: bool) -> (f64, f64) {
        let measure = || {
            let layout = self.text_layout(font, text, label, 10_000.0)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            unsafe { layout.GetMetrics(&mut metrics)? };
            let (height, _) = font.shown_line(&layout)?;
            Result::Ok((f64::from(metrics.width), f64::from(height)))
        };
        measure().unwrap_or_default()
    }

    /// `layout` and `scene` are in physical pixels.
    pub fn draw(
        &mut self,
        layout: &Layout,
        scene: &Scene,
        font: &Font,
        backdrop: Option<Backdrop>,
    ) -> Result<&Surface> {
        let margin = backdrop.map_or(0, |backdrop| backdrop.margin);
        let width = layout.width as i32 + 2 * margin;
        let height = layout.height as i32 + 2 * margin;
        self.paint(width, height, |this| unsafe {
            if let Some(Backdrop { color, .. }) = backdrop {
                this.fill_box(width, height, layout.scale, color, 0.3, color)?;
            }
            this.target
                .SetTransform(&Matrix3x2::translation(margin as f32, margin as f32));
            for bar in &scene.bars {
                let radius = (BAR_HEIGHT / 2.0 * layout.scale) as f32;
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
                this.draw_graph(graph, layout.scale)?;
            }
            for text in &scene.texts {
                this.draw_text(text, font)?;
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
        let font = self.font(family, 12.0 * scale, LayoutMode::Full)?;
        let sizes: Vec<_> = lines
            .iter()
            .enumerate()
            .map(|(index, line)| self.measure(&font, line, index == 0))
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
                    label: index == 0,
                    align: Align::Start,
                    color: text,
                    opacity: if index == 0 { 1.0 } else { 0.8 },
                };
                this.draw_text(&words, &font)?;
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
            self.target.Clear(Some(&D2D1_COLOR_F::default()));
            self.target.SetTransform(&Matrix3x2::identity());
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

    fn draw_text(&self, text: &Text, font: &Font) -> Result<()> {
        let layout = self.text_layout(font, &text.text, text.label, text.rect.width as f32)?;
        let alignment = match text.align {
            Align::Start => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::End => DWRITE_TEXT_ALIGNMENT_TRAILING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
        };
        unsafe { layout.SetTextAlignment(alignment)? };
        let (_, own_baseline) = font.line(&layout)?;
        let (height, baseline) = font.shown_line(&layout)?;
        let top = text.rect.y as f32 + ((text.rect.height as f32 - height.round()) / 2.0).round();
        // Letters stand on a whole pixel, which keeps them sharp.
        let origin = Vector2 {
            x: text.rect.x as f32,
            y: top + baseline.ceil() - own_baseline,
        };
        unsafe {
            self.target.DrawTextLayout(
                origin,
                &layout,
                &self.brush(text.color, text.opacity)?,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
        Ok(())
    }

    fn draw_graph(&self, graph: &Graph, scale: f64) -> Result<()> {
        if graph.runs.is_empty() {
            return Ok(());
        }
        let point = |&(x, y): &(f32, f32)| Vector2 {
            x: (graph.rect.x + f64::from(x) * scale) as f32,
            y: (graph.rect.y + f64::from(y) * scale) as f32,
        };
        unsafe {
            let path = self.d2d.CreatePathGeometry()?;
            let sink = path.Open()?;
            for run in &graph.runs {
                let points: Vec<Vector2> = run.iter().map(point).collect();
                sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddLines(&points[1..]);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            sink.Close()?;
            // The newest point is at the very edge: cut its line off there.
            let area = graph.rect;
            self.target.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: (area.x + area.width).floor() as f32,
                    bottom: f32::MAX,
                },
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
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

fn rect(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.x as f32,
        top: rect.y as f32,
        right: (rect.x + rect.width) as f32,
        bottom: (rect.y + rect.height) as f32,
    }
}
