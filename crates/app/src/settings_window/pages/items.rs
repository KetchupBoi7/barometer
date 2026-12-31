//! The items of the custom layout and of views: what each one shows, and how.

use eframe::egui::*;

use barometer_core::action::Action;
use barometer_core::explain::Missing;
use barometer_core::format::{self, Units};
use barometer_core::item::{Item, Look, Stat};
use barometer_core::lang::{fill, tr};
use barometer_core::metrics::Snapshot;
use barometer_core::reading::{Group, Kind, Reading, Slot, Source};
use barometer_core::remote::Remote;
use barometer_core::settings::LayoutMode;

use super::Page;
use crate::settings_window::controls::*;
use crate::settings_window::files::Files;
use crate::settings_window::preview::{reorder, Edit};
use crate::settings_window::{look, Lists, Window};

#[derive(Default)]
pub struct Editor {
    /// The view that is edited, instead of the widget's own content.
    pub view: Option<usize>,
    /// The item that shows its settings.
    open: Option<usize>,
    /// It was chosen in the preview, so it may be out of sight.
    jump: bool,
    /// What was typed to find something to add, while that is open.
    adding: Option<String>,
}

impl Editor {
    pub fn edit_view(&mut self, view: usize) {
        *self = Self {
            view: Some(view),
            ..Self::default()
        };
    }
}

/// A reading in words, or why it is missing.
pub fn describe(latest: Option<&Snapshot>, slot: &Slot, units: Units) -> Result<String, Missing> {
    let latest = latest.ok_or(Missing::Waiting)?;
    let value = latest.value(slot)?;
    let text = format::value(slot.reading, Some(&value), units);
    Ok(match value.amount {
        Some(amount) => format!(
            "{text}, {}",
            fill(
                tr("{} of {}"),
                &[
                    &format::size(amount.used_gib),
                    &format::size(amount.total_gib)
                ]
            )
        ),
        None if text.is_empty() => tr("Nothing right now.").into(),
        None if value.text.is_empty() || text.contains(&value.text) => text,
        None => format!("{text} ({})", value.text),
    })
}

/// Readings that can be shown without choosing anything first.
pub fn is_ready(reading: Reading) -> bool {
    reading.kind() != Kind::Extra
        && !reading.goes_online()
        && !matches!(reading, Reading::Sensor | Reading::Script)
}

/// How something new looks at first.
fn new_item(reading: Reading) -> Item {
    match reading.kind() {
        Kind::Memory => Item::new(reading, Look::Bar).with(reading),
        _ if matches!(reading, Reading::CpuUse | Reading::GpuUse) => {
            Item::new(reading, Look::Graph)
        }
        _ if reading == Reading::CpuCores => Item::new(reading, Look::GraphOnly),
        _ => Item::new(reading, Look::Text),
    }
}

fn title(item: &Item) -> String {
    let title = tr(item.reading.about().title);
    match (item.action(), item.source.as_str()) {
        (Some(action), _) => format!("{title}: {}", action.title()),
        (None, "") => title.into(),
        (None, source) => format!("{title}: {source}"),
    }
}

impl Window {
    fn list(&mut self) -> &mut Vec<Item> {
        let view = self.pages.items.view;
        match view.and_then(|index| self.settings.views.get_mut(index)) {
            Some(view) => &mut view.items,
            None => &mut self.settings.items,
        }
    }

    /// Someone clicked or dragged an item in the preview.
    pub(super) fn edit_items(&mut self, edit: Edit) {
        match edit {
            Edit::Select(index) => {
                if self.page != Page::Content {
                    self.go_to(Page::Content);
                }
                self.pages.items.open = Some(index);
                self.pages.items.jump = true;
            }
            Edit::Move(from, to) => {
                reorder(self.list(), from, to);
                self.pages.items.open = None;
            }
        }
    }

