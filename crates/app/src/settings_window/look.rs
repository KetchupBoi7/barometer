//! Fonts and colours that match Windows 11's own Settings app, also in high
//! contrast and with larger text.

use std::path::Path;
use std::sync::Arc;

use eframe::egui::epaint::text::VariationCoords;
use eframe::egui::{
    style::HandleShape, vec2, Color32, Context, CornerRadius, FontData, FontDefinitions,
    FontFamily, FontId, FontTweak, Shadow, Stroke, Style, TextStyle, Theme,
};

use barometer_core::color::Color;
use windows::Win32::Graphics::Gdi::{
    GetSysColor, COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW,
    COLOR_WINDOWTEXT, SYS_COLOR_INDEX,
};

use crate::registry::Key;
use crate::taskbar;

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// Returns false if Windows' own fonts could not be read.
pub fn apply(ctx: &Context) -> bool {
    let Some(fonts) = fonts() else { return false };
    ctx.set_fonts(fonts);
    ctx.set_zoom_factor(text_scale());
    refresh(ctx);
    true
}

/// Takes over Windows' colours again, which can change while this is open.
pub fn refresh(ctx: &Context) {
    let accent = accent();
    if taskbar::theme().high_contrast.is_some() {
        let (colors, accent) = Colors::of_high_contrast();
        for theme in [Theme::Dark, Theme::Light] {
            ctx.style_mut_of(theme, |style| restyle(style, &colors, accent));
        }
        return;
    }
    ctx.style_mut_of(Theme::Dark, |style| restyle(style, &DARK, accent.0));
    ctx.style_mut_of(Theme::Light, |style| restyle(style, &LIGHT, accent.1));
}

/// "Text size" in Windows' accessibility settings. All of the window grows with
/// it, so that nothing is cut off.
fn text_scale() -> f32 {
    let percent = Key::user("Software\\Microsoft\\Accessibility")
        .and_then(|key| key.number("TextScaleFactor"))
        .unwrap_or(100);
    percent.clamp(100, 225) as f32 / 100.0
}

fn fonts() -> Option<FontDefinitions> {
    let folder = std::env::var_os("WINDIR")?;
    let folder = Path::new(&folder).join("Fonts");
    let read = |name: &str| -> Option<&'static [u8]> {
        // Kept for as long as the window is open, and shared between weights.
        Some(Box::leak(
            std::fs::read(folder.join(name)).ok()?.into_boxed_slice(),
        ))
    };
    let plain = read("segoeui.ttf")?;
    let bold = read("seguisb.ttf").unwrap_or(plain);
    let icons = read("SegoeIcons.ttf")
        .or_else(|| read("segmdl2.ttf"))
        .unwrap_or(plain);
    let variable = read("SegUIVar.ttf");

    let mut fonts = FontDefinitions::empty();
    let mut add = |name: &str, data: &'static [u8], weight: Option<f32>| {
        let mut data = FontData::from_static(data);
        if let Some(weight) = weight {
            data = data.tweak(FontTweak {
                coords: VariationCoords::new([(b"wght", weight), (b"opsz", 10.5)]),
                ..Default::default()
            });
        }
        fonts.font_data.insert(name.into(), Arc::new(data));
    };
    add("plain", plain, None);
    add("bold", bold, None);
    add("icons", icons, None);
    if let Some(variable) = variable {
        add("variable", variable, Some(400.0));
        add("variable-bold", variable, Some(600.0));
    }
    let mut family = |family: FontFamily, names: &[&str]| {
        let names = names
            .iter()
            .filter(|name| variable.is_some() || !name.starts_with("variable"))
            .map(|name| (*name).to_owned())
            .collect();
        fonts.families.insert(family, names);
    };
    family(FontFamily::Proportional, &["variable", "plain", "icons"]);
    family(FontFamily::Monospace, &["variable", "plain"]);
    family(
        FontFamily::Name("semibold".into()),
        &["variable-bold", "bold", "plain"],
    );
    family(FontFamily::Name("icons".into()), &["icons", "plain"]);
    Some(fonts)
}

struct Colors {
    background: Color32,
    card: Color32,
    border: Color32,
    text: Color32,
    secondary: Color32,
    control: Color32,
    hovered: Color32,
    pressed: Color32,
    control_border: Color32,
    popup: Color32,
    on_accent: Color32,
}

