//! Turns samples into the exact text, colours and lines to draw.

use std::time::Instant;

use crate::alert::AlertLevel;
use crate::color::{Color, Palette};
use crate::format;
use crate::history::{History, Run};
use crate::layout::{CapacityBudgets, Layout, Rect, CPU, GPU, RAM, VRAM};
use crate::metrics::{Memory, Snapshot};
use crate::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Start,
    End,
    Center,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub rect: Rect,
    pub text: String,
    /// Labels are bold.
    pub label: bool,
    pub align: Align,
    pub color: Color,
    pub opacity: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub rect: Rect,
    pub color: Color,
    pub opacity: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Graph {
    pub rect: Rect,
    /// In logical pixels from the top left of `rect`.
    pub runs: Vec<Run>,
    pub color: Color,
    pub opacity: f64,
}

/// Everything the widget shows, positioned within its layout.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub bars: Vec<Bar>,
    pub graphs: Vec<Graph>,
    pub texts: Vec<Text>,
}

#[derive(Default)]
pub struct WidgetState {
    latest: Option<Snapshot>,
    cpu_history: History,
    gpu_history: History,
    cpu_alert: AlertLevel,
    gpu_alert: AlertLevel,
    ram_alert: AlertLevel,
    vram_alert: AlertLevel,
    budgets: CapacityBudgets,
}

impl WidgetState {
    /// Adds a sample. Returns true when the capacity columns need re-measuring.
    pub fn push(&mut self, snapshot: Snapshot, settings: &Settings) -> bool {
        let time = snapshot.captured_at;
        self.cpu_history
            .push(time, snapshot.cpu, settings.history_seconds);
        self.gpu_history
            .push(time, snapshot.gpu, settings.history_seconds);
        self.update_alerts(Some(&snapshot), settings);
        let mut changed = false;
        for (memory, vram) in [(snapshot.ram, false), (snapshot.vram, true)] {
            let Some(memory) = memory.filter(|m| m.total_gib.is_finite() && m.total_gib > 0.0)
            else {
                continue;
            };
            let text = format::capacity(
                Some(Memory {
                    used_gib: memory.used_gib.max(memory.total_gib),
                    ..memory
                }),
                vram,
            );
            let budget = if vram {
                &mut self.budgets.vram
            } else {
                &mut self.budgets.ram
            };
            if *budget != text {
                *budget = text;
                changed = true;
            }
        }
        self.latest = Some(snapshot);
        changed
    }

    /// Clears old readings if collection has stopped.
    pub fn expire(&mut self, settings: &Settings, now: Instant) {
        let fresh = self
            .latest
            .as_ref()
            .is_some_and(|s| s.is_fresh(settings.update_interval, now));
        if !fresh {
            self.latest = None;
            self.update_alerts(None, settings);
        }
        self.cpu_history.prune(now, settings.history_seconds);
        self.gpu_history.prune(now, settings.history_seconds);
    }

    /// Call when the interval or graph length changes: old samples don't fit.
    pub fn clear_history(&mut self) {
        self.cpu_history.clear();
        self.gpu_history.clear();
    }

    /// The readings on display, unless they expired.
    pub fn latest(&self) -> Option<&Snapshot> {
        self.latest.as_ref()
    }

    pub fn budgets(&self) -> &CapacityBudgets {
        &self.budgets
    }

    fn update_alerts(&mut self, snapshot: Option<&Snapshot>, s: &Settings) {
        let cpu = snapshot.and_then(|x| x.cpu_temp);
        let gpu = snapshot.and_then(|x| x.gpu_temp);
        let ram = snapshot.and_then(|x| x.ram).map(|m| m.percent);
        let vram = snapshot.and_then(|x| x.vram).map(|m| m.percent);
        self.cpu_alert = self.cpu_alert.next(cpu, s.cpu_alert());
        self.gpu_alert = self.gpu_alert.next(gpu, s.gpu_alert());
        self.ram_alert = self.ram_alert.next(ram, s.memory_alert());
        self.vram_alert = self.vram_alert.next(vram, s.memory_alert());
    }