    /// Puts something at the end of the custom layout, and shows it there.
    pub(super) fn add_item(&mut self, reading: Reading, source: &str) {
        let item = Item {
            source: source.into(),
            ..new_item(reading)
        };
        self.settings.preferred_layout = LayoutMode::Custom;
        self.settings.items.push(item);
        let last = self.settings.items.len() - 1;
        // Going to another page takes the settings from the file again.
        let part = self.part();
        self.config.store(&part, &self.settings);
        self.scope = part;
        self.go_to(Page::Content);
        self.pages.items = Editor {
            open: Some(last),
            jump: true,
            ..Editor::default()
        };
    }

    pub(super) fn items(&mut self, ui: &mut Ui) {
        if is_searching() {
            return;
        }
        heading(ui, "Items");
        hint(
            ui,
            "Drag them in the preview above to change their order, or use the arrows. Click one \
             to change it.",
        );
        ui.add_space(4.0);
        let count = self.list().len();
        let units = self.settings.units();
        let mut change = None;
        card(ui, |ui| {
            for index in 0..count {
                ui.push_id(index, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if let Some(edit) = self.item(ui, index, count, units) {
                        change = Some(edit);
                    }
                });
            }
            let nothing = if count == 0 {
                "Nothing yet. The widget stays hidden without any."
            } else {
                "Any reading, a button, or the running cat."
            };
            row(ui, "Another item", nothing, CONTROL_WIDTH, |ui| {
                if ui.add(main_button(tr("Add an item"), ui)).clicked() {
                    self.pages.items.adding = Some(String::new());
                }
            });
        });
        match change {
            Some(Change::Move(from, to)) => {
                reorder(self.list(), from, to);
                self.pages.items.open = None;
            }
            Some(Change::Remove(index)) => {
                self.list().remove(index);
                self.pages.items.open = None;
            }
            Some(Change::Copy(index)) => {
                let copy = self.list()[index].clone();
                self.list().insert(index + 1, copy);
                self.pages.items.open = Some(index + 1);
            }
            None => {}
        }
        ui.add_space(4.0);
        card(ui, |ui| {
            choice(
                ui,
                "Rows",
                "In two rows, small items stand on top of each other. Graphs, rings and dials \
                 take the height of both.",
                &mut self.settings.item_rows,
                &[(2, "Two rows"), (1, "One row")],
            );
        });
        self.picker(ui);
    }

    fn item(&mut self, ui: &mut Ui, index: usize, count: usize, units: Units) -> Option<Change> {
        const BUTTONS: f32 = 3.0 * 36.0;
        let mut item = self.list()[index].clone();
        let before = item.clone();
        let mut open = self.pages.items.open == Some(index);
        let was_open = open;
        let name = title(&item);
        let details = if item.reading.kind() == Kind::Extra {
            String::new()
        } else {
            self.pages.wanted.insert(item.slot());
            match describe(self.preview.latest(), &item.slot(), units) {
                Ok(value) => value,
                Err(missing) => missing.why(),
            }
        };
        let mut change = None;
        let header = opening(ui, name.clone(), details, &mut open, BUTTONS, |ui| {
            let button = |ui: &mut Ui, on: bool, symbol: &str, action: &str| {
                let name = format!("{action}: {name}");
                ui.add_enabled_ui(on, |ui| icon_button(ui, symbol, &name).clicked())
                    .inner
            };
            if button(ui, true, "\u{E74D}", tr("Remove")) {
                change = Some(Change::Remove(index));
            }
            if button(ui, index + 1 < count, "\u{E74B}", tr("Later")) {
                change = Some(Change::Move(index, index + 2));
            }
            if button(ui, index > 0, "\u{E74A}", tr("Earlier")) {
                change = Some(Change::Move(index, index - 1));
            }
        });
        if open != was_open {
            self.pages.items.open = open.then_some(index);
        }
        if open {
            if std::mem::take(&mut self.pages.items.jump) {
                if let Some(header) = header {
                    ui.scroll_to_rect(header, Some(Align::Min));
                }
            }
            let copied = settings_of(ui, &mut item, &self.lists, &mut self.files);
            if copied {
                change = Some(Change::Copy(index));
            }
        }
        if item != before {
            item.sanitize();
            self.list()[index] = item;
        }
        change
    }

    /// Everything there is to add, with what it shows right now.
    fn picker(&mut self, ui: &mut Ui) {
        let Some(mut words) = self.pages.items.adding.take() else {
            return;
        };
        let units = self.settings.units();
        let ready = Reading::ALL.iter().copied().filter(|r| is_ready(*r));
        self.pages.wanted.extend(ready.map(Slot::from));
        let latest = self.preview.latest();
        let mut chosen = None;
        let modal = Modal::new(Id::unique("add an item")).show(ui.ctx(), |ui| {
            ui.set_width(520.0);
            ui.label(RichText::new(tr("Add an item")).font(look::semibold(20.0)));
            ui.add_space(8.0);
            let width = ui.available_width();
            let search = text_box(ui, &mut words, tr("Find a reading"), width);
            // It opens ready to type in.
            if ui.memory(|memory| memory.focused().is_none()) {
                search.request_focus();
            }
            search.accessible_name(tr("Find a reading"));
            ui.add_space(8.0);
            let wanted = words.to_lowercase();
            ScrollArea::vertical()
                .max_height(400.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for group in Group::ALL {
                        let fits = |reading: &&Reading| {
                            let about = reading.about();
                            let texts = format!("{} {}", tr(about.title), tr(group.title()));
                            about.group == group
                                && wanted
                                    .split_whitespace()
                                    .all(|word| texts.to_lowercase().contains(word))
                        };
                        let mut readings = Reading::ALL.iter().filter(fits).peekable();
                        if readings.peek().is_some() {
                            ui.add_space(8.0);
                            ui.label(RichText::new(tr(group.title())).strong());
                        }
                        for reading in readings {
                            let details = if is_ready(*reading) {
                                describe(latest, &(*reading).into(), units)
                                    .unwrap_or_else(|missing| missing.why())
                            } else {
                                String::new()
                            };
                            let about = reading.about();
                            if tile(ui, about.icon, tr(about.title), &details).clicked() {
                                chosen = Some(*reading);
                            }
                        }
                    }
                });
            ui.add_space(8.0);
            ui.button(tr("Cancel")).clicked()
        });
        if let Some(reading) = chosen {
            let list = self.list();
            list.push(new_item(reading));
            let index = list.len() - 1;
            // Those that need more say so in their settings.
            self.pages.items.open = Some(index);
            self.pages.items.jump = true;
        } else if !modal.inner && !modal.should_close() {
            self.pages.items.adding = Some(words);
        }
    }
}

