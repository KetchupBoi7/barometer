//! The settings window.
//!
//! It runs as its own process, so the widget doesn't carry its size around.
//! Changes are saved as they are made, and a running widget picks them up.

#[cfg(test)]
mod canvas;
mod controls;
mod files;
mod look;
mod pages;
mod preview;
#[cfg(test)]
mod tests;
mod updater;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::*;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR};
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::config::{self, Config, Scope};
use barometer_core::lang::{self, fill, tr};
use barometer_core::programs::Found;
use barometer_core::settings::{Settings, TemperatureSource};

use crate::sensors::{self, battery, disks, network, others};
use crate::{icon, instance, startup, store, update, voice, widget};
use files::Files;
use pages::{Page, Pages};
use preview::{Gallery, Preview};
use updater::{Stage, Updater};

/// Holding a slider changes a value many times a second.
const SAVE_DELAY: Duration = Duration::from_millis(200);
/// How often to look for what other programs changed.
const LOOK_AGAIN: Duration = Duration::from_millis(500);
/// Enough to get back from any experiment.
const MOST_STEPS: usize = 200;
/// Tells an open window which page it should show.
const PAGE: PCWSTR = w!("BarometerPage");

fn find(config: &Path) -> Option<HWND> {
    // The class is what the window library calls all of its windows.
    let title = HSTRING::from(instance::settings_title(config));
    unsafe { FindWindowW(w!("Window Class"), &title) }.ok()
}

