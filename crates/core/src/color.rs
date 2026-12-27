//! Colour parsing and the light, dark and high-contrast palettes.

use crate::settings::Settings;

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
}

pub const DEFAULT_GRAPH: Color = Color::rgb(0x78, 0xA8, 0xFF);
pub const DEFAULT_WARNING: Color = Color::rgb(0xFF, 0xB9, 0x00);
pub const DEFAULT_CRITICAL: Color = Color::rgb(0xFF, 0x6B, 0x6B);
const LIGHT_GRAPH: Color = Color::rgb(0x00, 0x5F, 0xB8);
const LIGHT_WARNING: Color = Color::rgb(0x8A, 0x4B, 0x00);
const LIGHT_CRITICAL: Color = Color::rgb(0xC4, 0x2B, 0x1C);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub light: bool,
    pub high_contrast: Option<HighContrast>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub text: Color,
    pub graph: Color,
    pub warning: Color,
    pub critical: Color,
    pub opacity: Opacity,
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
        if let Some(colors) = contrast {
            return Self {
                text: system_text,
                graph: colors.window_text,
                warning: colors.hotlight,
                critical: colors.highlight,
                opacity,
            };
        }
        if settings.adaptive_colors {
            let (graph, warning, critical) = if theme.light {
                (LIGHT_GRAPH, LIGHT_WARNING, LIGHT_CRITICAL)
            } else {
                (DEFAULT_GRAPH, DEFAULT_WARNING, DEFAULT_CRITICAL)
            };
            return Self {
                text: system_text,
                graph,
                warning,
                critical,
                opacity,
            };
        }
        Self {
            text: Color::parse(&settings.text_color).unwrap_or(system_text),
            graph: Color::parse(&settings.graph_color).unwrap_or(DEFAULT_GRAPH),
            warning: Color::parse(&settings.warning_color).unwrap_or(DEFAULT_WARNING),
            critical: Color::parse(&settings.critical_color).unwrap_or(DEFAULT_CRITICAL),
            opacity,
        }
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
            light: false,
            high_contrast: Some(contrast),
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
    fn labels_are_dimmer_than_values() {
        let opacity = Palette::resolve(&Settings::default(), DARK).opacity;
        assert!((opacity.value - 0.96).abs() < 1e-9);
        assert!((opacity.label - 0.5952).abs() < 1e-9);
    }
}
