//! Colour parsing and the light, dark and high-contrast palettes.

use crate::settings::{ColorBy, Settings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub a: u8,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { a: 0xFF, r, g, b }
    }

    /// Accepts `#RRGGBB` or `#AARRGGBB`; the `#` is optional.
    pub fn parse(value: &str) -> Option<Self> {
        let hex = value.strip_prefix('#').unwrap_or(value);
        if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let parsed = u32::from_str_radix(hex, 16).ok()?;
        Some(Self {
            a: if hex.len() == 8 {
                (parsed >> 24) as u8
            } else {
                0xFF
            },
            r: (parsed >> 16) as u8,
            g: (parsed >> 8) as u8,
            b: parsed as u8,
        })
    }

    /// The form that `parse` reads, without transparency when there is none.
    pub fn to_hex(self) -> String {
        let Self { a, r, g, b } = self;
        if a == 0xFF {
            format!("#{r:02X}{g:02X}{b:02X}")
        } else {
            format!("#{a:02X}{r:02X}{g:02X}{b:02X}")
        }
    }

    /// Whether dark shows up better on it than white.
    pub fn is_light(self) -> bool {
        let part = |value: u8, weight: f64| f64::from(value) * weight;
        part(self.r, 0.299) + part(self.g, 0.587) + part(self.b, 0.114) > 140.0
    }

    /// A colour between this one and another. `share` goes from 0 to 1.
    pub fn mix(self, other: Self, share: f64) -> Self {
        let between = |from: u8, to: u8| {
            let (from, to) = (f64::from(from), f64::from(to));
            (from + (to - from) * share.clamp(0.0, 1.0)).round() as u8
        };
        Self {
            a: between(self.a, other.a),
            r: between(self.r, other.r),
            g: between(self.g, other.g),
            b: between(self.b, other.b),
        }
    }
}

pub const DEFAULT_GRAPH: Color = Color::rgb(0x78, 0xA8, 0xFF);
pub const DEFAULT_WARNING: Color = Color::rgb(0xFF, 0xB9, 0x00);
pub const DEFAULT_CRITICAL: Color = Color::rgb(0xFF, 0x6B, 0x6B);
const LIGHT_GRAPH: Color = Color::rgb(0x00, 0x5F, 0xB8);
const LIGHT_WARNING: Color = Color::rgb(0x8A, 0x4B, 0x00);
const LIGHT_CRITICAL: Color = Color::rgb(0xC4, 0x2B, 0x1C);
/// For people who can't tell red and green apart: blue, yellow and orange, which
/// also differ in brightness.
const SAFE: [Color; 3] = [
    Color::rgb(0x56, 0xB4, 0xE9),
    Color::rgb(0xF0, 0xE4, 0x42),
    Color::rgb(0xFF, 0x7A, 0x2F),
];
const LIGHT_SAFE: [Color; 3] = [
    Color::rgb(0x00, 0x72, 0xB2),
    Color::rgb(0x7A, 0x63, 0x00),
    Color::rgb(0xC2, 0x47, 0x00),
];
/// From cool to hot.
type Heat = [Color; 5];
const HEAT: Heat = [
    Color::rgb(0x5A, 0xB8, 0xF5),
    Color::rgb(0x4C, 0xC9, 0xA0),
    Color::rgb(0xC6, 0xD8, 0x4F),
    Color::rgb(0xFF, 0xB0, 0x20),
    Color::rgb(0xFF, 0x5A, 0x52),
];
const LIGHT_HEAT: Heat = [
    Color::rgb(0x00, 0x67, 0xB8),
    Color::rgb(0x00, 0x79, 0x6B),
    Color::rgb(0x6B, 0x7A, 0x00),
    Color::rgb(0xB3, 0x59, 0x00),
    Color::rgb(0xC4, 0x2B, 0x1C),
];
const SAFE_HEAT: Heat = [
    Color::rgb(0x4A, 0x90, 0xD9),
    Color::rgb(0x7F, 0x9F, 0xC0),
    Color::rgb(0xB8, 0xB0, 0x86),
    Color::rgb(0xE5, 0xCB, 0x4B),
    Color::rgb(0xFF, 0xF0, 0x3D),
];
const LIGHT_SAFE_HEAT: Heat = [
    Color::rgb(0x5B, 0x9B, 0xD5),
    Color::rgb(0x3F, 0x7C, 0xB8),
    Color::rgb(0x2A, 0x5D, 0x94),
    Color::rgb(0x7A, 0x4B, 0x1E),
    Color::rgb(0xB3, 0x3C, 0x00),
];
/// The taskbar's own text colours.
const DARK_TEXT: Color = Color::rgb(0xFF, 0xFF, 0xFF);
const LIGHT_TEXT: Color = Color {
    a: 0xE4,
    r: 0,
    g: 0,
    b: 0,
};