pub const TILE_HEIGHT: f32 = 40.0;

enum Change {
    Move(usize, usize),
    Remove(usize),
    Copy(usize),
}

/// One line of a list of readings, with what each shows right now.
pub fn tile(ui: &mut Ui, icon: &str, name: &str, details: &str) -> Response {
    let size = vec2(ui.available_width(), TILE_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let spoken = format!("{name}: {details}");
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &spoken));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let visuals = ui.visuals();
    if response.hovered() {
        let fill = visuals.widgets.hovered.weak_bg_fill;
        ui.painter().rect_filled(rect, 4.0, fill);
    }
    let painter = ui.painter().with_clip_rect(rect);
    let color = visuals.text_color();
    painter.text(
        rect.left_center() + vec2(12.0, 0.0),
        Align2::LEFT_CENTER,
        icon,
        look::icon(16.0),
        color,
    );
    let font = TextStyle::Body.resolve(ui.style());
    let left = rect.left_center() + vec2(42.0, 0.0);
    let title = painter.text(left, Align2::LEFT_CENTER, name, font, color);
    // Whatever room the name leaves.
    let small = TextStyle::Small.resolve(ui.style());
    let room = (rect.right() - 12.0 - title.right() - 16.0).max(0.0);
    let mut text = text::LayoutJob::simple_singleline(
        details.replace('\n', " "),
        small,
        visuals.weak_text_color(),
    );
    text.wrap = text::TextWrapping::truncate_at_width(room);
    let text = ui.painter().layout_job(text);
    let corner = pos2(
        rect.right() - 12.0 - text.size().x,
        rect.center().y - text.size().y / 2.0,
    );
    painter.galley(corner, text, color);
    focus_ring(ui, &response, 6.0);
    response
}

