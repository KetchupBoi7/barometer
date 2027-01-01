//! Cards of settings. Each is a row: a title and explanation on the left, a
//! control on the right.
//!
//! While someone searches, every page is shown at once and leaves out the rows
//! that don't fit. That happens here, so the pages needn't know.

use std::cell::{Cell, RefCell};
use std::ops::RangeInclusive;

use eframe::egui::color_picker::{color_edit_button_hsva, Alpha};
use eframe::egui::epaint::Hsva;
use eframe::egui::*;

use barometer_core::action::Action;
use barometer_core::clock;
use barometer_core::color::Color;
use barometer_core::hotkey::Hotkey;
use barometer_core::lang::{fill, tr};
use barometer_core::limits::AlertLimits;
use barometer_core::reading::{Group, Reading};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_LWIN, VK_RWIN};

use super::files::{Ask, Files};
use super::look;

pub const CONTROL_WIDTH: f32 = 230.0;

/// Room for a warning and a critical level next to each other.
const LEVELS_WIDTH: f32 = 262.0;
const ROW_PADDING: f32 = 13.0;

/// Text to show. A literal is English and gets translated; one that was put
/// together at run time already is.
pub struct Words(String);

impl From<&'static str> for Words {
    fn from(english: &'static str) -> Self {
        Self(tr(english).into())
    }
}

impl From<String> for Words {
    fn from(text: String) -> Self {
        Self(text)
    }
}

thread_local! {
    static SEARCH: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static FOUND: Cell<usize> = const { Cell::new(0) };
    /// Where the current card begins. Only its first row has no line above it.
    static CARD_TOP: Cell<f32> = const { Cell::new(0.0) };
}

/// Something in front of everything else, with its title. It gets told how much
/// height is left below that, as the window can be small.
pub fn dialog<R>(
    ctx: &Context,
    title: &'static str,
    width: f32,
    add: impl FnOnce(&mut Ui, f32) -> R,
) -> ModalResponse<R> {
    const PADDING: i8 = 24;
    let window = ctx.content_rect().size();
    let frame = Frame::popup(&ctx.global_style()).inner_margin(PADDING);
    let sides = 2.0 * f32::from(PADDING);
    Modal::new(Id::unique(title)).frame(frame).show(ctx, |ui| {
        ui.set_width(width.min(window.x - sides - 16.0));
        ui.label(RichText::new(tr(title)).font(look::semibold(20.0)));
        ui.add_space(8.0);
        add(ui, window.y - sides - 64.0)
    })
}

/// Rows without these words are left out from now on. Empty shows all again.
pub fn search_for(text: &str) {
    let words = text.to_lowercase();
    let words = words.split_whitespace().map(str::to_owned).collect();
    SEARCH.set(words);
    FOUND.set(0);
}

pub fn is_searching() -> bool {
    SEARCH.with_borrow(|words| !words.is_empty())
}

/// How many rows fitted the search so far.
pub fn found() -> usize {
    FOUND.get()
}

/// Whether to show something with these texts.
pub fn is_wanted(texts: &[&str]) -> bool {
    let wanted = SEARCH.with_borrow(|words| {
        words.is_empty() || {
            let all = texts.join(" ").to_lowercase();
            words.iter().all(|word| all.contains(word))
        }
    });
    if wanted {
        FOUND.set(FOUND.get() + 1);
    }
    wanted
}

/// A box around settings that belong together. Not there without any.
pub fn card(ui: &mut Ui, rows: impl FnOnce(&mut Ui)) {
    let visuals = ui.visuals();
    let mut frame = Frame::new()
        .fill(visuals.faint_bg_color)
        .stroke(visuals.window_stroke)
        .corner_radius(4)
        .inner_margin(Margin::symmetric(16, 0))
        .begin(ui);
    let inside = &mut frame.content_ui;
    inside.spacing_mut().item_spacing.y = 0.0;
    CARD_TOP.set(inside.cursor().top());
    rows(inside);
    if inside.min_rect().height() >= 1.0 {
        inside.set_width(inside.available_width());
        frame.end(ui);
    }
}

/// Stands above cards that belong together.
pub fn heading(ui: &mut Ui, title: impl Into<Words>) {
    if !is_searching() {
        ui.add_space(14.0);
        ui.label(RichText::new(title.into().0).font(look::semibold(14.0)));
        ui.add_space(2.0);
    }
}

