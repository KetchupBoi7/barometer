//! What clicks, hotkeys, alerts and the menu can start.

use std::path::PathBuf;
use std::time::Instant;

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::POINT;
use windows::Win32::Media::Audio::{eCapture, eRender};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SW_SHOWNORMAL};

use barometer_core::action::{split_command, Action};
use barometer_core::config::{Config, Scope};

use super::{Notify, Order, Widget, FIRST_VIEW, RELOAD};
use crate::awake::Awake;
use crate::library::PowerMode;
use crate::panel::Shown;
use crate::sensors::pc;
use crate::{black, log, note, settings_window, store};

/// Does something slow on a thread of its own.
pub fn apart(action: impl FnOnce() -> Result<()> + Send + 'static) {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if let Err(error) = action() {
            note!("that didn't work: {error}");
        }
    });
}

/// Starts a program, or opens a file or an address.
pub fn run_command(command: &str) -> Result<()> {
    let expanded = expand(command);
    let (file, words) = split_command(&expanded);
    let none = PCWSTR::null();
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(file),
            &HSTRING::from(words),
            none,
            SW_SHOWNORMAL,
        )
    };
    // Not a real handle: a small number is an error.
    if result.0 as usize <= 32 {
        note!("'{file}' could not be started ({})", result.0 as usize);
    }
    Ok(())
}

/// Puts the values in place of names such as `%APPDATA%`.
fn expand(text: &str) -> String {
    let mut buffer = vec![0u16; 4096];
    let length = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(text), Some(&mut buffer)) };
    match length as usize {
        0 => text.into(),
        length if length > buffer.len() => text.into(),
        length => String::from_utf16_lossy(&buffer[..length - 1]),
    }
}

impl Widget {
    pub fn obey(&mut self, order: Order) -> Result<()> {
        log!("order: {order:?}");
        match order {
            Order::Do(action) => self.perform(&action, None),
            Order::ShowView(view) => self.show_view("", view),
            Order::UseProfile(name) => {
                self.chosen_profile.clone_from(&name);
                let path: PathBuf = self.path.clone();
                std::thread::spawn(move || {
                    let _ = store::change_notes(&path, |notes| notes.profile = name);
                });
                self.recompute()?;
                self.refresh()
            }
        }
    }

    /// `index` is the widget that was clicked, if any.
    pub fn perform(&mut self, action: &Action, index: Option<usize>) -> Result<()> {
        let name = index.map_or(String::new(), |index| self.views[index].name.clone());
        match action {
            Action::Nothing => {}
            Action::Details => {
                let clicked = index.is_some();
                let index = index.unwrap_or(0);
                if self.mouse.details.take().is_some() {
                    self.panel.hide();
                    self.tell_worker();
                } else if clicked && std::mem::take(&mut self.mouse.closes) {
                    // This click has closed it already.
                } else if index < self.views.len() {
                    self.mouse.resting = None;
                    self.mouse.details = Some(self.views[index].window.0 as isize);
                    self.show_panel(index, true, true);
                    self.tell_worker();
                }
            }
            Action::Menu => {
                let mut point = POINT::default();
                let _ = unsafe { GetCursorPos(&mut point) };
                self.tray.menu(point);
            }
            Action::Settings => {
                let path = self.path.clone();
                apart(move || {
                    if let Err(error) = settings_window::open(&path, None) {
                        note!("the settings could not open: {error}");
                    }
                    Ok(())
                });
            }
            Action::NextView | Action::PreviousView => {
                let count = self.settings_of(&name).view_count();
                let now = self.shown_views.get(&name).copied().unwrap_or(0);
                let by = if *action == Action::NextView {
                    1
                } else {
                    count - 1
                };
                return self.show_view(&name, (now + by) % count);
            }
            Action::Toggle => {
                self.hidden = !self.hidden;
                self.report();
                return self.draw_all();
            }
            Action::Move => return self.start_moving(index),
            Action::TaskManager => apart(|| run_command("taskmgr.exe")),
            Action::PowerMode => apart(|| {
                if let Some(mode) = PowerMode::now() {
                    mode.next().set();
                }
                Ok(())
            }),
            Action::Efficiency => set_power(PowerMode::Efficiency),
            Action::Balanced => set_power(PowerMode::Balanced),
            Action::Performance => set_power(PowerMode::Performance),
            Action::MuteMicrophone => apart(|| pc::toggle_mute(eCapture).map(|_| ())),
            Action::MuteSound => apart(|| pc::toggle_mute(eRender).map(|_| ())),
            Action::PlayPause => apart(|| pc::play_or_pause().map(|_| ())),
            Action::Snooze => {
                let now = Instant::now();
                let minutes = if self.engine.snoozed(now) {
                    0
                } else {
                    self.settings.snooze_minutes
                };
                self.engine.snooze(now, minutes);
                self.report();
            }
            Action::ResetRecords => {
                self.state.clear_stats();
                self.update_panel();
                return self.refresh();
            }
            Action::Awake => return self.switch_awake(),
            Action::BlackScreens => {
                black::toggle(self.settings.black_off);
                self.hold_awake();
            }
            Action::Run(command) => {
                let command = command.clone();
                apart(move || run_command(&command));
            }
        }
        Ok(())
    }