impl Colors {
    fn of_high_contrast() -> (Self, Color32) {
        let color = |index: SYS_COLOR_INDEX| {
            let [red, green, blue, _] = unsafe { GetSysColor(index) }.to_le_bytes();
            Color32::from_rgb(red, green, blue)
        };
        let (window, text) = (color(COLOR_WINDOW), color(COLOR_WINDOWTEXT));
        let button = color(COLOR_BTNFACE);
        let colors = Self {
            background: window,
            card: window,
            border: text,
            text,
            secondary: text,
            control: button,
            hovered: button,
            pressed: button,
            control_border: color(COLOR_BTNTEXT),
            popup: window,
            on_accent: color(COLOR_HIGHLIGHTTEXT),
        };
        (colors, color(COLOR_HIGHLIGHT))
    }
}

const fn gray(level: u8) -> Color32 {
    Color32::from_gray(level)
}

const DARK: Colors = Colors {
    background: gray(0x20),
    card: gray(0x2B),
    border: gray(0x1D),
    text: gray(0xFF),
    secondary: gray(0xC8),
    control: gray(0x37),
    hovered: gray(0x3D),
    pressed: gray(0x32),
    control_border: gray(0x48),
    popup: gray(0x2C),
    on_accent: gray(0x00),
};

const LIGHT: Colors = Colors {
    background: gray(0xF3),
    card: gray(0xFB),
    border: gray(0xE5),
    text: gray(0x1B),
    secondary: gray(0x5E),
    control: gray(0xFF),
    hovered: gray(0xF6),
    pressed: gray(0xF0),
    control_border: gray(0xCC),
    popup: gray(0xFC),
    on_accent: gray(0xFF),
};

/// The user's accent colour, as Windows adjusts it for dark and light mode.
pub fn accent() -> (Color32, Color32) {
    let color = |color: Color| Color32::from_rgb(color.r, color.g, color.b);
    let accents = taskbar::accents().map(|(dark, light)| (color(dark), color(light)));
    accents.unwrap_or((
        Color32::from_rgb(0x60, 0xCD, 0xFF),
        Color32::from_rgb(0x00, 0x5F, 0xB8),
    ))
}

fn restyle(style: &mut Style, colors: &Colors, accent: Color32) {
    let proportional = |size| FontId::new(size, FontFamily::Proportional);
    style.text_styles = [
        (TextStyle::Small, proportional(12.0)),
        (TextStyle::Body, proportional(14.0)),
        (TextStyle::Button, proportional(14.0)),
        (TextStyle::Monospace, proportional(14.0)),
        (TextStyle::Heading, semibold(28.0)),
    ]
    .into();

    let spacing = &mut style.spacing;
    spacing.item_spacing = vec2(8.0, 4.0);
    spacing.button_padding = vec2(11.0, 5.0);
    spacing.interact_size = vec2(40.0, 32.0);
    spacing.combo_height = 320.0;
    spacing.slider_width = 150.0;
    spacing.slider_rail_height = 4.0;
    style.interaction.selectable_labels = false;

    let visuals = &mut style.visuals;
    visuals.panel_fill = colors.background;
    visuals.window_fill = colors.popup;
    visuals.window_stroke = Stroke::new(1.0, colors.border);
    visuals.faint_bg_color = colors.card;
    visuals.extreme_bg_color = colors.control;
    visuals.text_edit_bg_color = Some(colors.control);
    visuals.override_text_color = None;
    visuals.weak_text_color = Some(colors.secondary);
    visuals.selection.bg_fill = accent;
    visuals.selection.stroke = Stroke::new(1.0, colors.on_accent);
    visuals.slider_trailing_fill = true;
    visuals.handle_shape = HandleShape::Circle;
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(if visuals.dark_mode { 90 } else { 40 }),
    };
    visuals.disabled_alpha = 0.45;

    let widgets = &mut visuals.widgets;
    for (widget, fill) in [
        (&mut widgets.noninteractive, colors.card),
        (&mut widgets.inactive, colors.control),
        (&mut widgets.hovered, colors.hovered),
        (&mut widgets.active, colors.pressed),
        (&mut widgets.open, colors.pressed),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0, colors.control_border);
        widget.fg_stroke = Stroke::new(1.0, colors.text);
        widget.corner_radius = CornerRadius::same(4);
        widget.expansion = 0.0;
    }
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, colors.border);
}
