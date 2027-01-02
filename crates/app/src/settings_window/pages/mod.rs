//! The navigation, and what every page has in common. Each page is a file.
//!
//! Settings that would do nothing at the moment are left out rather than shown
//! greyed out. Limits come from `barometer_core::limits`.

mod alerts;
mod app;
mod appearance;
mod content;
mod history;
mod items;
mod links;
mod mouse;
mod position;
mod profiles;
mod sensors;
mod sleep;
mod updates;
mod welcome;

use std::collections::BTreeSet;

use eframe::egui::*;

use barometer_core::config::{allowed, Scope};
use barometer_core::lang::{fill, tr};
use barometer_core::reading::Slot;
use barometer_core::settings::*;

use super::controls::{self, drop_down, focus_ring, icon_button, notice, Tone};
use super::{look, Window};
use crate::update;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Page {
    #[default]
    Content,
    Appearance,
    Position,
    Mouse,
    Sleep,
    Alerts,
    Sensors,
    Profiles,
    History,
    Links,
    Updates,
    App,
    /// Only at the first start, and when someone asks for it.
    Welcome,
}

struct About {
    page: Page,
    /// For the command line.
    name: &'static str,
    title: &'static str,
    symbol: &'static str,
    /// The settings that it can change.
    keys: &'static [&'static str],
}

const fn about(
    page: Page,
    name: &'static str,
    title: &'static str,
    symbol: &'static str,
    keys: &'static [&'static str],
) -> About {
    About {
        page,
        name,
        title,
        symbol,
        keys,
    }
}

#[cfg(test)]
pub const PAGE_COUNT: usize = PAGES.len();

const PAGES: [About; 13] = [
    about(
        Page::Content,
        "content",
        "What to show",
        "\u{ECA5}",
        CONTENT_KEYS,
    ),
    about(
        Page::Appearance,
        "appearance",
        "Appearance",
        "\u{E790}",
        LOOK_KEYS,
    ),
    about(
        Page::Position,
        "position",
        "Position",
        "\u{E7C2}",
        PLACE_KEYS,
    ),
    about(
        Page::Mouse,
        "mouse",
        "Mouse and keys",
        "\u{E962}",
        MOUSE_KEYS,
    ),
    about(
        Page::Sleep,
        "sleep",
        "Sleep and screens",
        "\u{E708}",
        SLEEP_KEYS,
    ),
    about(Page::Alerts, "alerts", "Alerts", "\u{EA8F}", ALERT_KEYS),
    about(Page::Sensors, "sensors", "Sensors", "\u{E9D9}", SENSOR_KEYS),
    about(
        Page::Profiles,
        "profiles",
        "Widgets and profiles",
        "\u{E8A9}",
        &[],
    ),
    about(
        Page::History,
        "history",
        "History",
        "\u{E81C}",
        HISTORY_KEYS,
    ),
    about(Page::Links, "links", "Links", "\u{E71B}", LINK_KEYS),
    about(
        Page::Updates,
        "updates",
        "Updates",
        "\u{E895}",
        &["checkUpdates", "betaUpdates", "updateAtStart"],
    ),
    about(
        Page::App,
        "app",
        "App",
        "\u{E713}",
        &[
            "language",
            "trayLook",
            "trayReading",
            "savePower",
            "keepLog",
        ],
    ),
    about(Page::Welcome, "welcome", "Welcome", "", &[]),
];

impl Page {
    fn about(self) -> &'static About {
        &PAGES[self as usize]
    }

    pub fn named(name: &str) -> Option<Self> {
        PAGES.iter().find(|a| a.name == name).map(|a| a.page)
    }

    pub fn at(index: usize) -> Option<Self> {
        PAGES.get(index).map(|about| about.page)
    }

    /// Whether some of its settings can be different there.
    pub fn can_change(self, scope: &Scope) -> bool {
        self.about().keys.iter().any(|key| allowed(scope, key))
    }

    /// Whether what it changes can be seen on the taskbar.
    fn has_preview(self) -> bool {
        matches!(
            self,
            Self::Content | Self::Appearance | Self::Position | Self::Alerts | Self::Sensors
        )
    }
}

