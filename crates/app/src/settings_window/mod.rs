//! The settings window.
//!
//! It runs as its own process, so the widget doesn't carry its size around.
//! Changes are saved as they are made, and a running widget picks them up.

mod controls;
mod look;
mod pages;
mod preview;
mod updater;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::*;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR};
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::settings::{Settings, TemperatureSource};

use crate::{icon, sensors, startup, store, update, widget};
use pages::{Page, Surroundings};
use preview::Preview;
use updater::{Stage, Updater};

const TITLE: &str = "barometer settings";
/// Holding a slider changes a value many times a second.
const SAVE_DELAY: Duration = Duration::from_millis(200);

fn find() -> Option<HWND> {
    // The class is what the window library calls all of its windows.
    unsafe { FindWindowW(w!("Window Class"), w!("barometer settings")) }.ok()
}

/// Brings an open settings window to the front.
fn focus_existing() -> bool {
    let Some(window) = find() else { return false };
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
    true
}

/// Shows the settings window, starting its process if needed.
pub fn open(config: &Path) -> std::io::Result<()> {
    if focus_existing() {
        return Ok(());
    }
    let child = Command::new(std::env::current_exe()?)
        .arg("--settings")
        .arg("--config")
        .arg(config)
        .spawn()?;
    // Otherwise the new window could open behind the one in use.
    let _ = unsafe { AllowSetForegroundWindow(child.id()) };
    Ok(())
}

/// Runs the window in this process until it is closed.
pub fn run(config: PathBuf) -> Result<(), String> {
    if focus_existing() {
        return Ok(());
    }
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let updated = Arc::new(AtomicBool::new(false));
    let window = (config.clone(), program.clone(), updated.clone());
    const ICON_SIZE: u32 = 64;
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([940.0, 680.0])
            .with_min_inner_size([680.0, 400.0])
            .with_icon(IconData {
                rgba: icon::rgba(ICON_SIZE),
                width: ICON_SIZE,
                height: ICON_SIZE,
            }),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        options,
        Box::new(|creation| {
            if !look::apply(&creation.egui_ctx) {
                return Err("Windows' own fonts could not be read".into());
            }
            let (config, program, updated) = window;
            let window = Window::new(config, program, updated, &creation.egui_ctx);
            Ok(Box::new(window))
        }),
    )
    .map_err(|error| error.to_string())?;
    if updated.load(Ordering::Relaxed) {
        update::restart(&program, &config)
            .map_err(|error| format!("The new version could not be started: {error}"))?;
    }
    Ok(())
}

/// Lists that take a moment to collect.
#[derive(Default)]
struct Lists {
    fonts: Vec<String>,
    graphics_cards: Vec<String>,
}

struct Window {
    config: PathBuf,
    settings: Settings,
    page: Page,
    preview: Preview,
    /// What to go back to when temperatures are shown again.
    last_source: TemperatureSource,
    starts_with_windows: bool,
    updater: Updater,
    /// Tells `run` to start the new version once this window is gone.
    updated: Arc<AtomicBool>,
    confirm_reset: bool,
    surroundings: Surroundings,
    lists: Lists,
    incoming_lists: Receiver<Lists>,
    /// What was wrong with the settings file when it was opened.
    problems: Vec<String>,
    /// The file still holds something that saving would lose.
    needs_backup: bool,
    save_error: Option<String>,
    unsaved_since: Option<Instant>,
    was_focused: bool,
    dark_title_bar: Option<bool>,
}