/// Brings an open settings window to the front.
fn focus_existing(config: &Path, page: Option<&str>) -> bool {
    let Some(window) = find(config) else {
        return false;
    };
    unsafe {
        if let Some(page) = page.and_then(Page::named) {
            // Zero would mean that there is none.
            let page = HANDLE((page as usize + 1) as _);
            let _ = SetPropW(window, PAGE, Some(page));
        }
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
    true
}

/// Shows the settings window, starting its process if needed.
pub fn open(config: &Path, page: Option<&str>) -> std::io::Result<()> {
    if focus_existing(config, page) {
        return Ok(());
    }
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("--settings").arg("--config").arg(config);
    if let Some(page) = page {
        command.arg("--page").arg(page);
    }
    let child = command.spawn()?;
    // Otherwise the new window could open behind the one in use.
    let _ = unsafe { AllowSetForegroundWindow(child.id()) };
    Ok(())
}

/// Closes an open settings window and waits until it is gone.
pub fn close(config: &Path) {
    const PATIENCE: Duration = Duration::from_secs(5);
    let started = Instant::now();
    while let Some(window) = find(config).filter(|_| started.elapsed() < PATIENCE) {
        let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Runs the window in this process until it is closed.
pub fn run(config: PathBuf, page: Option<String>) -> Result<(), String> {
    if focus_existing(&config, page.as_deref()) {
        return Ok(());
    }
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let updated = Arc::new(AtomicBool::new(false));
    let title = instance::settings_title(&config);
    let start = Start {
        config: config.clone(),
        page: page.as_deref().and_then(Page::named),
        program: program.clone(),
        updated: updated.clone(),
    };
    const ICON_SIZE: u32 = 64;
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title(&title)
            .with_inner_size([980.0, 720.0])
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
        &title,
        options,
        Box::new(|creation| {
            if !look::apply(&creation.egui_ctx) {
                return Err("Windows' own fonts could not be read".into());
            }
            Ok(Box::new(Window::new(start, &creation.egui_ctx)))
        }),
    )
    .map_err(|error| match error {
        // Some virtual machines and remote connections have nothing like it.
        eframe::Error::Glutin(_)
        | eframe::Error::NoGlutinConfigs(..)
        | eframe::Error::OpenGL(_) => fill(
            tr("This window needs OpenGL 2, which Windows' own graphics drivers don't have. The driver from the maker of the graphics card brings it. Until then, the settings can be changed in {}"),
            &[&config.display().to_string()],
        ),
        other => other.to_string(),
    })?;
    if updated.load(Ordering::Relaxed) {
        update::restart(&program, &config).map_err(|error| {
            let problem = tr("The new version could not be started: {}");
            fill(problem, &[&error.to_string()])
        })?;
    }
    Ok(())
}

struct Start {
    config: PathBuf,
    page: Option<Page>,
    program: PathBuf,
    /// Tells `run` to start the new version once this window is gone.
    updated: Arc<AtomicBool>,
}

/// Lists that take a moment to collect.
#[derive(Default)]
struct Lists {
    fonts: Vec<String>,
    graphics_cards: Vec<String>,
    drives: Vec<String>,
    /// The names of network adapters.
    adapters: Vec<String>,
    /// Mice, headsets and so on that have a battery.
    devices: Vec<String>,
    /// Programs that share their sensors with others, and run.
    programs: Vec<String>,
    /// Their sensors.
    sensors: Vec<Found>,
}

impl Lists {
    /// Everything but the fonts, which don't change that often.
    fn collect(fonts: Vec<String>) -> Self {
        let adapters = network::adapters().into_iter();
        let adapters = adapters.filter(|adapter| adapter.up || adapter.physical);
        let mut lists = Self {
            fonts,
            graphics_cards: sensors::graphics_cards(),
            drives: disks::drives(),
            adapters: adapters.map(|adapter| adapter.name).collect(),
            devices: battery::devices().into_iter().map(|d| d.name).collect(),
            programs: others::running(),
            sensors: others::every_sensor(),
        };
        lists.adapters.sort();
        lists.adapters.dedup();
        lists
    }
}

struct Window {
    /// The settings file.
    path: PathBuf,
    config: Config,
    /// What the file holds, and when it was last changed.
    saved: (Config, Option<SystemTime>),
    done: Vec<Config>,
    undone: Vec<Config>,
    /// Which part of the file the pages change, if they can choose.
    scope: Scope,
    /// What counts for that part. This is what the pages change.
    settings: Settings,
    page: Page,
    search: String,
    preview: Preview,
    gallery: Gallery,
    /// What only one page needs.
    pages: Pages,
    files: Files,
    /// What to go back to when temperatures are shown again.
    last_source: TemperatureSource,
    starts_with_windows: bool,
    updater: Updater,
    updated: Arc<AtomicBool>,
    lists: Lists,
    incoming_lists: Option<Receiver<Lists>>,
    /// What was wrong with the settings file when it was opened.
    problems: Vec<String>,
    /// The file still holds something that saving would lose.
    needs_backup: bool,
    save_error: Option<String>,
    unsaved_since: Option<Instant>,
    looked: Instant,
    was_focused: bool,
    title_bar: Option<Color32>,
}

fn changed_at(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

impl Window {
    fn new(start: Start, ctx: &Context) -> Self {
        let path = start.config;
        let (config, problems) = store::load(&path);
        lang::choose(voice::language(config.base.language));
        let settings = config.base.clone();
        let mut window = Self {
            starts_with_windows: startup::enabled(&path),
            saved: (config.clone(), changed_at(&path)),
            config,
            done: Vec::new(),
            undone: Vec::new(),
            scope: Scope::Everything,
            page: start.page.unwrap_or_default(),
            search: String::new(),
            preview: Preview::new(&settings, ctx),
            settings,
            gallery: Gallery::new(),
            pages: Pages::default(),
            files: Files::new(path.clone()),
            last_source: TemperatureSource::Auto,
            updater: Updater::new(start.program, path.clone()),
            updated: start.updated,
            lists: Lists::default(),
            incoming_lists: None,
            needs_backup: !problems.is_empty(),
            problems,
            save_error: None,
            unsaved_since: None,
            looked: Instant::now(),
            was_focused: true,
            title_bar: None,
            path,
        };
        window.collect_lists(ctx);
        window
    }

    /// Looks again what there is to choose from.
    fn collect_lists(&mut self, ctx: &Context) {
        if self.incoming_lists.is_some() {
            return;
        }
        let (sender, lists) = mpsc::channel();
        let ctx = ctx.clone();
        let mut fonts = self.lists.fonts.clone();
        std::thread::spawn(move || {
            if fonts.is_empty() {
                fonts = installed_fonts().unwrap_or_default();
            }
            let _ = sender.send(Lists::collect(fonts));
            ctx.request_repaint();
        });
        self.incoming_lists = Some(lists);
    }

    /// The part of the file that a page changes.
    fn part(&self) -> Scope {
        if self.search.is_empty() && self.page.can_change(&self.scope) {
            self.scope.clone()
        } else {
            Scope::Everything
        }
    }

    /// Whether this setting can be chosen for the current part.
    fn may_set(&self, key: &str) -> bool {
        config::allowed(&self.part(), key)
    }

    /// Takes the settings of the current part from the file's content again.
    fn reselect(&mut self) {
        let gone = match &self.scope {
            Scope::Widget(name) => !self.config.widgets.iter().any(|w| w.name == *name),
            Scope::Profile(name) => self.config.profile(name).is_none(),
            _ => false,
        };
        if gone {
            self.scope = Scope::Everything;
        }
        self.settings = self.config.settings(&[self.part()], None);
    }

    fn go_to(&mut self, page: Page) {
        self.page = page;
        self.pages.confirm_reset = false;
        self.search.clear();
        self.reselect();
    }

    /// Lets the pages change another part of the file.
    fn choose_scope(&mut self, ctx: &Context, scope: Scope) {
        self.save();
        self.scope = scope;
        self.pages.forget_choices();
        self.reselect();
        controls::forget_drafts(ctx);
        self.preview.follow(&self.settings);
    }

    /// Takes over a whole file's content at once.
    fn replace(&mut self, ctx: &Context, config: Config) {
        self.config = config;
        self.pages.forget_choices();
        self.reselect();
        controls::forget_drafts(ctx);
        self.unsaved_since.get_or_insert_with(Instant::now);
    }

    fn undo(&mut self, ctx: &Context) {
        self.save();
        if let Some(config) = self.done.pop() {
            self.undone.push(self.config.clone());
            self.step(ctx, config);
        }
    }

    fn redo(&mut self, ctx: &Context) {
        self.save();
        if let Some(config) = self.undone.pop() {
            self.done.push(self.config.clone());
            self.step(ctx, config);
        }
    }

    fn step(&mut self, ctx: &Context, config: Config) {
        self.replace(ctx, config);
        // Going back isn't something new to go back from.
        self.saved.0 = self.config.clone();
        self.save();
    }

    fn save(&mut self) {
        if self.unsaved_since.take().is_none() {
            return;
        }
        self.preview.follow(&self.settings);
        lang::choose(voice::language(self.config.base.language));
        if std::mem::take(&mut self.needs_backup) {
            match store::back_up(&self.path) {
                Ok(copy) => {
                    let kept = tr("The old file is kept as {}");
                    self.problems = vec![fill(kept, &[&copy.display().to_string()])];
                }
                Err(error) => {
                    // Saving would destroy what could not be read.
                    self.needs_backup = true;
                    let problem = tr("The old file could not be backed up: {}");
                    self.save_error = Some(fill(problem, &[&error.to_string()]));
                    return;
                }
            }
        }
        match store::save(&self.path, &self.config) {
            Ok(()) => {
                self.save_error = None;
                if self.saved.0 != self.config {
                    let before = std::mem::replace(&mut self.saved.0, self.config.clone());
                    self.done.push(before);
                    self.undone.clear();
                    let extra = self.done.len().saturating_sub(MOST_STEPS);
                    self.done.drain(..extra);
                }
                self.saved.1 = changed_at(&self.path);
                // Drops places that this change replaced, even if no widget is
                // running to do so.
                store::load_places(&self.path, &self.config);
                widget::notify_saved(&self.path);
            }
            Err(error) => self.save_error = Some(error.to_string()),
        }
    }

    /// Takes over what the widget, its menu, a command or an editor changed
    /// meanwhile.
    fn look_at_file(&mut self, ctx: &Context) {
        if self.looked.elapsed() < LOOK_AGAIN {
            return;
        }
        self.looked = Instant::now();
        let changed = changed_at(&self.path);
        if self.unsaved_since.is_some() || changed == self.saved.1 {
            return;
        }
        // With a slip of the pen in the file, these settings are better than none.
        let (found, problems) = match store::read_config(&self.path) {
            Ok((config, problems)) => (Some(config), problems),
            Err(problem) => (None, vec![problem.to_string()]),
        };
        self.saved.1 = changed;
        if self.needs_backup || !problems.is_empty() {
            self.needs_backup = !problems.is_empty();
            self.problems = problems;
        }
        if let Some(config) = found.filter(|config| *config != self.saved.0) {
            self.done.push(std::mem::replace(&mut self.saved.0, config));
            self.undone.clear();
            self.config = self.saved.0.clone();
            self.reselect();
            controls::forget_drafts(ctx);
            self.preview.follow(&self.settings);
        }
    }

    /// Paints the title bar like the rest of the window.
    fn match_title_bar(&mut self, ctx: &Context) {
        let color = ctx.global_style().visuals.panel_fill;
        if self.title_bar == Some(color) {
            return;
        }
        let Some(window) = find(&self.path) else {
            return;
        };
        let value = u32::from_le_bytes([color.r(), color.g(), color.b(), 0]);
        let size = std::mem::size_of_val(&value) as u32;
        // Windows 10 doesn't have this, and simply keeps its own colour.
        let _ = unsafe {
            DwmSetWindowAttribute(window, DWMWA_CAPTION_COLOR, (&raw const value).cast(), size)
        };
        self.title_bar = Some(color);
    }

    /// Another part of barometer can ask for a page while this is open.
    fn listen(&mut self) {
        let asked = find(&self.path).and_then(|window| unsafe { RemovePropW(window, PAGE) }.ok());
        let page = asked.and_then(|value| Page::at((value.0 as usize).wrapping_sub(1)));
        if let Some(page) = page {
            self.go_to(page);
        }
    }

    fn keys(&mut self, ctx: &Context) {
        if ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::F)) {
            ctx.memory_mut(|memory| memory.request_focus(pages::search_id()));
        }
        // A text box has its own steps to go back.
        if ctx.text_edit_focused() {
            return;
        }
        let pressed = |modifiers, key| ctx.input_mut(|input| input.consume_key(modifiers, key));
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        if pressed(shift, Key::Z) || pressed(Modifiers::COMMAND, Key::Y) {
            self.redo(ctx);
        } else if pressed(Modifiers::COMMAND, Key::Z) {
            self.undo(ctx);
        }
    }

    /// One frame of the window, without what only a real one has.
    fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if let Some(lists) = self.incoming_lists.as_ref().and_then(|l| l.try_recv().ok()) {
            self.lists = lists;
            self.incoming_lists = None;
        }
        self.updater.follow();
        self.keys(&ctx);
        let before = (self.settings.clone(), self.config.clone());
        self.preview.collect(&self.settings);
        self.layout(ui);
        if self.settings != before.0 && self.config == before.1 {
            self.settings.sanitize();
            let part = self.part();
            self.config.store(&part, &self.settings);
        }
        if self.config != before.1 {
            self.reselect();
            self.unsaved_since.get_or_insert_with(Instant::now);
        }
        if let Some(since) = self.unsaved_since {
            match SAVE_DELAY.checked_sub(since.elapsed()) {
                Some(rest) if !rest.is_zero() => ctx.request_repaint_after(rest),
                _ => self.save(),
            }
        }
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.match_title_bar(&ctx);
        let focused = ctx.input(|input| input.focused);
        if focused && !self.was_focused {
            // The tray menu or Task Manager may have changed it.
            self.starts_with_windows = startup::enabled(&self.path);
            look::refresh(&ctx);
        }
        self.was_focused = focused;
        self.listen();
        self.look_at_file(&ctx);
        self.show(ui);
        if self.updater.stage == Stage::Installed && !self.updated.swap(true, Ordering::Relaxed) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        ctx.request_repaint_after(LOOK_AGAIN);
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