/// The settings of one item. Returns whether a copy is wanted.
fn settings_of(ui: &mut Ui, item: &mut Item, lists: &Lists, files: &mut Files) -> bool {
    row(
        ui,
        "Reading",
        "What this item shows.",
        CONTROL_WIDTH,
        |ui| {
            let before = item.reading;
            reading_box(ui, CONTROL_WIDTH, tr("Reading"), &mut item.reading, |_| {
                true
            });
            if item.reading != before {
                // What was chosen for the old one means nothing for this one.
                let label = std::mem::take(&mut item.label);
                *item = Item {
                    label,
                    ..new_item(item.reading)
                };
            }
        },
    );
    source(ui, item, lists, files);
    let kind = item.reading.kind();
    if !matches!(kind, Kind::Extra | Kind::Flag | Kind::Text) {
        numbers(ui, item);
    }
    if item.reading != Reading::Runner {
        text(
            ui,
            "Label",
            "Stands in front of it. Empty for the usual one.",
            &mut item.label,
            item.reading.about().label,
        );
    }
    if kind != Kind::Extra {
        let mut shown = !item.hide_label;
        toggle(ui, "Show the label", "Saves room without it.", &mut shown);
        item.hide_label = !shown;
    }
    let mut copied = false;
    row(
        ui,
        "Another one like this",
        "Adds a copy after it.",
        CONTROL_WIDTH,
        |ui| {
            copied = ui.button(tr("Copy")).clicked();
        },
    );
    copied
}