/// What the pages remember while the window is open.
#[derive(Default)]
pub struct Pages {
    pub confirm_reset: bool,
    around: position::Surroundings,
    items: items::Editor,
    alerts: alerts::State,
    appearance: appearance::State,
    app: app::State,
    history: history::State,
    links: links::State,
    profiles: profiles::State,
    sensors: sensors::State,
    updates: updates::State,
    /// Readings that a page shows in this frame.
    wanted: BTreeSet<Slot>,
}

impl Pages {
    /// What is unfolded belongs to a list that has just been replaced.
    pub fn forget_choices(&mut self) {
        self.items = items::Editor::default();
        self.alerts = alerts::State::default();
    }
}

/// The box to search in, which Ctrl+F jumps to.
pub fn search_id() -> Id {
    Id::unique("search")
}

impl Window {
    /// Everything in the window.
    pub fn layout(&mut self, ui: &mut Ui) {
        self.pages.wanted.clear();
        let fill = ui.visuals().panel_fill;
        if self.page != Page::Welcome {
            Panel::left("navigation")
                .exact_size(224.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::new().fill(fill).inner_margin(Margin::same(8)))
                .show(ui, |ui| self.navigation(ui));
        }
        let margin = Margin {
            left: if self.page == Page::Welcome { 28 } else { 16 },
            right: 8,
            ..Margin::ZERO
        };
        CentralPanel::default()
            .frame(Frame::new().fill(fill).inner_margin(margin))
            .show(ui, |ui| {
                if self.search.is_empty() {
                    self.page(ui);
                } else {
                    self.results(ui);
                }
            });
        let wanted = std::mem::take(&mut self.pages.wanted);
        self.preview.also_read(wanted);
    }