    fn switch_awake(&mut self) -> Result<()> {
        let wanted = !self.settings.keep_awake;
        let scope = self.scope_of("", "", &["keepAwake"]);
        let keep = move |config: &mut Config| {
            let mut settings = config.settings(std::slice::from_ref(&scope), None);
            settings.keep_awake = wanted;
            config.store(&scope, &settings);
        };
        keep(&mut self.config);
        let path = self.path.clone();
        let notify = Notify(self.control.0 as isize);
        // The disk could be slow, and this thread must not wait.
        std::thread::spawn(move || {
            if let Err(error) = store::change(&path, keep) {
                note!("keeping awake could not be saved: {error}");
            }
            notify.post(RELOAD);
        });
        self.take_effect()
    }

    /// Lets Windows sleep or not, as the settings say now.
    pub fn hold_awake(&mut self) {
        let settings = &self.settings;
        let wanted = match (settings.keep_awake, settings.keep_screens_on) {
            (false, _) => Awake::No,
            // Otherwise they could not be switched off.
            (true, true) if !(settings.black_off && black::is_on()) => Awake::Screens,
            (true, _) => Awake::Pc,
        };
        self.awake.hold(wanted);
        self.state.awake = wanted != Awake::No;
    }

    fn show_view(&mut self, name: &str, view: usize) -> Result<()> {
        if view == 0 {
            self.shown_views.remove(name);
        } else {
            self.shown_views.insert(name.into(), view);
        }
        let reset = self.settings.view_reset;
        if self.shown_views.is_empty() || reset == 0 {
            self.stop_timer(FIRST_VIEW);
        } else {
            self.start_timer(FIRST_VIEW, reset as u32 * 1000);
        }
        self.adjust_views();
        self.tell_worker();
        self.update_panel();
        self.refresh()
    }

    /// Shows the details beside a widget. With `opens` unset, nothing happens
    /// if the user has closed them.
    pub fn show_panel(&mut self, index: usize, big: bool, opens: bool) {
        let view = &self.views[index];
        if !view.is_shown() {
            return;
        }
        let monitor = view.ground.monitor();
        let mut settings = view.settings.clone();
        // It has a background of its own, where other colours may not show.
        settings.text_color.clear();
        settings.adaptive_colors = true;
        settings.text_outline = false;
        let shown = Shown {
            details: self.state.details(&settings, big, Instant::now()),
            anchor: view.area(),
            bounds: monitor.bounds,
            work: monitor.work,
            scale: self.scale_of(index),
            theme: self.theme,
            settings,
        };
        if opens {
            self.panel.open(shown);
        } else {
            self.panel.update(shown);
        }
    }

    /// Brings an open panel up to date.
    pub fn update_panel(&mut self) {
        let open = self.mouse.details.or(self.mouse.resting);
        let big = self.mouse.details.is_some();
        let window = |view: &super::View| Some(view.window.0 as isize) == open;
        if let Some(index) = self.views.iter().position(window) {
            self.show_panel(index, big, false);
        } else if open.is_some() {
            self.mouse.details = None;
            self.mouse.resting = None;
            self.panel.hide();
        }
    }

    /// Where a change made with the mouse belongs: to the part of the settings
    /// that decides it now.
    pub fn scope_of(&self, name: &str, monitor: &str, keys: &[&str]) -> Scope {
        let own = if name.is_empty() {
            Scope::Monitor(monitor.into())
        } else {
            Scope::Widget(name.into())
        };
        let profile = Scope::Profile(self.profile.clone());
        if self.config.sets(&profile, keys) {
            profile
        } else if !name.is_empty() || self.config.sets(&own, keys) {
            own
        } else {
            Scope::Everything
        }
    }
}

fn set_power(mode: PowerMode) {
    apart(move || {
        if !mode.set() {
            note!("Windows didn't change the power mode");
        }
        Ok(())
    });
}