/// Something that isn't made of rows, with a heading.
pub fn block(ui: &mut Ui, title: impl Into<Words>, contents: impl FnOnce(&mut Ui)) {
    let title = title.into().0;
    if is_searching() && !is_wanted(&[&title]) {
        return;
    }
    heading(ui, title);
    contents(ui);
}

/// One setting. Lines separate it from the others in its card. `None` if it
/// isn't what someone searches for.
pub fn row(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    control_width: f32,
    control: impl FnOnce(&mut Ui),
) -> Option<Rect> {
    row_over(ui, title, description, control_width, |_, _| {}, control)
}

/// The same, with something below the texts and the control.
fn row_over(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    control_width: f32,
    below: impl FnOnce(&mut Ui, Rect),
    control: impl FnOnce(&mut Ui),
) -> Option<Rect> {
    let (title, description) = (title.into().0, description.into().0);
    if !is_wanted(&[&title, &description]) {
        return None;
    }
    let full = ui.available_width();
    let text_width = (full - control_width - 16.0).max(120.0);
    let lay_out = |text: &str, style: TextStyle, color: Color32| {
        let font = style.resolve(ui.style());
        ui.painter()
            .layout(text.to_owned(), font, color, text_width)
    };
    let visuals = ui.visuals();
    let line = visuals.widgets.noninteractive.bg_stroke;
    let title = lay_out(&title, TextStyle::Body, visuals.text_color());
    let details = lay_out(&description, TextStyle::Small, visuals.weak_text_color());
    let details_height = if description.is_empty() {
        0.0
    } else {
        details.size().y + 2.0
    };
    let text_height = title.size().y + details_height;
    let height = text_height.max(32.0) + 2.0 * ROW_PADDING;
    let (outer, _) = ui.allocate_exact_size(vec2(full, height), Sense::hover());
    if outer.top() > CARD_TOP.get() + 1.0 {
        ui.painter()
            .hline(outer.x_range().expand(16.0), outer.top(), line);
    }
    below(ui, outer);

    // Both sides are centred, whichever of them is taller.
    let top = outer.center().y - text_height / 2.0;
    let mut texts = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(
        pos2(outer.left(), top),
        vec2(text_width, text_height),
    )));
    texts.spacing_mut().item_spacing.y = 2.0;
    texts.label(title);
    if !description.is_empty() {
        texts.label(details);
    }
    let area = outer
        .shrink2(vec2(0.0, ROW_PADDING))
        .with_min_x(outer.right() - control_width);
    let mut controls = ui.new_child(
        UiBuilder::new()
            .max_rect(area)
            .layout(Layout::right_to_left(Align::Center)),
    );
    controls.spacing_mut().item_spacing.y = 4.0;
    control(&mut controls);
    Some(outer)
}

/// Rows that few people need, folded away until asked for. A search looks into
/// them too.
pub fn folded(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    rows: impl FnOnce(&mut Ui),
) {
    if is_searching() {
        return rows(ui);
    }
    let title = title.into().0;
    let id = ui.make_persistent_id(&title);
    let mut open = ui.data(|data| data.get_temp(id)).unwrap_or(false);
    let before = open;
    opening(ui, title, description, &mut open, 0.0, |_| {});
    if open != before {
        ui.data_mut(|data| data.insert_temp(id, open));
    }
    if open {
        rows(ui);
    }
}

/// A row that opens and closes what follows it when it is pressed. It can have
/// controls of its own.
pub fn opening(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    open: &mut bool,
    control_width: f32,
    control: impl FnOnce(&mut Ui),
) -> Option<Rect> {
    const ARROW: f32 = 28.0;
    let title = title.into().0;
    let id = ui.make_persistent_id(("opening", &title));
    let mut below = |ui: &mut Ui, outer: Rect| {
        let area = outer.expand2(vec2(16.0, 0.0));
        let response = ui.interact(area, id, Sense::click());
        if response.clicked() {
            *open = !*open;
        }
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, *open, &title));
        let color = if response.hovered() {
            ui.visuals().text_color()
        } else {
            ui.visuals().weak_text_color()
        };
        ui.painter().text(
            outer.right_center() - vec2(4.0, 0.0),
            Align2::RIGHT_CENTER,
            if *open { "\u{E70E}" } else { "\u{E70D}" },
            look::icon(12.0),
            color,
        );
        if is_focused(&response) {
            ui.painter().rect_stroke(
                area.shrink(2.0),
                4.0,
                Stroke::new(2.0, ui.visuals().text_color()),
                StrokeKind::Inside,
            );
        }
    };
    let width = control_width + ARROW;
    row_over(ui, title.clone(), description, width, &mut below, |ui| {
        ui.add_space(ARROW);
        ui.spacing_mut().item_spacing.x = 4.0;
        control(ui);
    })
}

