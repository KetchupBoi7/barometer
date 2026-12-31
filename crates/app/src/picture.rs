//! A picture of the widget without a window, for the preview and for other
//! programs.

use std::time::{Duration, Instant};

use windows::core::Result;

use barometer_core::color::{Palette, Theme};
use barometer_core::lang::tr;
use barometer_core::layout::{CapacityBudgets, FontMetrics, Rect};
use barometer_core::metrics::{Memory, Network, Snapshot};
use barometer_core::placement::{self, Preferred, Spot, Taskbar};
use barometer_core::reading::{Kind, Reading, Slot, Value};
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
    /// Where each item of the custom layout is, by its number in the settings.
    pub items: Vec<(usize, Rect)>,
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
            items: layout.items.iter().map(|i| (i.index, i.area)).collect(),
        }))
    }
}

/// Made-up readings of an ordinary afternoon, for showing what a look is like.
pub fn example(settings: &Settings, end: Instant) -> WidgetState {
    let mut state = WidgetState::default();
    let seconds = settings.history_seconds.max(1) as u64;
    let step = settings.update_interval.max(1) as u64;
    for ago in (0..=seconds / step).rev() {
        let time = end - Duration::from_secs(ago * step);
        // Two waves that don't fit together look like real work.
        let at = (seconds - ago * step) as f64;
        let wave = |slow: f64, fast: f64| (at / slow).sin() * 0.6 + (at / fast).sin() * 0.4;
        let cpu = 38.0 + 24.0 * wave(9.0, 2.3);
        let gpu = 57.0 + 21.0 * wave(13.0, 3.1);
        let memory = |percent: f64, total_gib: f64| Memory {
            percent,
            used_gib: total_gib * percent / 100.0,
            total_gib,
        };
        let mut snapshot = Snapshot {
            cpu: Some(cpu),
            gpu: Some(gpu),
            ram: Some(memory(47.0, 32.0)),
            vram: Some(memory(28.0, 8.0)),
            network: Some(Network {
                down: 2.4e6 * (1.2 + wave(5.0, 1.7)),
                up: 0.3e6 * (1.2 + wave(4.0, 1.9)),
            }),
            cpu_temp: Some(61.0),
            gpu_temp: Some(56.0),
            ..Snapshot::empty(time)
        };
        for slot in settings.wanted() {
            snapshot
                .more
                .insert(slot.clone(), Ok(example_value(&slot, wave(7.0, 2.1))));
        }
        state.push(snapshot, settings);
    }
    state
}

/// `wave` goes from -1 to 1.
fn example_value(slot: &Slot, wave: f64) -> Value {
    let mut value = Value::number(match slot.reading.kind() {
        Kind::Percent => 45.0 + 25.0 * wave,
        Kind::Temperature => 52.0,
        Kind::Frequency => 4200.0 + 600.0 * wave,
        Kind::Power => 48.0 + 12.0 * wave,
        Kind::Memory => 63.0,
        Kind::Size => 212.0,
        Kind::Rate => 3.2e6 * (1.2 + wave),
        Kind::Fan => 1840.0,
        Kind::Frames => 118.0 + 9.0 * wave,
        Kind::Delay => 14.0 + 3.0 * wave,
        Kind::Duration => 3.0 * 3600.0,
        Kind::Flag | Kind::Text | Kind::Other | Kind::Extra => 0.0,
    });
    match slot.reading {
        Reading::CpuCores => {
            value.parts = (0..12)
                .map(|core| (45.0 + 40.0 * (f64::from(core) * 1.7 + wave).sin()) as f32)
                .collect();
        }
        Reading::Song => value.text = "Clair de Lune".into(),
        Reading::PowerMode => value.text = tr("Balanced").into(),
        Reading::Script => value.text = "21\u{B0} \u{2600}".into(),
        Reading::TopApp | Reading::TopMemoryApp => value.text = "Photos".into(),
        _ => {}
    }
    if slot.reading.kind() == Kind::Memory {
        value.amount = Some(Memory {
            percent: value.number,
            used_gib: 644.0,
            total_gib: 1023.0,
        });
    }
    value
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
