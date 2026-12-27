//! The widget as it will look, at the top of every page.
//!
//! Drawn by the widget's own code with real readings, on an imaginary taskbar
//! with plenty of room. It runs down the side if the real one does.

use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use eframe::egui::*;

use barometer_core::color::{Palette, Theme};
use barometer_core::layout::{FontMetrics, WIDGET_HEIGHT};
use barometer_core::metrics::Snapshot;
use barometer_core::placement::{self, Preferred, Spot, Taskbar};
use barometer_core::settings::{LayoutMode, Settings, WidthMode};
use barometer_core::state::{Scene, WidgetState};

use crate::log;
use crate::render::Renderer;
use crate::sensors::Worker;
use crate::taskbar;

const TASKBAR_HEIGHT: f32 = 48.0;
const PADDING: f32 = 12.0;

pub struct Preview {
    renderer: Option<Renderer>,
    worker: Worker,
    samples: Receiver<Snapshot>,
    state: WidgetState,
    theme: Theme,
    /// What the readings were collected with.
    collected: Settings,
    /// When the newest reading arrived. Graphs only move then, as they do on
    /// the taskbar.
    now: Instant,
    drawn: Option<Drawn>,
    /// These settings leave no room for anything.
    empty: bool,
}

struct Drawn {
    from: Input,
    scene: Scene,
    image: TextureHandle,
}

/// Everything the picture depends on, besides readings that came with `now`.
#[derive(Clone, PartialEq)]
struct Input {
    settings: Settings,
    theme: Theme,
    now: Instant,
    /// Points it may be wide, and pixels in each.
    room: f64,
    pixels_per_point: f64,
    /// How wide the taskbar is, if it is at the side of the screen.
    side: Option<f64>,
    /// The width to match, if that is wanted.
    tray: Option<f64>,
}

