//! Appearance: themes, text, colours, graphs, the background and motion.

use eframe::egui::*;

use barometer_core::item::{Item, Look};
use barometer_core::limits;
use barometer_core::reading::Reading;
use barometer_core::settings::*;
use barometer_core::themes::{self, Theme};

use crate::settings_window::controls::*;
use crate::settings_window::Window;

const COLOR_HELP: &str = "#RRGGBB or #AARRGGBB.";

#[derive(Default)]
pub struct State {
    /// A look from someone else, as it was typed or pasted.
    pasted: String,
    copied: bool,
}

/// The settings with a theme, and two items that show what it does.
fn sample(settings: &Settings, theme: &Theme) -> Settings {
    let mut sample = Settings {
        preferred_layout: LayoutMode::Custom,
        items: vec![
            Item::new(Reading::CpuUse, Look::Graph).with(Reading::CpuTemp),
            Item::new(Reading::Ram, Look::Bar),
        ],
        item_rows: 2,
        width_mode: WidthMode::Content,
        graph_width: 30,
        ..settings.clone()
    };
    theme.apply(&mut sample);
    sample
}

impl Window {
    pub(super) fn appearance(&mut self, ui: &mut Ui) {
        let all: Vec<&Theme> = themes::ALL.iter().collect();
        block(ui, "Themes", |ui| self.themes(ui, &all));
        heading(ui, "Seasons");
        let following = self.settings.follow_seasons;
        card(ui, |ui| {
            toggle(
                ui,
                "Follow the seasons",
                "Changes the look by itself, such as for the holidays in December. What you \
                 change on this page comes back between them.",
                &mut self.settings.follow_seasons,
            );
        });
        if !is_searching() && !following {
            ui.add_space(4.0);
            let seasons: Vec<&Theme> = themes::seasons().collect();
            self.themes(ui, &seasons);
        }
        self.sharing(ui);
        let floating = self.settings.floating;
        let s = &mut self.settings;
        text_settings(ui, s, &self.lists.fonts);
        colors(ui, s);
        shapes(ui, s, floating);
    }

