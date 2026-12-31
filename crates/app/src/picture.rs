//! A picture of the widget without a window, for the preview and for other
//! programs.

use std::time::Instant;

use windows::core::Result;

use barometer_core::color::{Palette, Theme};
use barometer_core::layout::{CapacityBudgets, FontMetrics};
use barometer_core::placement::{self, Preferred, Spot, Taskbar};
use barometer_core::settings::{LayoutMode, Settings};
use barometer_core::state::WidgetState;

use crate::render::{Around, Renderer};

/// How high Windows 11 makes its taskbar, in logical pixels.
pub const TASKBAR_HEIGHT: f64 = 48.0;

/// Everything besides the readings that a picture depends on.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub settings: Settings,
    pub theme: Theme,
    /// Physical pixels in each logical one.
    pub scale: f64,
    /// How wide it may be, in logical pixels. A wider one is shown smaller.
    pub room: f64,
    /// How wide the taskbar is, if it is at the side of the screen.
    pub side: Option<f64>,
    /// The width to match, if that is wanted.
    pub tray: Option<f64>,
}

pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Red, green, blue and alpha for each pixel, multiplied by alpha.
    pub rgba: Vec<u8>,
    /// What can be read in it.
    pub words: String,
}

pub struct Painter {
    renderer: Renderer,
    budgets: CapacityBudgets,
}

impl Painter {
    pub fn new() -> Result<Self> {
        Ok(Self {
            renderer: Renderer::new()?,
            budgets: CapacityBudgets::default(),
        })
    }

    /// `None` if these settings leave no room for anything.
    pub fn paint(
        &mut self,
        state: &WidgetState,
        input: &Input,
        now: Instant,
    ) -> Result<Option<Picture>> {
        let settings = &input.settings;
        let renderer = &mut self.renderer;
        self.budgets = state.budgets_for(settings, &self.budgets);
        let size = f64::from(settings.font_size);
        let font = renderer.font(settings.into(), size, LayoutMode::Full)?;
        let metrics = FontMetrics::measure(settings, &self.budgets, |text, face| {
            renderer.measure(&font, text, face)
        });
        // Plenty of room, unlike on most real ones.
        const LENGTH: f64 = 10_000.0;
        let empty = Taskbar {
            vertical: input.side.is_some(),
            length: LENGTH,
            tray: input.tray.map(|width| LENGTH - width),
            thickness: input.side.unwrap_or(TASKBAR_HEIGHT),
            ..Taskbar::default()
        };
        let preferred = Preferred {
            spot: Spot::Offset(0.0),
            previous: 0.0,
        };
        let Some(found) = placement::resolve(settings, &empty, preferred, &metrics) else {
            return Ok(None);
        };
        let fit = (input.room / found.layout.width).min(1.0);
        let scale = found.scale * fit * input.scale;
        let layout = found.layout.to_pixels(scale);
        let palette = Palette::resolve(settings, input.theme);
        let scene = state.scene(&layout, settings, &palette, now, None);
        let font = renderer.font(settings.into(), size * scale, layout.mode)?;
        let surface = renderer.draw((&layout).into(), &scene, &font, Around::default())?;
        let words: Vec<_> = scene.texts.iter().map(|text| text.text.as_str()).collect();
        Ok(Some(Picture {
            width: surface.width as u32,
            height: surface.height as u32,
            rgba: surface.rgba(),
            words: words.join(" "),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use barometer_core::metrics::Snapshot;

    #[test]
    fn draws_what_fits() {
        let mut painter = Painter::new().unwrap();
        let mut state = WidgetState::default();
        let now = Instant::now();
        let settings = Settings::default();
        let mut snapshot = Snapshot::empty(now);
        snapshot.cpu = Some(42.0);
        state.push(snapshot, &settings);
        let mut input = Input {
            settings,
            theme: Theme::default(),
            scale: 2.0,
            room: 1000.0,
            side: None,
            tray: None,
        };
        let picture = painter.paint(&state, &input, now).unwrap().unwrap();
        assert_eq!(picture.width, 820);
        assert!(picture.words.contains("42%"), "{}", picture.words);
        assert_eq!(
            picture.rgba.len() as u32,
            picture.width * picture.height * 4
        );
        input.room = 205.0;
        let smaller = painter.paint(&state, &input, now).unwrap().unwrap();
        assert_eq!(smaller.width, 410);
        input.settings.width = 0;
        assert!(painter.paint(&state, &input, now).unwrap().is_none());
    }
}