/// How a number looks, and which other one stands beside it.
fn numbers(ui: &mut Ui, item: &mut Item) {
    let looks: Vec<(Look, &'static str)> = Look::ALL
        .into_iter()
        .filter(|(look, _)| {
            let possible = !look.has_history() || item.reading.has_graph();
            let both = item.detail_slot().is_some_and(|d| d.reading.has_graph());
            possible && (*look != Look::Both || both)
        })
        .collect();
    choice(
        ui,
        "Look",
        "Rings and dials are as high as the taskbar.",
        &mut item.look,
        &looks,
    );
    row(
        ui,
        "Second reading",
        "A smaller one beside it, such as the temperature.",
        CONTROL_WIDTH,
        |ui| {
            let name = tr("Second reading");
            let shown = match item.detail {
                None => tr("None"),
                Some(detail) if detail == item.reading => tr("Used and total amount"),
                Some(detail) => tr(detail.about().title),
            };
            drop_down(ui, CONTROL_WIDTH, name, shown, |ui| {
                entry(ui, &mut item.detail, None, tr("None"));
                if item.reading.kind() == Kind::Memory {
                    let same = Some(item.reading);
                    entry(ui, &mut item.detail, same, tr("Used and total amount"));
                }
                for reading in Reading::ALL {
                    if is_ready(*reading) && *reading != item.reading {
                        let name = tr(reading.about().title);
                        entry(ui, &mut item.detail, Some(*reading), name);
                    }
                }
            });
        },
    );
    choice(
        ui,
        "Value",
        "Highs, lows and averages count from the start of barometer.",
        &mut item.stat,
        &Stat::ALL,
    );
    if item.look != Look::Text {
        color(
            ui,
            "Color",
            "For its graph, bar, ring or dial.",
            &mut item.color,
            Some("Like the others"),
        );
    }
}

fn source(ui: &mut Ui, item: &mut Item, lists: &Lists, files: &mut Files) {
    source_of(ui, item.reading, &mut item.source, lists, files);
}

/// Which card, drive, sensor and so on a reading is about.
pub fn source_of(
    ui: &mut Ui,
    reading: Reading,
    value: &mut String,
    lists: &Lists,
    files: &mut Files,
) {
    match reading.about().source {
        Source::None => {}
        Source::Card => pick(
            ui,
            "Graphics card",
            "To show two cards at once, add a second item with the other one.",
            value,
            &lists.graphics_cards,
            Some("The one chosen under Sensors"),
        ),
        Source::Drive => pick(
            ui,
            "Drive",
            "The usual one is the drive with Windows, or all of them for activity.",
            value,
            &lists.drives,
            Some("The usual one"),
        ),
        Source::Adapter => pick(
            ui,
            "Network adapter",
            "Such as Wi-Fi or Ethernet.",
            value,
            &lists.adapters,
            Some("The one chosen under Sensors"),
        ),
        Source::Device => pick(
            ui,
            "Device",
            "Bluetooth devices and controllers that tell Windows their battery level.",
            value,
            &lists.devices,
            Some("The emptiest one"),
        ),
        Source::Sensor => sensor(ui, reading, value, lists),
        Source::Host if reading == Reading::OtherPc => other_pc(ui, value),
        Source::Host => text(
            ui,
            "Address",
            "A web address or IP address to send a tiny question to. This goes online.",
            value,
            tr("The one chosen under Sensors"),
        ),
        Source::Command => {
            command(
                ui,
                files,
                "Command",
                "The first line of what it writes is shown. It runs again as often as the \
                 Sensors page says.",
                value,
            );
        }
        Source::Action => {
            let mut chosen: Action = value.parse().unwrap_or_default();
            action(
                ui,
                files,
                "What the button does",
                "At a click on it.",
                &mut chosen,
            );
            *value = chosen.to_string();
        }
    }
}

/// Programs such as HWiNFO have hundreds of them.
fn sensor(ui: &mut Ui, reading: Reading, value: &mut String, lists: &Lists) {
    let fans = reading == Reading::Fan;
    let names: Vec<String> = lists
        .sensors
        .iter()
        .filter(|found| !fans || found.kind == Kind::Fan)
        .map(|found| found.id())
        .collect();
    let details = if names.is_empty() {
        "HWiNFO, LibreHardwareMonitor, Core Temp, AIDA64 or MSI Afterburner has to run and share \
         its sensors. The Sensors page tells how."
    } else {
        "Every sensor of the programs that are running."
    };
    let first = if fans { "The first fan" } else { "Choose one" };
    pick(ui, "Sensor", details, value, &names, Some(first));
    if !names.is_empty() {
        text(
            ui,
            "Sensor by name",
            "Words of its name are enough, such as \u{201C}fan cpu\u{201D}.",
            value,
            "",
        );
    }
}

fn other_pc(ui: &mut Ui, value: &mut String) {
    let remote = value.parse::<Remote>();
    let details = match &remote {
        Ok(_) => "The other PC needs barometer, with the web page turned on for other devices.",
        Err(()) if value.is_empty() => {
            "On the other PC, open Links in barometer, turn on the web page for other devices, \
             and copy its link here."
        }
        Err(()) => "This isn't such a link. It looks like 192.168.1.20:8790/cpuTemp?key=secret.",
    };
    text(ui, "Link from the other PC", details, value, "");
    if let Ok(mut remote) = remote {
        row(ui, "Reading", "Of the other PC.", CONTROL_WIDTH, |ui| {
            let before = remote.slot.reading;
            let mut reading = before;
            reading_box(
                ui,
                CONTROL_WIDTH,
                tr("Reading of the other PC"),
                &mut reading,
                is_ready,
            );
            if reading != before {
                remote.slot = reading.into();
                *value = remote.to_string();
            }
        });
    }
}