/// Windows high-contrast colours, when that mode is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HighContrast {
    pub window_text: Color,
    pub hotlight: Color,
    pub highlight: Color,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Theme {
    pub light: bool,
    pub high_contrast: Option<HighContrast>,
    /// Windows' accent colour, in the shade for this theme.
    pub accent: Option<Color>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub text: Color,
    pub graph: Color,
    pub warning: Color,
    pub critical: Color,
    /// Behind the whole widget, when it has a background.
    pub card: Color,
    pub opacity: Opacity,
    heat: Option<Heat>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opacity {
    pub label: f64,
    pub value: f64,
    pub graph: f64,
    pub track: f64,
    pub fill: f64,
}

impl Palette {
    pub fn resolve(settings: &Settings, theme: Theme) -> Self {
        // Without a manual colour, text follows the taskbar.
        let system_text = match (theme.high_contrast, theme.light) {
            (Some(contrast), _) => contrast.window_text,
            (None, true) => LIGHT_TEXT,
            (None, false) => DARK_TEXT,
        };
        let contrast = theme.high_contrast.filter(|_| settings.adaptive_colors);
        let opacity = Opacity::resolve(contrast.is_some(), settings.text_opacity);
        let card = Color::parse(&settings.background_color).unwrap_or(if theme.light {
            Color::rgb(0xFF, 0xFF, 0xFF)
        } else {
            Color::rgb(0x10, 0x10, 0x12)
        });
        if let Some(colors) = contrast {
            return Self {
                text: system_text,
                graph: colors.window_text,
                warning: colors.hotlight,
                critical: colors.highlight,
                card,
                opacity,
                heat: None,
            };
        }
        let mut palette = if settings.adaptive_colors {
            let (graph, warning, critical) = if theme.light {
                (LIGHT_GRAPH, LIGHT_WARNING, LIGHT_CRITICAL)
            } else {
                (DEFAULT_GRAPH, DEFAULT_WARNING, DEFAULT_CRITICAL)
            };
            Self {
                text: system_text,
                graph,
                warning,
                critical,
                card,
                opacity,
                heat: None,
            }
        } else {
            Self {
                text: Color::parse(&settings.text_color).unwrap_or(system_text),
                graph: Color::parse(&settings.graph_color).unwrap_or(DEFAULT_GRAPH),
                warning: Color::parse(&settings.warning_color).unwrap_or(DEFAULT_WARNING),
                critical: Color::parse(&settings.critical_color).unwrap_or(DEFAULT_CRITICAL),
                card,
                opacity,
                heat: None,
            }
        };
        if settings.color_blind {
            let safe = if theme.light { LIGHT_SAFE } else { SAFE };
            [palette.graph, palette.warning, palette.critical] = safe;
        }
        match settings.color_by {
            ColorBy::Fixed => {}
            ColorBy::Accent => palette.graph = theme.accent.unwrap_or(palette.graph),
            ColorBy::Heat => {
                palette.heat = Some(match (settings.color_blind, theme.light) {
                    (false, false) => HEAT,
                    (false, true) => LIGHT_HEAT,
                    (true, false) => SAFE_HEAT,
                    (true, true) => LIGHT_SAFE_HEAT,
                });
            }
        }
        palette
    }

    /// The colour of a graph, bar, ring or dial. `share` is how high the value
    /// is, from 0 to 1.
    pub fn graph_at(&self, share: f64) -> Color {
        let Some(heat) = &self.heat else {
            return self.graph;
        };
        let place = share.clamp(0.0, 1.0) * (heat.len() - 1) as f64;
        let index = (place as usize).min(heat.len() - 2);
        heat[index].mix(heat[index + 1], place - index as f64)
    }
}

impl Opacity {
    fn resolve(high_contrast: bool, text_percent: i32) -> Self {
        if high_contrast {
            return Self {
                label: 1.0,
                value: 1.0,
                graph: 1.0,
                track: 0.45,
                fill: 1.0,
            };
        }
        let text = f64::from(text_percent) / 100.0;
        Self {
            label: text * 0.62,
            value: text,
            graph: 0.78,
            track: 0.18,
            fill: 0.76,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_colors_it_can_read() {
        for hex in ["#0A1B2C", "#800A1B2C", "#00FFFFFF"] {
            assert_eq!(Color::parse(hex).unwrap().to_hex(), hex);
        }
    }

    const DARK: Theme = Theme {
        light: false,
        high_contrast: None,
        accent: None,
    };

    #[test]
    fn parses_both_hex_forms_and_rejects_the_rest() {
        assert_eq!(Color::parse("#78A8FF"), Some(DEFAULT_GRAPH));
        assert_eq!(Color::parse("78a8ff"), Some(DEFAULT_GRAPH));
        assert_eq!(
            Color::parse("#80FF6B6B"),
            Some(Color {
                a: 0x80,
                ..DEFAULT_CRITICAL
            })
        );
        for bad in ["", "#", "#FFF", "#GG0000", "#+12345", "##123456", "#é12345"] {
            assert_eq!(Color::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn adaptive_colours_ignore_manual_ones() {
        let settings = Settings {
            graph_color: "#010203".into(),
            text_color: "#040506".into(),
            ..Settings::default()
        };
        let palette = Palette::resolve(&settings, DARK);
        assert_eq!(palette.graph, DEFAULT_GRAPH);
        assert_eq!(palette.text, DARK_TEXT);

        let light = Theme {
            light: true,
            ..DARK
        };
        assert_eq!(Palette::resolve(&settings, light).graph, LIGHT_GRAPH);

        let manual = Settings {
            adaptive_colors: false,
            ..settings
        };
        let palette = Palette::resolve(&manual, light);
        assert_eq!(palette.graph, Color::rgb(1, 2, 3));
        assert_eq!(palette.text, Color::rgb(4, 5, 6));
    }

    #[test]
    fn high_contrast_uses_system_colours_only_when_adaptive() {
        let contrast = HighContrast {
            window_text: Color::rgb(1, 1, 1),
            hotlight: Color::rgb(2, 2, 2),
            highlight: Color::rgb(3, 3, 3),
        };
        let theme = Theme {
            high_contrast: Some(contrast),
            ..DARK
        };
        let palette = Palette::resolve(&Settings::default(), theme);
        assert_eq!(palette.warning, contrast.hotlight);
        assert_eq!(palette.critical, contrast.highlight);
        assert_eq!(palette.opacity.label, 1.0);

        let manual = Settings {
            adaptive_colors: false,
            ..Settings::default()
        };
        let palette = Palette::resolve(&manual, theme);
        assert_eq!(palette.graph, DEFAULT_GRAPH);
        assert_eq!(palette.opacity.graph, 0.78);
    }

    #[test]
    fn colours_can_follow_windows_or_the_value() {
        let accent = Color::rgb(1, 2, 3);
        let theme = Theme {
            accent: Some(accent),
            ..DARK
        };
        let by = |color_by| Settings {
            color_by,
            ..Settings::default()
        };
        assert_eq!(
            Palette::resolve(&by(ColorBy::Fixed), theme).graph,
            DEFAULT_GRAPH
        );
        assert_eq!(Palette::resolve(&by(ColorBy::Accent), theme).graph, accent);
        assert_eq!(
            Palette::resolve(&by(ColorBy::Accent), DARK).graph,
            DEFAULT_GRAPH
        );

        let heat = Palette::resolve(&by(ColorBy::Heat), theme);
        assert_eq!(heat.graph_at(0.0), HEAT[0]);
        assert_eq!(heat.graph_at(0.5), HEAT[2]);
        assert_eq!(heat.graph_at(7.0), HEAT[4]);
        assert_eq!(heat.graph_at(0.125), HEAT[0].mix(HEAT[1], 0.5));
        let plain = Palette::resolve(&Settings::default(), theme);
        assert_eq!(plain.graph_at(1.0), plain.graph);
    }

    /// Relative luminance as in the web's accessibility guidelines.
    fn luminance(color: Color) -> f64 {
        let part = |value: u8| {
            let value = f64::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(color.r) + 0.7152 * part(color.g) + 0.0722 * part(color.b)
    }

    #[test]
    fn colours_stand_out_from_the_taskbar() {
        let ratio = |a: Color, b: Color| {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        let (dark, light) = (Color::rgb(0x20, 0x20, 0x20), Color::rgb(0xF3, 0xF3, 0xF3));
        for color in SAFE.iter().chain(&HEAT).chain(&SAFE_HEAT) {
            assert!(ratio(*color, dark) >= 4.0, "{}", color.to_hex());
        }
        for color in LIGHT_SAFE.iter().chain(&LIGHT_HEAT) {
            assert!(ratio(*color, light) >= 4.0, "{}", color.to_hex());
        }
        // The safe ones also differ in brightness from each other.
        for set in [SAFE, LIGHT_SAFE] {
            assert!(ratio(set[1], set[2]) >= 1.15);
        }
    }

    #[test]
    fn labels_are_dimmer_than_values() {
        let opacity = Palette::resolve(&Settings::default(), DARK).opacity;
        assert!((opacity.value - 0.96).abs() < 1e-9);
        assert!((opacity.label - 0.5952).abs() < 1e-9);
    }
}