/// A sentence between the cards, for what is missing and why.
pub fn hint(ui: &mut Ui, text: impl Into<Words>) {
    if !is_searching() {
        ui.add_space(4.0);
        ui.label(RichText::new(text.into().0).small().weak());
    }
}

/// A warning and a critical level for one kind of reading.
pub fn levels(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    limits: &AlertLimits,
    (warning, critical): (&mut i32, &mut i32),
    unit: &str,
) {
    let title = title.into().0;
    row(ui, title.clone(), description, LEVELS_WIDTH, |ui| {
        let range = limits.critical(*warning);
        let name = |level: &str| format!("{title}, {}", level.to_lowercase());
        value_box(ui, 68.0, critical, range, unit).accessible_name(name(tr("Critical")));
        ui.label(tr("Critical"));
        ui.add_space(8.0);
        value_box(ui, 68.0, warning, limits.warning.clone(), unit)
            .accessible_name(name(tr("Warn")));
        ui.label(tr("Warn"));
    });
}

pub fn toggle(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    on: &mut bool,
) -> bool {
    let title = title.into().0;
    let mut changed = false;
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        changed = switch(ui, &title, on).changed();
        let color = ui.visuals().text_color();
        ui.label(RichText::new(if *on { tr("On") } else { tr("Off") }).color(color));
    });
    changed
}

/// Only the switch itself.
pub fn switch(ui: &mut Ui, name: &str, on: &mut bool) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(40.0, 20.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::selected(Role::Switch, ui.is_enabled(), *on, name));
    let moved = ui.ctx().animate_bool_responsive(response.id, *on);
    let visuals = ui.visuals();
    let outline = visuals.weak_text_color();
    let (fill, knob, border) = if *on {
        let selection = visuals.selection;
        (selection.bg_fill, selection.stroke.color, selection.bg_fill)
    } else {
        (visuals.widgets.inactive.bg_fill, outline, outline)
    };
    let painter = ui.painter();
    let border = Stroke::new(1.0, border);
    painter.rect(rect, 10.0, fill, border, StrokeKind::Inside);
    let x = lerp((rect.left() + 10.0)..=(rect.right() - 10.0), moved);
    let radius = if response.hovered() { 7.0 } else { 6.0 };
    painter.circle_filled(pos2(x, rect.center().y), radius, knob);
    focus_ring(ui, &response, 12.0);
    response
}

fn is_focused(response: &Response) -> bool {
    let direction = response.focused_via();
    direction.is_some_and(|direction| direction != FocusDirection::None)
}

/// Shows where the keyboard is, as Windows does.
pub fn focus_ring(ui: &Ui, response: &Response, radius: f32) {
    if is_focused(response) {
        ui.painter().rect_stroke(
            response.rect.expand(3.0),
            radius,
            Stroke::new(2.0, ui.visuals().text_color()),
            StrokeKind::Inside,
        );
    }
}

/// A button that stands out, for what most people want to do next.
pub fn main_button(label: &str, ui: &Ui) -> Button<'static> {
    let accent = ui.visuals().selection;
    let label = RichText::new(label).color(accent.stroke.color);
    Button::new(label)
        .fill(accent.bg_fill)
        .min_size(vec2(0.0, 32.0))
}

/// A row with one button. Returns whether it was pressed.
pub fn button(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    label: impl Into<Words>,
) -> bool {
    let (title, label) = (title.into().0, label.into().0);
    let mut pressed = false;
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        let button = Button::new(label.as_str()).min_size(vec2(110.0, 32.0));
        let name = format!("{label}: {title}");
        pressed = ui.add(button).accessible_name(name).clicked();
    });
    pressed
}