    fn themes(&mut self, ui: &mut Ui, themes: &[&Theme]) {
        const NARROWEST: f32 = 180.0;
        let choices: Vec<(&'static str, Settings)> = themes
            .iter()
            .map(|theme| (theme.name, sample(&self.settings, theme)))
            .collect();
        let chosen = themes
            .iter()
            .position(|theme| theme.is_used(&self.settings));
        let theme = self.preview.theme();
        let clicked = self.gallery.choose(ui, NARROWEST, &choices, chosen, theme);
        if let Some(index) = clicked {
            themes[index].apply(&mut self.settings);
            forget_drafts(ui.ctx());
        }
    }

    /// Looks can be passed on as a line of text.
    fn sharing(&mut self, ui: &mut Ui) {
        let state = &mut self.pages.appearance;
        heading(ui, "Sharing");
        card(ui, |ui| {
            let details = if state.copied {
                "Copied. Paste it in a message."
            } else {
                "A line of text with everything on this page, for a friend or another PC."
            };
            if button(ui, "Share this look", details, "Copy") {
                ui.ctx().copy_text(themes::share(&self.settings));
                state.copied = true;
            }
            let wrong = !state.pasted.trim().is_empty();
            let details = if wrong {
                "This isn't a look. It starts with barometer-look: and has no gaps."
            } else {
                "Paste its line of text here. It changes only this page."
            };
            text(
                ui,
                "Use a look from someone else",
                details,
                &mut state.pasted,
                "barometer-look:",
            );
        });
        if themes::receive(&mut self.settings, &state.pasted) {
            state.pasted.clear();
            forget_drafts(ui.ctx());
        }
    }
}

fn text_settings(ui: &mut Ui, s: &mut Settings, fonts: &[String]) {
    heading(ui, "Text");
    card(ui, |ui| {
        pick(
            ui,
            "Font family",
            "The default is tuned for the taskbar.",
            &mut s.font_family,
            fonts,
            None,
        );
        number(
            ui,
            "Font size",
            "From 9 to 24 pixels. Large text needs one row to fit.",
            &mut s.font_size,
            limits::FONT_SIZE,
            "",
        );
        choice(
            ui,
            "Labels",
            "What stands in front of the numbers.",
            &mut s.labels,
            &[
                (Labels::Names, "Names, such as CPU"),
                (Labels::Icons, "Icons"),
                (Labels::Nothing, "Nothing"),
            ],
        );
        toggle(ui, "Bold text", "Easier to read.", &mut s.bold_text);
        toggle(
            ui,
            "Outline",
            "A thin dark or light edge around the text, for see-through taskbars.",
            &mut s.text_outline,
        );
        slider(
            ui,
            "Text opacity",
            "Labels are slightly dimmer on purpose.",
            &mut s.text_opacity,
            limits::TEXT_OPACITY,
            "%",
        );
    });
}

fn colors(ui: &mut Ui, s: &mut Settings) {
    heading(ui, "Colors");
    card(ui, |ui| {
        toggle(
            ui,
            "Match the taskbar's colors",
            "Follows light, dark and high-contrast mode. Turn off to choose your own.",
            &mut s.adaptive_colors,
        );
        if !s.adaptive_colors {
            color(
                ui,
                "Text color",
                "#RRGGBB or #AARRGGBB. Empty uses the taskbar's color.",
                &mut s.text_color,
                Some("System color"),
            );
            if !s.color_blind {
                if s.color_by == ColorBy::Fixed {
                    color(
                        ui,
                        "Graph and bar color",
                        COLOR_HELP,
                        &mut s.graph_color,
                        None,
                    );
                }
                color(ui, "Warning color", COLOR_HELP, &mut s.warning_color, None);
                color(
                    ui,
                    "Critical color",
                    COLOR_HELP,
                    &mut s.critical_color,
                    None,
                );
            }
        }
        choice(
            ui,
            "Color of graphs, bars, rings and dials",
            "By heat, they go from blue to red as the number rises.",
            &mut s.color_by,
            &[
                (ColorBy::Fixed, "Always the same"),
                (ColorBy::Accent, "Windows' accent color"),
                (ColorBy::Heat, "By heat"),
            ],
        );
        toggle(
            ui,
            "Easy to tell apart",
            "Colors that people with color blindness can tell apart.",
            &mut s.color_blind,
        );
        toggle(
            ui,
            "Marks for high numbers",
            "Also underlines warnings and frames critical numbers, so it isn't only the color.",
            &mut s.alert_marks,
        );
    });
}

fn shapes(ui: &mut Ui, s: &mut Settings, floating: bool) {
    heading(ui, "Graphs");
    card(ui, |ui| {
        choice(
            ui,
            "Graph style",
            "",
            &mut s.graph_style,
            &[
                (GraphStyle::Line, "Line"),
                (GraphStyle::Area, "Filled"),
                (GraphStyle::Columns, "Columns"),
            ],
        );
        toggle(
            ui,
            "Smooth graphs",
            "They glide instead of jumping. Needs a little more of the processor.",
            &mut s.smooth_graphs,
        );
    });

    heading(ui, "Background");
    let mut backgrounds = vec![
        (Background::Nothing, "Nothing"),
        (Background::Card, "Rounded card"),
    ];
    // On the taskbar, there is nothing behind it that could be blurred.
    if floating || s.background == Background::Blur {
        backgrounds.push((Background::Blur, "Blur what is behind it"));
    }
    card(ui, |ui| {
        choice(
            ui,
            "Background",
            "Behind the whole widget.",
            &mut s.background,
            &backgrounds,
        );
        if s.background != Background::Nothing {
            color(
                ui,
                "Background color",
                "#RRGGBB or #AARRGGBB. Empty suits the taskbar.",
                &mut s.background_color,
                Some("Light or dark"),
            );
            slider(
                ui,
                "Background opacity",
                "At 0 it can't be seen.",
                &mut s.background_opacity,
                limits::TEXT_OPACITY,
                "%",
            );
        }
        toggle(
            ui,
            "Border",
            "A thin line around the widget.",
            &mut s.border,
        );
        if s.border || s.background != Background::Nothing {
            slider(
                ui,
                "Rounded corners",
                "0 makes them square.",
                &mut s.corner_radius,
                limits::CORNER_RADIUS,
                "",
            );
        }
        toggle(ui, "Lines between the columns", "", &mut s.dividers);
    });

    heading(ui, "Motion");
    card(ui, |ui| {
        toggle(
            ui,
            "Fade in and out",
            "When the widget appears, hides or changes its view.",
            &mut s.fade,
        );
        toggle(
            ui,
            "Pulse when critical",
            "Critical numbers slowly brighten and dim until they are fine again.",
            &mut s.pulse,
        );
    });
}
