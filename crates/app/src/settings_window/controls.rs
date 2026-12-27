//! Cards of settings. Each is a row: a title and explanation on the left, a
//! control on the right.

use std::ops::RangeInclusive;

use eframe::egui::color_picker::{color_edit_button_hsva, Alpha};
use eframe::egui::epaint::Hsva;
use eframe::egui::*;

use barometer_core::color::Color;
use barometer_core::hotkey::Hotkey;
use barometer_core::limits::AlertLimits;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_LWIN, VK_RWIN};

use super::look;

pub const CONTROL_WIDTH: f32 = 230.0;

/// Room for a warning and a critical level next to each other.
const LEVELS_WIDTH: f32 = 262.0;
const ROW_PADDING: f32 = 13.0;

/// A box around settings that belong together.
pub fn card(ui: &mut Ui, rows: impl FnOnce(&mut Ui)) {
    let visuals = ui.visuals();
    Frame::new()
        .fill(visuals.faint_bg_color)
        .stroke(visuals.window_stroke)
        .corner_radius(4)
        .inner_margin(Margin::symmetric(16, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            rows(ui);
        });
}

/// One setting. Lines separate it from the others in its card.
pub fn row(
    ui: &mut Ui,
    title: &str,
    description: &str,
    control_width: f32,
    control: impl FnOnce(&mut Ui),
) -> Rect {
    let full = ui.available_width();
    let text_width = (full - control_width - 16.0).max(120.0);
    let lay_out = |text: &str, style: TextStyle, color: Color32| {
        let font = style.resolve(ui.style());
        ui.painter()
            .layout(text.to_owned(), font, color, text_width)
    };
    let visuals = ui.visuals();
    let line = visuals.widgets.noninteractive.bg_stroke;
    let title = lay_out(title, TextStyle::Body, visuals.text_color());
    let details = lay_out(description, TextStyle::Small, visuals.weak_text_color());
    let details_height = if description.is_empty() {
        0.0
    } else {
        details.size().y + 2.0
    };
    let text_height = title.size().y + details_height;
    let first = ui.min_rect().height() < 1.0;
    let height = text_height.max(32.0) + 2.0 * ROW_PADDING;
    let (outer, _) = ui.allocate_exact_size(vec2(full, height), Sense::hover());
    if !first {
        ui.painter()
            .hline(outer.x_range().expand(16.0), outer.top(), line);
    }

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
    outer
}

/// Rows that few people need, folded away until asked for.
pub fn folded(ui: &mut Ui, title: &str, description: &str, rows: impl FnOnce(&mut Ui)) {
    let id = ui.make_persistent_id(title);
    let mut open = ui.data(|data| data.get_temp(id)).unwrap_or(false);
    let header = row(ui, title, description, 32.0, |_| {});
    let area = header.expand2(vec2(16.0, 0.0));
    let response = ui.interact(area, id, Sense::click());
    if response.clicked() {
        open = !open;
        ui.data_mut(|data| data.insert_temp(id, open));
    }
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, open, title));
    let color = if response.hovered() {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    ui.painter().text(
        header.right_center() - vec2(6.0, 0.0),
        Align2::RIGHT_CENTER,
        if open { "\u{E70E}" } else { "\u{E70D}" },
        look::icon(12.0),
        color,
    );
    if response
        .focused_via()
        .is_some_and(|via| via != FocusDirection::None)
    {
        ui.painter().rect_stroke(
            area.shrink(2.0),
            4.0,
            Stroke::new(2.0, ui.visuals().text_color()),
            StrokeKind::Inside,
        );
    }
    if open {
        rows(ui);
    }
}

/// A sentence between the cards, for what is missing and why.
pub fn hint(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).small().weak());
}