/// A row with a button that copies something, and says so for a moment.
pub fn copy(ui: &mut Ui, title: impl Into<Words>, description: impl Into<Words>, copied: &str) {
    const SHOWN: f64 = 2.0;
    let title = title.into().0;
    let id = ui.make_persistent_id(("copied", &title));
    let now = ui.input(|input| input.time);
    let when = ui.data(|data| data.get_temp::<f64>(id));
    let done = when.is_some_and(|when| now - when < SHOWN);
    let label = if done { "Copied" } else { "Copy" };
    if button(ui, title, description, label) {
        ui.ctx().copy_text(copied.to_owned());
        ui.data_mut(|data| data.insert_temp(id, now));
        ui.ctx().request_repaint_after_secs(SHOWN as f32);
    }
}

/// A small button with only a symbol on it.
pub fn icon_button(ui: &mut Ui, symbol: &str, name: &str) -> Response {
    let symbol = Button::new(RichText::new(symbol).font(look::icon(12.0)));
    ui.add_sized(vec2(32.0, 32.0), symbol)
        .on_hover_text(name)
        .accessible_name(name)
}

pub fn number(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    value: &mut i32,
    range: RangeInclusive<i32>,
    unit: &str,
) {
    let title = title.into().0;
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        let step = |ui: &mut Ui, possible: bool, symbol: &str, action: &str| {
            let name = format!("{action}: {title}");
            ui.add_enabled_ui(possible, |ui| icon_button(ui, symbol, &name))
                .inner
                .clicked()
        };
        if step(ui, *value < *range.end(), "\u{E710}", tr("Increase")) {
            *value += 1;
        }
        if step(ui, *value > *range.start(), "\u{E738}", tr("Decrease")) {
            *value -= 1;
        }
        value_box(ui, 92.0, value, range, unit).accessible_name(&title);
    });
}

pub fn value_box(
    ui: &mut Ui,
    width: f32,
    value: &mut i32,
    range: RangeInclusive<i32>,
    unit: &str,
) -> Response {
    let number = DragValue::new(value)
        .range(range)
        .speed(0.2)
        .suffix(unit)
        .update_while_editing(false);
    typing(ui, |ui| ui.add_sized(vec2(width, 32.0), number))
}

/// egui draws the outline of a box being edited in the colour of selected
/// text. On an accent colour that is black or white, so hard to see around it.
fn typing(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> Response) -> Response {
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        visuals.selection.bg_fill = visuals.selection.bg_fill.gamma_multiply(0.5);
        visuals.selection.stroke = Stroke::new(1.0, visuals.text_color());
        add(ui)
    })
    .inner
}

pub fn slider(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    value: &mut i32,
    range: RangeInclusive<i32>,
    unit: &str,
) {
    let title = title.into().0;
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        // Added from right to left, so the box comes before the slider.
        value_box(ui, 68.0, value, range.clone(), unit)
            .accessible_name(fill(tr("{}, exact value"), &[&title]));
        ui.add(Slider::new(value, range).show_value(false))
            .accessible_name(&title);
    });
}

pub fn choice<T: Clone + PartialEq>(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    value: &mut T,
    options: &[(T, &'static str)],
) {
    let shown = options.iter().find(|(option, _)| option == value);
    let shown = shown.map_or("", |(_, name)| tr(name));
    let title = title.into().0;
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        drop_down(ui, CONTROL_WIDTH, &title, shown, |ui| {
            for (option, name) in options {
                entry(ui, value, option.clone(), tr(name));
            }
        });
    });
}

/// One line of a list. Also closes it when chosen with the keyboard, which
/// egui only does for the mouse.
pub fn entry<T: PartialEq>(ui: &mut Ui, value: &mut T, option: T, name: &str) {
    let selected = *value == option;
    let response = ui.selectable_label(selected, name);
    if selected && ui.is_sizing_pass() {
        // The list just opened. Long ones should start at the current choice.
        response.scroll_to_me(Some(Align::Center));
    }
    if response.clicked() {
        *value = option;
        ui.close();
    }
}

/// Choices given as text. An empty one is shown as `automatic`.
pub fn pick(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    value: &mut String,
    options: &[String],
    automatic: Option<&'static str>,
) {
    let title = title.into().0;
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        pick_box(ui, CONTROL_WIDTH, &title, value, options, automatic);
    });
}