impl Window {
    fn new(config: PathBuf, program: PathBuf, updated: Arc<AtomicBool>, ctx: &Context) -> Self {
        let (settings, problems) = store::load(&config);
        let (sender, incoming_lists) = mpsc::channel();
        let preview = Preview::new(&settings, ctx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(Lists {
                fonts: installed_fonts().unwrap_or_default(),
                graphics_cards: sensors::graphics_cards(),
            });
            ctx.request_repaint();
        });
        Self {
            starts_with_windows: startup::enabled(&config),
            config,
            settings,
            page: Page::Content,
            preview,
            last_source: TemperatureSource::Auto,
            updater: Updater::new(program),
            updated,
            confirm_reset: false,
            surroundings: Surroundings::default(),
            lists: Lists::default(),
            incoming_lists,
            needs_backup: !problems.is_empty(),
            problems,
            save_error: None,
            unsaved_since: None,
            was_focused: true,
            dark_title_bar: None,
        }
    }

    fn save(&mut self) {
        if self.unsaved_since.take().is_none() {
            return;
        }
        self.preview.follow(&self.settings);
        if std::mem::take(&mut self.needs_backup) {
            match store::back_up(&self.config) {
                Ok(copy) => {
                    self.problems = vec![format!("The old file is kept as {}", copy.display())]
                }
                Err(error) => {
                    // Saving would destroy what could not be read.
                    self.needs_backup = true;
                    self.save_error = Some(format!("Could not back up the old file: {error}"));
                    return;
                }
            }
        }
        match store::save(&self.config, &self.settings) {
            Ok(()) => {
                self.save_error = None;
                // Drops positions that this change replaced, even if no widget
                // is running to do so.
                store::load_positions(&self.config, &self.settings);
                widget::notify_saved();
            }
            Err(error) => self.save_error = Some(error.to_string()),
        }
    }

    /// Paints the title bar like the rest of the window.
    fn match_title_bar(&mut self, ctx: &Context) {
        let dark = ctx.theme() == Theme::Dark;
        if self.dark_title_bar == Some(dark) {
            return;
        }
        let Some(window) = find() else { return };
        let color = look::background(dark);
        let value = u32::from_le_bytes([color.r(), color.g(), color.b(), 0]);
        let size = std::mem::size_of_val(&value) as u32;
        // Windows 10 doesn't have this, and simply keeps its own colour.
        let _ = unsafe {
            DwmSetWindowAttribute(window, DWMWA_CAPTION_COLOR, (&raw const value).cast(), size)
        };
        self.dark_title_bar = Some(dark);
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.match_title_bar(&ctx);
        if let Ok(lists) = self.incoming_lists.try_recv() {
            self.lists = lists;
        }
        self.updater.follow();
        if self.updater.stage == Stage::Installed && !self.updated.swap(true, Ordering::Relaxed) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        let focused = ctx.input(|input| input.focused);
        if focused && !self.was_focused {
            // The tray menu or Task Manager may have changed it.
            self.starts_with_windows = startup::enabled(&self.config);
        }
        self.was_focused = focused;

        let before = self.settings.clone();
        let fill = ui.visuals().panel_fill;
        Panel::left("navigation")
            .resizable(false)
            .exact_size(212.0)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(fill)
                    .inner_margin(Margin::symmetric(8, 12)),
            )
            .show(ui, |ui| self.navigation(ui));
        CentralPanel::default()
            .frame(Frame::new().fill(fill).inner_margin(Margin {
                left: 20,
                ..Margin::ZERO
            }))
            .show(ui, |ui| self.page(ui));
        if self.settings != before {
            self.settings.sanitize();
            self.unsaved_since.get_or_insert_with(Instant::now);
        }
        if let Some(since) = self.unsaved_since {
            match SAVE_DELAY.checked_sub(since.elapsed()) {
                Some(rest) if !rest.is_zero() => ctx.request_repaint_after(rest),
                _ => self.save(),
            }
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.save();
        self.updater.finish();
    }
}

fn installed_fonts() -> windows::core::Result<Vec<String>> {
    let mut names = Vec::new();
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut collection = None;
        factory.GetSystemFontCollection(&mut collection, false)?;
        let Some(collection) = collection else {
            return Ok(names);
        };
        for index in 0..collection.GetFontFamilyCount() {
            let localized = collection.GetFontFamily(index)?.GetFamilyNames()?;
            let (mut at, mut exists) = Default::default();
            localized.FindLocaleName(w!("en-us"), &mut at, &mut exists)?;
            let at = if exists.as_bool() { at } else { 0 };
            let mut name = vec![0; localized.GetStringLength(at)? as usize + 1];
            localized.GetString(at, &mut name)?;
            names.push(PCWSTR(name.as_ptr()).to_string().unwrap_or_default());
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_default_font() {
        let fonts = installed_fonts().unwrap();
        assert!(fonts.iter().any(|name| name.starts_with("Segoe UI")));
    }
}