    pub fn scene(
        &self,
        layout: &Layout,
        settings: &Settings,
        palette: &Palette,
        now: Instant,
    ) -> Scene {
        let latest = self.latest.as_ref();
        let ram = latest.and_then(|s| s.ram);
        let vram = latest.and_then(|s| s.vram);
        let alert_or = |level: AlertLevel, normal: Color| match level {
            AlertLevel::Normal => normal,
            AlertLevel::Warning => palette.warning,
            AlertLevel::Critical => palette.critical,
        };

        let mut texts = Vec::with_capacity(16);
        let mut add = |rect: Rect, text: String, label: bool, level: AlertLevel| {
            if rect.width > 0.0 {
                texts.push(Text {
                    rect,
                    text,
                    label,
                    align: match (layout.centered, label) {
                        (true, _) => Align::Center,
                        (false, true) => Align::Start,
                        (false, false) => Align::End,
                    },
                    color: alert_or(level, palette.text),
                    opacity: if label {
                        palette.opacity.label
                    } else {
                        palette.opacity.value
                    },
                });
            }
        };
        let normal = AlertLevel::Normal;
        let capacity = |memory, vram| {
            if layout.short_capacity {
                format::used(memory)
            } else {
                format::capacity(memory, vram)
            }
        };
        let rows = [
            (
                CPU,
                "CPU",
                format::percent(latest.and_then(|s| s.cpu)),
                normal,
                format::temperature(latest.and_then(|s| s.cpu_temp)),
                self.cpu_alert,
            ),
            (
                GPU,
                "GPU",
                format::percent(latest.and_then(|s| s.gpu)),
                normal,
                format::temperature(latest.and_then(|s| s.gpu_temp)),
                self.gpu_alert,
            ),
            (
                RAM,
                "RAM",
                format::percent(ram.map(|m| m.percent)),
                self.ram_alert,
                capacity(ram, false),
                normal,
            ),
            (
                VRAM,
                "VRAM",
                format::percent(vram.map(|m| m.percent)),
                self.vram_alert,
                capacity(vram, true),
                normal,
            ),
        ];
        for (first, label, percent, percent_alert, detail, detail_alert) in rows {
            add(layout.cells[first], label.into(), true, normal);
            add(layout.cells[first + 1], percent, false, percent_alert);
            add(layout.cells[first + 2], detail, false, detail_alert);
        }
        if let Some(cells) = layout.net_cells {
            let network = latest.and_then(|s| s.network);
            let bits = settings.network_bits();
            let rate = |value| format::network_rate(value, bits, layout.short_rates);
            add(cells[0], "\u{2193}".into(), true, normal);
            add(cells[1], rate(network.map(|n| n.down)), false, normal);
            add(cells[2], "\u{2191}".into(), true, normal);
            add(cells[3], rate(network.map(|n| n.up)), false, normal);
        }

        let mut bars = Vec::with_capacity(4);
        let memory = [(ram, self.ram_alert), (vram, self.vram_alert)];
        for (rect, (memory, level)) in layout.bars.into_iter().zip(memory) {
            let Some(rect) = rect else { continue };
            bars.push(Bar {
                rect,
                color: palette.graph,
                opacity: palette.opacity.track,
            });
            let share = memory.map_or(0.0, |m| m.percent.clamp(0.0, 100.0) / 100.0);
            if share > 0.0 {
                bars.push(Bar {
                    rect: Rect {
                        width: rect.width * share,
                        ..rect
                    },
                    color: alert_or(level, palette.graph),
                    opacity: palette.opacity.fill,
                });
            }
        }

        let mut graphs = Vec::with_capacity(2);
        for (rect, history) in layout
            .graphs
            .into_iter()
            .zip([&self.cpu_history, &self.gpu_history])
        {
            let Some(rect) = rect else { continue };
            graphs.push(Graph {
                rect,
                runs: history.runs(
                    settings.history_seconds,
                    settings.update_interval,
                    rect.width / layout.scale,
                    rect.height / layout.scale,
                    now,
                ),
                color: palette.graph,
                opacity: palette.opacity.graph,
            });
        }
        Scene {
            bars,
            graphs,
            texts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Theme;
    use crate::layout::tests::font;
    use std::time::Duration;

    fn sample(at: Instant) -> Snapshot {
        Snapshot {
            cpu: Some(9.0),
            gpu: Some(0.0),
            ram: Some(Memory {
                percent: 43.0,
                used_gib: 10.2,
                total_gib: 23.65,
            }),
            vram: Some(Memory {
                percent: 0.0,
                used_gib: 0.0,
                total_gib: 7.7,
            }),
            gpu_temp: Some(41.0),
            ..Snapshot::empty(at)
        }
    }

    fn render(state: &WidgetState, settings: &Settings, now: Instant) -> Scene {
        let theme = Theme {
            light: false,
            high_contrast: None,
        };
        let layout = Layout::fixed(settings, &font(settings));
        state.scene(&layout, settings, &Palette::resolve(settings, theme), now)
    }

    fn words(scene: &Scene) -> Vec<&str> {
        scene.texts.iter().map(|t| t.text.as_str()).collect()
    }

    #[test]
    fn reproduces_the_original_widget() {
        // The readings in the screenshot this project started from.
        let settings = Settings::default();
        let now = Instant::now();
        let mut state = WidgetState::default();
        state.push(sample(now), &settings);
        let scene = render(&state, &settings, now);
        assert_eq!(
            words(&scene),
            [
                "CPU", "9%", "--°C", "GPU", "0%", "41°C", "RAM", "43%", "10.2/24G", "VRAM", "0%",
                "0.0/7.7G"
            ]
        );
        // Two tracks, and one fill because VRAM is at zero.
        assert_eq!(scene.bars.len(), 3);
        assert!((scene.bars[1].rect.width / scene.bars[0].rect.width - 0.43).abs() < 1e-9);
    }

    #[test]
    fn alerts_colour_only_the_affected_reading() {
        let settings = Settings::default();
        let now = Instant::now();
        let mut state = WidgetState::default();
        let mut hot = sample(now);
        hot.cpu_temp = Some(90.0);
        hot.ram = hot.ram.map(|m| Memory { percent: 85.0, ..m });
        state.push(hot, &settings);
        let scene = render(&state, &settings, now);
        let color = |text: &str| scene.texts.iter().find(|t| t.text == text).unwrap().color;
        assert_eq!(color("90°C"), crate::color::DEFAULT_CRITICAL);
        assert_eq!(color("85%"), crate::color::DEFAULT_WARNING);
        assert_eq!(color("41°C"), Color::rgb(255, 255, 255));
        assert_eq!(scene.bars[1].color, crate::color::DEFAULT_WARNING);
        assert_eq!(scene.bars[0].color, crate::color::DEFAULT_GRAPH);
    }

    #[test]
    fn stopped_collection_shows_placeholders() {
        let settings = Settings::default();
        let start = Instant::now();
        let mut state = WidgetState::default();
        state.push(sample(start), &settings);
        state.expire(&settings, start + Duration::from_secs(4));
        assert!(words(&render(&state, &settings, start)).contains(&"9%"));
        let later = start + Duration::from_secs(6);
        state.expire(&settings, later);
        let scene = render(&state, &settings, later);
        assert!(words(&scene).contains(&"--/--G"));
        assert!(!words(&scene).contains(&"9%"));
    }

    #[test]
    fn capacity_budget_changes_once() {
        let settings = Settings::default();
        let mut state = WidgetState::default();
        assert!(state.push(sample(Instant::now()), &settings));
        assert_eq!(state.budgets().ram, "23.7/24G");
        assert_eq!(state.budgets().vram, "7.7/7.7G");
        assert!(!state.push(sample(Instant::now()), &settings));
    }

    #[test]
    fn narrow_columns_use_short_texts() {
        let settings = Settings {
            show_network: true,
            ..Settings::default()
        };
        let now = Instant::now();
        let mut state = WidgetState::default();
        state.push(sample(now), &settings);
        let palette = Palette::resolve(
            &settings,
            Theme {
                light: false,
                high_contrast: None,
            },
        );
        let mode = crate::settings::LayoutMode::Full;
        let words_at = |thickness| {
            let layout = Layout::column(&settings, &font(&settings), mode, thickness).unwrap();
            let scene = state.scene(&layout, &settings, &palette, now);
            assert_eq!(scene.graphs.len(), 2);
            let texts = scene.texts.iter().map(|t| t.text.clone());
            (texts.collect::<Vec<_>>(), scene.texts[0].align)
        };
        let (narrow, align) = words_at(48.0);
        assert!(align == Align::Center && narrow.contains(&"10.2G".into()));
        let (wide, align) = words_at(156.0);
        assert!(align == Align::Start && wide.contains(&"10.2/24G".into()));
        assert_eq!(narrow.len(), wide.len());
    }

    #[test]
    fn hidden_temperatures_are_not_drawn() {
        let settings = Settings {
            temperature_source: crate::settings::TemperatureSource::Disabled,
            ..Settings::default()
        };
        let scene = render(&WidgetState::default(), &settings, Instant::now());
        assert!(!words(&scene).iter().any(|t| t.contains("°C")));
    }
}