/// Only the list itself.
pub fn pick_box(
    ui: &mut Ui,
    width: f32,
    title: &str,
    value: &mut String,
    options: &[String],
    automatic: Option<&'static str>,
) {
    let shown = match automatic {
        Some(name) if value.is_empty() => tr(name).to_owned(),
        _ => value.clone(),
    };
    drop_down(ui, width, title, &shown, |ui| {
        if let Some(name) = automatic {
            entry(ui, value, String::new(), tr(name));
        }
        // Typed into the settings file by hand, so not in the list.
        if !value.is_empty() && !options.contains(value) {
            let current = value.clone();
            entry(ui, value, current.clone(), &current);
        }
        for option in options {
            entry(ui, value, option.clone(), option);
        }
    });
}

pub fn drop_down(
    ui: &mut Ui,
    width: f32,
    title: &str,
    shown: &str,
    contents: impl FnOnce(&mut Ui),
) {
    ComboBox::from_id_salt(title)
        .width(width)
        .selected_text(shown)
        .truncate()
        .icon(|ui, rect, visuals, _| {
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "\u{E70D}",
                look::icon(10.0),
                visuals.fg_stroke.color,
            );
        })
        .show_ui(ui, contents)
        .response
        .accessible_name(title);
}

pub fn text(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    value: &mut String,
    hint: &str,
) {
    let title = title.into().0;
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        text_box(ui, value, hint, CONTROL_WIDTH).accessible_name(&title);
    });
}

/// The same for text that has to be right. Until it is, `problem` says what is
/// wrong and the last good one counts.
pub fn checked_text(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    problem: &'static str,
    value: &mut String,
    valid: impl Fn(&str) -> bool,
) {
    let title = title.into().0;
    let mut draft = Draft::of(ui, ui.make_persistent_id(&title), value);
    let description: Words = if valid(&draft.text) {
        description.into()
    } else {
        problem.into()
    };
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        let edit = text_box(ui, &mut draft.text, "", CONTROL_WIDTH).accessible_name(&title);
        draft.finish(ui, &edit, value, valid);
    });
}

pub fn text_box(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    let text = TextEdit::singleline(value)
        .hint_text(hint.to_owned())
        .align(Align2::LEFT_CENTER)
        .margin(Margin::symmetric(10, 4));
    typing(ui, |ui| ui.add_sized(vec2(width, 32.0), text))
}

/// Text that only counts once it makes sense. Until then it waits here.
struct Draft {
    id: Id,
    text: String,
}

impl Draft {
    fn of(ui: &Ui, id: Id, value: &str) -> Self {
        let kept = ui.data(|data| data.get_temp(id));
        Self {
            id,
            text: kept.unwrap_or_else(|| value.into()),
        }
    }

    fn finish(self, ui: &Ui, edit: &Response, value: &mut String, valid: impl Fn(&str) -> bool) {
        let good = valid(&self.text);
        if edit.changed() && good {
            value.clone_from(&self.text);
        }
        // Asked first: egui cannot answer while its data is being changed.
        let done = good && !edit.has_focus();
        ui.data_mut(|data| {
            if done {
                data.remove::<String>(self.id);
            } else {
                data.insert_temp(self.id, self.text);
            }
        });
    }
}

/// Forgets half-typed texts, which would otherwise hide what was changed
/// elsewhere.
pub fn forget_drafts(ctx: &Context) {
    ctx.data_mut(|data| data.remove_by_type::<String>());
}

/// Two times of day such as 22:30, or empty ones.
pub fn hours(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    from: &mut String,
    to: &mut String,
) {
    let title = title.into().0;
    let valid = |text: &str| text.is_empty() || clock::parse_time(text).is_some();
    let id = ui.make_persistent_id(&title);
    let (mut first, mut last) = (
        Draft::of(ui, id.with("from"), from),
        Draft::of(ui, id.with("to"), to),
    );
    let description: Words = if valid(&first.text) && valid(&last.text) {
        description.into()
    } else {
        "Not a time. Use one such as 22:30.".into()
    };
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        let edit = text_box(ui, &mut last.text, "07:00", 90.0)
            .accessible_name(format!("{title}, {}", tr("until")));
        last.finish(ui, &edit, to, valid);
        ui.label(tr("until"));
        let edit = text_box(ui, &mut first.text, "22:00", 90.0)
            .accessible_name(format!("{title}, {}", tr("from")));
        first.finish(ui, &edit, from, valid);
    });
}