/// A warning and a critical level for one kind of reading.
pub fn levels(
    ui: &mut Ui,
    title: &str,
    description: &str,
    limits: &AlertLimits,
    warning: &mut i32,
    critical: &mut i32,
    unit: &str,
) {
    row(ui, title, description, LEVELS_WIDTH, |ui| {
        let range = limits.critical(*warning);
        value_box(ui, 68.0, critical, range, unit).accessible_name(format!("{title}, critical"));
        ui.label("Critical");
        ui.add_space(8.0);
        value_box(ui, 68.0, warning, limits.warning.clone(), unit)
            .accessible_name(format!("{title}, warning"));
        ui.label("Warn");
    });
}
pub fn toggle(ui: &mut Ui, title: &str, description: &str, on: &mut bool) {
    row(ui, title, description, CONTROL_WIDTH, |ui| {
        let (rect, mut response) = ui.allocate_exact_size(vec2(40.0, 20.0), Sense::click());
        if response.clicked() {
            *on = !*on;
            response.mark_changed();
        }
        response.widget_info(|| WidgetInfo::selected(Role::Switch, ui.is_enabled(), *on, title));
        let moved = ui.ctx().animate_bool_responsive(response.id, *on);
        let visuals = ui.visuals();
        let text = visuals.text_color();
        let outline = visuals.weak_text_color();
        let (fill, knob, border) = if *on {
            let selection = visuals.selection;
            (selection.bg_fill, selection.stroke.color, selection.bg_fill)
        } else {
            (visuals.widgets.inactive.bg_fill, outline, outline)
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            10.0,
            fill,
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
        let x = lerp((rect.left() + 10.0)..=(rect.right() - 10.0), moved);
        let radius = if response.hovered() { 7.0 } else { 6.0 };
        painter.circle_filled(pos2(x, rect.center().y), radius, knob);
        focus_ring(ui, &response, 12.0);
        ui.label(RichText::new(if *on { "On" } else { "Off" }).color(text));
    });
}

/// Shows where the keyboard is, as Windows does.
pub fn focus_ring(ui: &Ui, response: &Response, radius: f32) {
    let direction = response.focused_via();
    if direction.is_some_and(|direction| direction != FocusDirection::None) {
        ui.painter().rect_stroke(
            response.rect.expand(3.0),
            radius,
            Stroke::new(2.0, ui.visuals().text_color()),
            StrokeKind::Inside,
        );
    }
}

pub fn number(
    ui: &mut Ui,
    title: &str,
    description: &str,
    value: &mut i32,
    range: RangeInclusive<i32>,
    unit: &str,
) {
    row(ui, title, description, CONTROL_WIDTH, |ui| {
        let symbol = |text: &str| Button::new(RichText::new(text).font(look::icon(12.0)));
        let size = vec2(32.0, 32.0);
        let more = ui
            .add_enabled_ui(*value < *range.end(), |ui| {
                ui.add_sized(size, symbol("\u{E710}"))
            })
            .inner;
        if named(more, "Increase", title).clicked() {
            *value += 1;
        }
        let less = ui
            .add_enabled_ui(*value > *range.start(), |ui| {
                ui.add_sized(size, symbol("\u{E738}"))
            })
            .inner;
        if named(less, "Decrease", title).clicked() {
            *value -= 1;
        }
        value_box(ui, 92.0, value, range, unit).accessible_name(title);
    });
}

fn value_box(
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

fn named(response: Response, action: &str, title: &str) -> Response {
    response.accessible_name(format!("{action} {}", title.to_lowercase()))
}

pub fn slider(
    ui: &mut Ui,
    title: &str,
    description: &str,
    value: &mut i32,
    range: RangeInclusive<i32>,
    unit: &str,
) {
    row(ui, title, description, CONTROL_WIDTH, |ui| {
        // Added from right to left, so the box comes before the slider.
        value_box(ui, 68.0, value, range.clone(), unit)
            .accessible_name(format!("{title}, exact value"));
        ui.add(Slider::new(value, range).show_value(false))
            .accessible_name(title);
    });
}

pub fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    title: &str,
    description: &str,
    value: &mut T,
    options: &[(T, &str)],
) {
    let shown = options
        .iter()
        .find(|(option, _)| option == value)
        .map_or("", |(_, name)| name);
    drop_down(ui, title, description, shown, |ui| {
        for (option, name) in options {
            entry(ui, value, *option, name);
        }
    });
}

/// One line of a list. Also closes it when chosen with the keyboard, which
/// egui only does for the mouse.
fn entry<T: PartialEq>(ui: &mut Ui, value: &mut T, option: T, name: &str) {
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
    title: &str,
    description: &str,
    value: &mut String,
    options: &[String],
    automatic: Option<&str>,
) {
    let shown = match automatic {
        Some(name) if value.is_empty() => name.to_owned(),
        _ => value.clone(),
    };
    drop_down(ui, title, description, &shown, |ui| {
        if let Some(name) = automatic {
            entry(ui, value, String::new(), name);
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

fn drop_down(
    ui: &mut Ui,
    title: &str,
    description: &str,
    shown: &str,
    contents: impl FnOnce(&mut Ui),
) {
    row(ui, title, description, CONTROL_WIDTH, |ui| {
        ComboBox::from_id_salt(title)
            .width(CONTROL_WIDTH)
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
    });
}

pub fn text(ui: &mut Ui, title: &str, description: &str, value: &mut String, hint: &str) {
    row(ui, title, description, CONTROL_WIDTH, |ui| {
        text_box(ui, value, hint, CONTROL_WIDTH).accessible_name(title);
    });
}

fn text_box(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    let text = TextEdit::singleline(value)
        .hint_text(hint.to_owned())
        .align(Align2::LEFT_CENTER)
        .margin(Margin::symmetric(10, 4));
    typing(ui, |ui| ui.add_sized(vec2(width, 32.0), text))
}

/// A key combination, set by pressing it.
pub fn hotkey(ui: &mut Ui, title: &str, description: &str, value: &mut String) {
    let id = ui.make_persistent_id(title);
    let mut listening = ui.data(|data| data.get_temp(id)).unwrap_or(false);
    let prompt = "Hold Ctrl, Alt, Shift or Win and press a letter, digit or function key. Esc \
                  cancels.";
    let description = if listening { prompt } else { description };
    row(ui, title, description, CONTROL_WIDTH, |ui| {
        if !value.is_empty() && !listening {
            let symbol = Button::new(RichText::new("\u{E711}").font(look::icon(12.0)));
            let clear = ui.add_sized(vec2(32.0, 32.0), symbol);
            if named(clear, "Remove", title).clicked() {
                value.clear();
            }
        }
        let shown = match (listening, value.is_empty()) {
            (true, _) => "Press the keys\u{2026}",
            (false, true) => "Not set",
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
    title: &str,
    description: &str,
    value: &mut String,
    system: Option<&str>,
) {
    let id = ui.make_persistent_id(title);
    let valid = |text: &str| (system.is_some() && text.is_empty()) || Color::parse(text).is_some();
    // What is being typed. The setting only changes once that is a colour.
    let mut typed: String = ui
        .data(|data| data.get_temp(id))
        .unwrap_or_else(|| value.clone());
    let problem = "Not a color. Use #RRGGBB or #AARRGGBB.";
    let description = if valid(&typed) { description } else { problem };
    row(ui, title, description, CONTROL_WIDTH, |ui| {
        let current = Color::parse(value).unwrap_or(Color::rgb(0xFF, 0xFF, 0xFF));
        let bytes = [current.r, current.g, current.b, current.a];
        // Grey has no hue. Remembering it keeps the picker from jumping.
        let picked = id.with("picked");
        let mut hsva = ui
            .data(|data| data.get_temp::<Hsva>(picked))
            .filter(|hsva| hsva.to_srgba_unmultiplied() == bytes)
            .unwrap_or_else(|| Hsva::from_srgba_unmultiplied(bytes));
        let swatch = color_edit_button_hsva(ui, &mut hsva, Alpha::OnlyBlend)
            .accessible_name(format!("Pick {}", title.to_lowercase()));
        // Without a border, white would vanish in light mode.
        let border = ui.visuals().widgets.inactive.bg_stroke;
        ui.painter()
            .rect_stroke(swatch.rect, 4.0, border, StrokeKind::Inside);
        if swatch.changed() {
            let [r, g, b, a] = hsva.to_srgba_unmultiplied();
            *value = Color { a, r, g, b }.to_hex();
            typed.clone_from(value);
            ui.data_mut(|data| data.insert_temp(picked, hsva));
        }
        let hint = system.unwrap_or_default();
        let edit = text_box(ui, &mut typed, hint, 130.0).accessible_name(title);
        if edit.changed() && valid(&typed) {
            value.clone_from(&typed);
        }
        // Asked first: egui cannot answer while its data is being changed.
        let done = valid(&typed) && !edit.has_focus();
        ui.data_mut(|data| {
            if done {
                data.remove::<String>(id);
            } else {
                data.insert_temp(id, typed);
            }
        });
    });
}

/// A message across the top of the page.
pub fn notice(ui: &mut Ui, title: &str, lines: &[String]) {
    let visuals = ui.visuals();
    let warning = visuals.warn_fg_color;
    Frame::new()
        .fill(visuals.faint_bg_color)
        .stroke(Stroke::new(1.0, warning))
        .corner_radius(4)
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.label(
                    RichText::new("\u{E7BA}")
                        .font(look::icon(16.0))
                        .color(warning),
                );
                ui.vertical(|ui| {
                    ui.label(RichText::new(title).font(look::semibold(14.0)));
                    for line in lines {
                        ui.label(RichText::new(line).small().weak());
                    }
                });
            });
        });
}