    fn navigation(&mut self, ui: &mut Ui) {
        ui.add_space(6.0);
        let width = ui.available_width();
        let box_ = TextEdit::singleline(&mut self.search)
            .id(search_id())
            .hint_text(tr("Find a setting"))
            .align(Align2::LEFT_CENTER)
            .margin(Margin::symmetric(10, 4));
        let search = ui.add_sized(vec2(width, 32.0), box_);
        let changed = search.changed();
        search.accessible_name(tr("Find a setting"));
        if changed {
            self.reselect();
        }
        ui.add_space(6.0);
        Panel::bottom("version")
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(Margin::symmetric(14, 4)))
            .show(ui, |ui| {
                let version = fill(tr("Version {}"), &[update::VERSION]);
                ui.label(RichText::new(version).small().weak());
            });
        ScrollArea::vertical().id_salt("pages").show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for about in &PAGES {
                if about.page != Page::Welcome && self.navigation_entry(ui, about) {
                    self.go_to(about.page);
                }
            }
        });
    }

    fn navigation_entry(&self, ui: &mut Ui, about: &About) -> bool {
        let selected = self.page == about.page && self.search.is_empty();
        let title = tr(about.title);
        let size = vec2(ui.available_width(), 36.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, title));
        let visuals = ui.visuals();
        let painter = ui.painter();
        if selected || response.hovered() {
            painter.rect_filled(rect, 4.0, visuals.faint_bg_color);
        }
        let accent = visuals.selection.bg_fill;
        if selected {
            let middle = pos2(rect.left() + 1.5, rect.center().y);
            let bar = Rect::from_center_size(middle, vec2(3.0, 16.0));
            painter.rect_filled(bar, 1.5, accent);
        }
        let color = visuals.text_color();
        let middle = rect.left_center();
        let left = Align2::LEFT_CENTER;
        painter.text(
            middle + vec2(14.0, 0.0),
            left,
            about.symbol,
            look::icon(16.0),
            color,
        );
        let font = TextStyle::Body.resolve(ui.style());
        painter.text(middle + vec2(44.0, 0.0), left, title, font, color);
        if about.page == Page::Updates && self.newer_version().is_some() {
            painter.circle_filled(rect.right_center() - vec2(14.0, 0.0), 4.0, accent);
        }
        focus_ring(ui, &response, 6.0);
        response.clicked()
    }

    fn page(&mut self, ui: &mut Ui) {
        let page = self.page;
        let title = tr(page.about().title);
        ui.add_space(12.0);
        if page == Page::Welcome {
            let (settings, preview) = (&self.settings, &mut self.preview);
            column(ui, 8, |ui| {
                ui.add(Label::new(
                    RichText::new(tr("Welcome to barometer")).heading(),
                ));
                ui.add_space(8.0);
                preview.show(ui, settings);
            });
        } else {
            column(ui, 0, |ui| self.header(ui, title));
        }
        let mut edit = None;
        if page.has_preview() {
            let shown = self.shown_settings();
            column(ui, 8, |ui| edit = self.preview.show(ui, &shown));
        }
        ScrollArea::vertical()
            .id_salt(page)
            .auto_shrink(false)
            .show(ui, |ui| {
                column(ui, 24, |ui| {
                    self.notices(ui);
                    self.contents(ui, page);
                });
            });
        if let Some(edit) = edit {
            self.edit_items(edit);
        }
    }

    fn header(&mut self, ui: &mut Ui, title: &str) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.set_min_height(36.0);
            ui.heading(title);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let keys = self.page.about().keys;
                if !keys.is_empty() && self.can_reset(keys) {
                    let name = tr("Put this page back to its defaults");
                    if icon_button(ui, "\u{E777}", name).clicked() {
                        self.reset(&ctx, keys);
                    }
                }
                ui.add_enabled_ui(!self.undone.is_empty(), |ui| {
                    if icon_button(ui, "\u{E7A6}", tr("Do it again (Ctrl+Y)")).clicked() {
                        self.redo(&ctx);
                    }
                });
                ui.add_enabled_ui(!self.done.is_empty(), |ui| {
                    if icon_button(ui, "\u{E7A7}", tr("Undo (Ctrl+Z)")).clicked() {
                        self.undo(&ctx);
                    }
                });
                if self.page.has_preview() {
                    self.preview.backdrops(ui);
                }
            });
        });
        self.scopes(ui);
        ui.add_space(8.0);
    }

    fn can_reset(&self, keys: &[&str]) -> bool {
        match self.part() {
            Scope::Everything => {
                let mut usual = self.settings.clone();
                usual.reset(keys);
                usual != self.settings
            }
            part => self.config.sets(&part, keys),
        }
    }

    fn reset(&mut self, ctx: &Context, keys: &[&str]) {
        let part = self.part();
        if part == Scope::Everything {
            self.settings.reset(keys);
        } else {
            // There, the defaults are the settings for everything.
            let base = self.config.base.to_table();
            let mut usual = base.clone();
            usual.retain(|key, _| keys.contains(&key));
            self.settings.change(&usual);
        }
        self.pages.forget_choices();
        controls::forget_drafts(ctx);
    }

    /// Whose settings a page changes, if there is a choice.
    fn scopes(&mut self, ui: &mut Ui) {
        let page = self.page;
        let mut scopes = self.possible_scopes();
        scopes.retain(|(scope, _)| page.can_change(scope));
        if scopes.len() < 2 {
            return;
        }
        let ctx = ui.ctx().clone();
        let current = self.part();
        let name = |scope: &Scope| scopes.iter().find(|(s, _)| s == scope).map(|(_, n)| n);
        let mut chosen = current.clone();
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Settings for")).weak());
            let shown = name(&current).map_or("", String::as_str);
            drop_down(ui, 230.0, tr("Settings for"), shown, |ui| {
                for (scope, name) in &scopes {
                    controls::entry(ui, &mut chosen, scope.clone(), name);
                }
            });
            if current != Scope::Everything {
                let note = if self.config.sets(&current, page.about().keys) {
                    tr("Differs from the settings for everything.")
                } else {
                    tr("The same as for everything, until you change it.")
                };
                ui.label(RichText::new(note).small().weak());
            }
        });
        if chosen != current {
            self.choose_scope(&ctx, chosen);
        }
    }

    fn contents(&mut self, ui: &mut Ui, page: Page) {
        match page {
            Page::Content => self.content(ui),
            Page::Appearance => self.appearance(ui),
            Page::Position => self.position(ui),
            Page::Mouse => self.mouse(ui),
            Page::Sleep => self.sleep(ui),
            Page::Alerts => self.alerts(ui),
            Page::Sensors => self.sensors(ui),
            Page::Profiles => self.profiles(ui),
            Page::History => self.history(ui),
            Page::Links => self.links(ui),
            Page::Updates => self.updates(ui),
            Page::App => self.app(ui),
            Page::Welcome => self.welcome(ui),
        }
    }

    /// The rows of all pages that fit what someone searches for.
    fn results(&mut self, ui: &mut Ui) {
        const HEADING: f32 = 30.0;
        ui.add_space(12.0);
        column(ui, 8, |ui| {
            ui.heading(fill(
                tr("Results for \u{201C}{}\u{201D}"),
                &[self.search.trim()],
            ));
        });
        let mut chosen = None;
        ScrollArea::vertical()
            .id_salt("results")
            .auto_shrink(false)
            .show(ui, |ui| {
                column(ui, 24, |ui| {
                    controls::search_for(&self.search);
                    for about in &PAGES {
                        if about.page == Page::Welcome {
                            continue;
                        }
                        // Whether it needs a heading shows only afterwards, so
                        // there is room for one above.
                        let found = controls::found();
                        let area = ui.available_rect_before_wrap();
                        let below = area.with_min_y(area.top() + HEADING);
                        let mut rows =
                            ui.new_child(UiBuilder::new().id_salt(about.page).max_rect(below));
                        self.contents(&mut rows, about.page);
                        if controls::found() == found {
                            continue;
                        }
                        let used = rows.min_rect();
                        let heading = area.with_max_y(area.top() + HEADING);
                        let link = Link::new(RichText::new(tr(about.title)).strong());
                        let mut top = ui.new_child(
                            UiBuilder::new()
                                .id_salt((about.page, "heading"))
                                .max_rect(heading)
                                .layout(Layout::left_to_right(Align::Center)),
                        );
                        if top.add(link).clicked() {
                            chosen = Some(about.page);
                        }
                        ui.allocate_rect(heading.union(used), Sense::hover());
                    }
                    if controls::found() == 0 {
                        ui.label(tr("No setting has these words. Try another one."));
                    }
                    controls::search_for("");
                });
            });
        if let Some(page) = chosen {
            self.go_to(page);
        }
    }

    fn notices(&self, ui: &mut Ui) {
        if let Some(error) = &self.save_error {
            let title = "Your changes could not be saved";
            notice(ui, Tone::Bad, title, std::slice::from_ref(error));
        }
        if !self.problems.is_empty() {
            let title = if self.needs_backup {
                "Parts of the settings file could not be used"
            } else {
                "The settings file was repaired"
            };
            notice(ui, Tone::Bad, title, &self.problems);
        }
    }
}

/// Cards and the preview have the same edges, and stay readable in a wide
/// window.
fn column(ui: &mut Ui, bottom: i8, contents: impl FnOnce(&mut Ui)) {
    let margin = Margin {
        right: 20,
        bottom,
        ..Margin::ZERO
    };
    Frame::new().inner_margin(margin).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(1000.0));
        contents(ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_where_their_number_says() {
        for (index, about) in PAGES.iter().enumerate() {
            assert_eq!(about.page as usize, index);
            assert_eq!(Page::named(about.name), Some(about.page));
        }
        assert_eq!(Page::at(PAGES.len()), None);
        assert_eq!(Page::named("nothing"), None);
    }

    #[test]
    fn pages_have_every_setting() {
        // Which version to skip is chosen beside the versions.
        let usual = Settings::default().to_table();
        for key in usual.keys().filter(|key| *key != "skippedVersion") {
            let pages = PAGES.iter().filter(|a| a.keys.contains(&key.as_str()));
            assert_eq!(pages.count(), 1, "{key}");
        }
    }
}