/// A key combination, set by pressing it.
pub fn hotkey(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    value: &mut String,
) {
    let title = title.into().0;
    let id = ui.make_persistent_id(&title);
    let mut listening = ui.data(|data| data.get_temp(id)).unwrap_or(false);
    let description: Words = if listening {
        "Hold Ctrl, Alt, Shift or Win and press a letter, digit or function key. Esc cancels."
            .into()
    } else {
        description.into()
    };
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        if !value.is_empty() && !listening {
            let name = format!("{}: {title}", tr("Remove"));
            if icon_button(ui, "\u{E711}", &name).clicked() {
                value.clear();
            }
        }
        let shown = match (listening, value.is_empty()) {
            (true, _) => tr("Press the keys\u{2026}"),
            (false, true) => tr("Not set"),
            (false, false) => value.as_str(),
        };
        let button = ui.add(Button::new(shown).min_size(vec2(150.0, 32.0)));
        let button = button.accessible_name(format!("{title}: {shown}"));
        if listening {
            button.request_focus();
            // Tab and the arrow keys would otherwise go to another control.
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    button.id,
                    EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                );
            });
            if let Some(pressed) = pressed_keys(ui) {
                listening = false;
                if let Some(hotkey) = pressed {
                    *value = hotkey.to_string();
                }
            } else if button.clicked_elsewhere() || !ui.input(|input| input.focused) {
                listening = false;
            }
        } else if button.clicked() {
            listening = true;
        }
    });
    ui.data_mut(|data| data.insert_temp(id, listening));
}

/// Waits for a usable combination. `Some(None)` means that Esc was pressed.
fn pressed_keys(ui: &Ui) -> Option<Option<Hotkey>> {
    ui.input(|input| {
        input.events.iter().find_map(|event| {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return None;
            };
            if *key == Key::Escape {
                return Some(None);
            }
            let mut hotkey = Hotkey::parse(key.name()).ok()??;
            hotkey.ctrl = modifiers.ctrl;
            hotkey.alt = modifiers.alt;
            hotkey.shift = modifiers.shift;
            // The window library doesn't report this one.
            hotkey.win = [VK_LWIN, VK_RWIN]
                .iter()
                .any(|key| unsafe { GetKeyState(i32::from(key.0)) } < 0);
            // A plain letter would no longer be possible to type anywhere.
            let function_key = key.name().len() > 1;
            (function_key || hotkey.ctrl || hotkey.alt || hotkey.win).then_some(Some(hotkey))
        })
    })
}

/// `system` is shown while no colour is set, for colours that may be empty.
pub fn color(
    ui: &mut Ui,
    title: impl Into<Words>,
    description: impl Into<Words>,
    value: &mut String,
    system: Option<&'static str>,
) {
    let title = title.into().0;
    let id = ui.make_persistent_id(&title);
    let valid = |text: &str| (system.is_some() && text.is_empty()) || Color::parse(text).is_some();
    let mut draft = Draft::of(ui, id, value);
    let description: Words = if valid(&draft.text) {
        description.into()
    } else {
        "Not a color. Use #RRGGBB or #AARRGGBB.".into()
    };
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        let current = Color::parse(value).unwrap_or(Color::rgb(0xFF, 0xFF, 0xFF));
        let bytes = [current.r, current.g, current.b, current.a];
        // Grey has no hue. Remembering it keeps the picker from jumping.
        let picked = id.with("picked");
        let mut hsva = ui
            .data(|data| data.get_temp::<Hsva>(picked))
            .filter(|hsva| hsva.to_srgba_unmultiplied() == bytes)
            .unwrap_or_else(|| Hsva::from_srgba_unmultiplied(bytes));
        let swatch = color_edit_button_hsva(ui, &mut hsva, Alpha::OnlyBlend)
            .accessible_name(format!("{}: {title}", tr("Pick a color")));
        // Without a border, white would vanish in light mode.
        let border = ui.visuals().widgets.inactive.bg_stroke;
        ui.painter()
            .rect_stroke(swatch.rect, 4.0, border, StrokeKind::Inside);
        if swatch.changed() {
            let [r, g, b, a] = hsva.to_srgba_unmultiplied();
            *value = Color { a, r, g, b }.to_hex();
            draft.text.clone_from(value);
            ui.data_mut(|data| data.insert_temp(picked, hsva));
        }
        let hint = system.map_or("", |name| tr(name));
        let edit = text_box(ui, &mut draft.text, hint, 130.0).accessible_name(&title);
        draft.finish(ui, &edit, value, valid);
    });
}