impl Preview {
    pub fn new(settings: &Settings, ctx: &Context) -> Self {
        let (sender, samples) = mpsc::channel();
        let ctx = ctx.clone();
        let worker = Worker::start(settings.clone(), move |sample| {
            let _ = sender.send(sample);
            ctx.request_repaint();
        });
        Self {
            renderer: Renderer::new()
                .inspect_err(|error| log!("no preview: {error}"))
                .ok(),
            worker,
            samples,
            state: WidgetState::default(),
            theme: taskbar::theme(),
            collected: settings.clone(),
            now: Instant::now(),
            drawn: None,
            empty: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.empty
    }

    /// Collects readings the way `settings` ask for. Restarting the sensors
    /// takes a moment, so this waits until a change is finished.
    pub fn follow(&mut self, settings: &Settings) {
        if !settings.same_sensors(&self.collected) {
            self.worker.update(settings.clone());
        }
        if !settings.same_history(&self.collected) {
            self.state.clear_history();
        }
        self.collected = settings.clone();
    }

    pub fn latest(&self) -> Option<&Snapshot> {
        self.state.latest()
    }

    pub fn show(&mut self, ui: &mut Ui, settings: &Settings) {
        while let Ok(sample) = self.samples.try_recv() {
            self.now = sample.captured_at;
            self.state.push(sample, settings);
            self.theme = taskbar::theme();
        }

        let side = taskbar::side_width();
        // A column needs height. Readings and settings don't change it much, so
        // the page below stays where it is.
        let height = match (side, &self.drawn) {
            (Some(_), Some(drawn)) => {
                drawn.image.resolution_vec2().y / ui.ctx().pixels_per_point() + 2.0 * PADDING
            }
            _ => TASKBAR_HEIGHT,
        };
        let size = vec2(ui.available_width(), height);
        let (bar, response) = ui.allocate_exact_size(size, Sense::hover());
        // Windows' own taskbar colours, without the tint of the wallpaper.
        let fill = Color32::from_gray(if self.theme.light { 0xEE } else { 0x1C });
        let border = ui.visuals().widgets.inactive.bg_stroke;
        ui.painter()
            .rect(bar, 6.0, fill, border, StrokeKind::Inside);

        let pixels_per_point = ui.ctx().pixels_per_point();
        let input = Input {
            settings: settings.clone(),
            theme: self.theme,
            now: self.now,
            room: f64::from(bar.width() - 2.0 * PADDING),
            pixels_per_point: f64::from(pixels_per_point),
            side,
            tray: taskbar::tray_width().filter(|_| settings.width_mode == WidthMode::MatchTray),
        };
        if self.drawn.as_ref().is_none_or(|drawn| drawn.from != input) {
            if let Err(error) = self.draw(ui.ctx(), input) {
                log!("preview failed: {error}");
            }
        }
        let Some(drawn) = &self.drawn else {
            if self.empty {
                let words = "Hidden at this width";
                let font = TextStyle::Small.resolve(ui.style());
                let gray = Color32::from_gray(0x80);
                ui.painter()
                    .text(bar.center(), Align2::CENTER_CENTER, words, font, gray);
                response.widget_info(|| {
                    WidgetInfo::labeled(Role::Image, true, format!("Preview: {words}"))
                });
            }
            return;
        };
        response.widget_info(|| {
            let words = drawn.scene.texts.iter().map(|text| text.text.as_str());
            let words: Vec<_> = words.collect();
            WidgetInfo::labeled(Role::Image, true, format!("Preview: {}", words.join(" ")))
        });
        let size = drawn.image.resolution_vec2() / pixels_per_point;
        // On whole pixels, or the text would blur.
        let corner = (bar.center() - size / 2.0) * pixels_per_point;
        let corner = pos2(corner.x.round(), corner.y.round()) / pixels_per_point;
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        ui.painter().with_clip_rect(bar).image(
            drawn.image.id(),
            Rect::from_min_size(corner, size),
            whole,
            Color32::WHITE,
        );
    }

    fn draw(&mut self, ctx: &Context, input: Input) -> windows::core::Result<()> {
        let Some(renderer) = &mut self.renderer else {
            return Ok(());
        };
        let settings = &input.settings;
        let family = &settings.font_family;
        let size = f64::from(settings.font_size);
        let font = renderer.font(family, size, LayoutMode::Full)?;
        let metrics = FontMetrics::measure(
            settings.network_bits(),
            self.state.budgets(),
            |text, label| renderer.measure(&font, text, label),
        );
        const LENGTH: f64 = 10_000.0;
        let empty = Taskbar {
            vertical: input.side.is_some(),
            length: LENGTH,
            tray: input.tray.map(|width| LENGTH - width),
            thickness: input.side.unwrap_or(f64::from(TASKBAR_HEIGHT)),
            ..Taskbar::default()
        };
        let preferred = Preferred {
            spot: Spot::Offset(0.0),
            previous: 0.0,
        };
        let found = placement::resolve(settings, &empty, preferred, &metrics);
        self.empty = found.is_none();
        let Some(found) = found else {
            self.drawn = None;
            return Ok(());
        };
        // A wide widget in a narrow window is shown smaller, but complete.
        let fit = (input.room / found.layout.width).min(1.0);
        let scale = found.scale * fit * input.pixels_per_point;
        let layout = found.layout.to_pixels(scale);
        let palette = Palette::resolve(settings, input.theme);
        let scene = self.state.scene(&layout, settings, &palette, input.now);
        let font = renderer.font(family, size * scale, layout.mode)?;
        let surface = renderer.draw(&layout, &scene, &font, None)?;
        let size = [surface.width as usize, surface.height as usize];
        let image = ColorImage::from_rgba_premultiplied(size, &surface.rgba());
        self.drawn = Some(Drawn {
            from: input,
            scene,
            image: ctx.load_texture("preview", image, TextureOptions::NEAREST),
        });
        Ok(())
    }
}

const _: () = assert!(WIDGET_HEIGHT <= TASKBAR_HEIGHT as f64);