/// What happens at a click, an alert and so on.
pub fn action(
    ui: &mut Ui,
    files: &mut Files,
    title: impl Into<Words>,
    description: impl Into<Words>,
    value: &mut Action,
) {
    let title = title.into().0;
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        action_box(ui, CONTROL_WIDTH, &title, value);
    });
    if let Action::Run(what) = value {
        command(
            ui,
            files,
            fill(tr("Run for: {}"), &[&title]),
            "A program, a file or a web address. Text after a program is passed on to it.",
            what,
        );
    }
}

/// Only the list of what can happen.
pub fn action_box(ui: &mut Ui, width: f32, title: &str, value: &mut Action) {
    let running = matches!(value, Action::Run(_));
    let shown = if running {
        tr("Run a program").to_owned()
    } else {
        value.title()
    };
    drop_down(ui, width, title, &shown, |ui| {
        for (option, name) in Action::choices() {
            entry(ui, value, option, tr(name));
        }
        if ui.selectable_label(running, tr("Run a program")).clicked() {
            if !running {
                *value = Action::Run(String::new());
            }
            ui.close();
        }
    });
}

/// A command line, typed or chosen from the files.
pub fn command(
    ui: &mut Ui,
    files: &mut Files,
    title: impl Into<Words>,
    description: impl Into<Words>,
    value: &mut String,
) {
    let title = title.into().0;
    let id = ui.make_persistent_id(("program", &title));
    if let Some(file) = files.answer(id) {
        let file = file.display().to_string();
        *value = if file.contains(' ') {
            format!("\"{file}\"")
        } else {
            file
        };
    }
    row(ui, title.clone(), description, CONTROL_WIDTH, |ui| {
        let name = format!("{}: {title}", tr("Browse"));
        if icon_button(ui, "\u{E8E5}", &name).clicked() {
            files.ask(ui.ctx(), id, Ask::Open("Programs and files", "*.*"));
        }
        let width = ui.available_width();
        text_box(ui, value, "", width).accessible_name(&title);
    });
}

/// Readings to choose from, by what they are about.
pub fn reading_box(
    ui: &mut Ui,
    width: f32,
    title: &str,
    value: &mut Reading,
    fits: impl Fn(Reading) -> bool,
) {
    drop_down(ui, width, title, tr(value.about().title), |ui| {
        for group in Group::ALL {
            let readings = Reading::ALL.iter().copied();
            let mut readings = readings
                .filter(|reading| reading.about().group == group && fits(*reading))
                .peekable();
            if readings.peek().is_some() {
                ui.label(RichText::new(tr(group.title())).small().weak());
            }
            for reading in readings {
                entry(ui, value, reading, tr(reading.about().title));
            }
        }
    });
}

/// A few choices next to each other.
pub fn tabs<T: Clone + PartialEq>(ui: &mut Ui, value: &mut T, options: &[(T, String)]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for (option, name) in options {
            let chosen = value == option;
            let accent = ui.visuals().selection;
            let mut label = RichText::new(name);
            if chosen {
                label = label.color(accent.stroke.color);
            }
            let mut button = Button::new(label).min_size(vec2(0.0, 32.0));
            if chosen {
                button = button.fill(accent.bg_fill);
            }
            let response = ui.add(button);
            response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, chosen, name));
            if response.clicked() {
                *value = option.clone();
            }
        }
    });
}

/// How a message across the page looks.
#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Good,
    Bad,
}

/// A message across the top of the page.
pub fn notice(ui: &mut Ui, tone: Tone, title: impl Into<Words>, lines: &[String]) {
    let visuals = ui.visuals();
    let (color, symbol) = match tone {
        Tone::Good => (visuals.selection.bg_fill, "\u{E946}"),
        Tone::Bad => (visuals.warn_fg_color, "\u{E7BA}"),
    };
    Frame::new()
        .fill(visuals.faint_bg_color)
        .stroke(Stroke::new(1.0, color))
        .corner_radius(4)
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(symbol).font(look::icon(16.0)).color(color));
                ui.vertical(|ui| {
                    ui.label(RichText::new(title.into().0).font(look::semibold(14.0)));
                    for line in lines {
                        ui.label(RichText::new(line).small().weak());
                    }
                });
            });
        });
}
