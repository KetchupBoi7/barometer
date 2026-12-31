//! App: language, starting, the icon beside the clock, the settings file, and
//! help when something is wrong.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use eframe::egui::*;
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

use barometer_core::config::Config;
use barometer_core::format;
use barometer_core::lang::{fill, tr, Language};
use barometer_core::reading::Kind;
use barometer_core::settings::TrayLook;

use super::items::is_ready;
use super::Page;
use crate::sensors::apps;
use crate::settings_window::controls::*;
use crate::settings_window::files::{self, Ask};
use crate::settings_window::{look, Window};
use crate::{install, instance, journal, report, startup, store, sync, update};

const HOME: &str = "https://github.com/KetchupBoi7/barometer";
const MOD: &str = "https://github.com/starychenko/windhawk-taskbar-system-info";

#[derive(Default)]
pub struct State {
    usage: Usage,
    /// Settings from a file that would start these programs. They wait until
    /// someone has looked at them.
    waiting: Option<(Config, Vec<String>)>,
    /// What came of the last thing that was done with files.
    said: Option<String>,
    /// A chosen folder that already has settings from another PC.
    contested: Option<String>,
    shared: Shared,
    /// What a report about a problem says.
    report: Option<String>,
    confirm_uninstall: bool,
}

/// What the running widget needs of the PC.
#[derive(Default)]
struct Usage {
    before: Option<(Instant, f64)>,
    /// Percent of the processor, and memory in GiB.
    now: Option<(f64, f64)>,
}

impl Usage {
    fn follow(&mut self, ctx: &Context, config: &Path) {
        const EVERY: Duration = Duration::from_secs(2);
        ctx.request_repaint_after(EVERY);
        if self.before.is_some_and(|(time, _)| time.elapsed() < EVERY) {
            return;
        }
        let Some(window) = instance::find(config) else {
            *self = Self::default();
            return;
        };
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        let Some((seconds, memory)) = apps::usage(process) else {
            return;
        };
        let now = Instant::now();
        if let Some((time, before)) = self.before.replace((now, seconds)) {
            let processors = std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64);
            let passed = now.duration_since(time).as_secs_f64();
            let share = (seconds - before).max(0.0) / passed / processors * 100.0;
            self.now = Some((share, memory));
        }
    }

    fn text(&self) -> String {
        match self.now {
            Some((processor, memory)) => fill(
                tr("Right now it uses {} of the processor and {} of memory. This window is extra."),
                &[&format!("{processor:.1}%"), &format::size(memory)],
            ),
            None if self.before.is_some() => tr("Reading it now.").into(),
            None => tr("It isn't running.").into(),
        }
    }
}

/// How it stands with settings that several PCs share.
#[derive(Default)]
struct Shared {
    looked: Option<Instant>,
    folder: String,
    /// Programs that the other side wants to start, if it has to be asked.
    asks: Vec<String>,
}

impl Shared {
    fn follow(&mut self, config: &Path) {
        const EVERY: Duration = Duration::from_secs(5);
        if self.looked.is_some_and(|time| time.elapsed() < EVERY) {
            return;
        }
        self.looked = Some(Instant::now());
        self.folder = store::load_notes(config).sync_folder;
        self.asks = sync::new_programs(config);
    }
}

impl Window {
    pub(super) fn app(&mut self, ui: &mut Ui) {
        self.general(ui);
        self.icon(ui);
        self.settings_file(ui);
        self.sharing_between_pcs(ui);
        self.help(ui);
        self.this_pc(ui);
        self.about(ui);
    }

    /// Also part of the first start.
    pub(super) fn starting(&mut self, ui: &mut Ui) {
        let mut starts = self.starts_with_windows;
        toggle(
            ui,
            "Start with Windows",
            "Show the widget when you sign in.",
            &mut starts,
        );
        if starts != self.starts_with_windows {
            self.save_error = startup::set(&self.path, starts)
                .err()
                .map(|error| format!("{}: {}", tr("Start with Windows"), error.message()));
            self.starts_with_windows = startup::enabled(&self.path);
        }
    }

    pub(super) fn language(&mut self, ui: &mut Ui) {
        choice(
            ui,
            "Language",
            "Of this window, the widget's menu and the notifications.",
            &mut self.settings.language,
            &[
                (Language::Automatic, "Like Windows"),
                (Language::English, "English"),
                (Language::Ukrainian, "Українська"),
            ],
        );
    }

    fn general(&mut self, ui: &mut Ui) {
        self.pages.app.usage.follow(ui.ctx(), &self.path);
        heading(ui, "General");
        card(ui, |ui| {
            self.language(ui);
            self.starting(ui);
            toggle(
                ui,
                "Save power on battery",
                "It reads less often then, and moves less. While the screen is off, it always \
                 rests.",
                &mut self.settings.save_power,
            );
            let usage = self.pages.app.usage.text();
            row(ui, "What barometer needs itself", usage, 0.0, |_| {});
        });
    }

    fn icon(&mut self, ui: &mut Ui) {
        let s = &mut self.settings;
        heading(ui, "Icon beside the clock");
        card(ui, |ui| {
            choice(
                ui,
                "What it shows",
                "Click it for this window, or use the right mouse button for the menu.",
                &mut s.tray_look,
                &[
                    (TrayLook::Logo, "barometer's logo"),
                    (TrayLook::Number, "A number"),
                    (TrayLook::Graph, "A tiny graph"),
                ],
            );
            if s.tray_look == TrayLook::Logo {
                return;
            }
            let title = "Reading of the icon";
            let details = "Two digits fit best, such as a temperature.";
            row(ui, title, details, CONTROL_WIDTH, |ui| {
                let fits = |reading: barometer_core::reading::Reading| {
                    let number = !matches!(reading.kind(), Kind::Flag | Kind::Text | Kind::Other);
                    is_ready(reading) && number
                };
                reading_box(ui, CONTROL_WIDTH, tr(title), &mut s.tray_reading, fits);
            });
        });
    }

    /// Backups, and settings from other places.
    fn settings_file(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let (saving, loading) = (
            ui.make_persistent_id("save settings"),
            ui.make_persistent_id("load settings"),
        );
        if let Some(file) = self.files.answer(saving) {
            let result = std::fs::write(&file, self.config.to_toml());
            self.pages.app.said = Some(match result {
                Ok(()) => fill(tr("Saved as {}"), &[&file.display().to_string()]),
                Err(error) => failed(&error.to_string()),
            });
        }
        if let Some(file) = self.files.answer(loading) {
            self.load(&ctx, &file);
        }
        heading(ui, "Settings file");
        self.waiting_settings(ui);
        let mut restore = None;
        card(ui, |ui| {
            if button(
                ui,
                "Save a copy",
                "Everything in one file, for later or for another PC. The key for the web page \
                 is in it too, so don't publish it.",
                "Save",
            ) {
                let ask = Ask::Save("barometer-settings.toml", "Settings", "*.toml");
                self.files.ask(ui.ctx(), saving, ask);
            }
            if button(
                ui,
                "Load a copy",
                "Replaces the settings with those from a file. Ctrl+Z brings yours back.",
                "Load",
            ) {
                self.files
                    .ask(ui.ctx(), loading, Ask::Open("Settings", "*.toml"));
            }
            let title = "Go back to an earlier day";
            let details = "barometer keeps the settings of the last days with a change.";
            row(ui, title, details, CONTROL_WIDTH, |ui| {
                drop_down(ui, CONTROL_WIDTH, tr(title), tr("Choose a day"), |ui| {
                    let backups = store::backups(&self.path);
                    if backups.is_empty() {
                        ui.label(tr("There are none yet."));
                    }
                    for file in backups {
                        let name = file.file_stem().unwrap_or_default().to_string_lossy();
                        if ui.selectable_label(false, name.as_ref()).clicked() {
                            restore = Some(file.clone());
                            ui.close();
                        }
                    }
                });
            });
            self.reset_everything(ui);
        });
        if let Some(file) = restore {
            // These were the user's own, so whatever they start is known.
            self.pages.app.said = None;
            let (config, _) = store::load(&file);
            self.replace(&ctx, config);
        }
        if let Some(said) = &self.pages.app.said {
            hint(ui, said.clone());
        }
        hint(
            ui,
            fill(
                tr("Everything is stored in {}"),
                &[&self.path.display().to_string()],
            ),
        );
    }

    fn load(&mut self, ctx: &Context, file: &Path) {
        let state = &mut self.pages.app;
        state.said = None;
        let text = match std::fs::read_to_string(file) {
            Ok(text) => text,
            Err(error) => {
                state.said = Some(failed(&error.to_string()));
                return;
            }
        };
        let text = text.trim_start_matches('\u{feff}');
        if text.parse::<barometer_core::toml::Table>().is_err() {
            state.said = Some(tr("This isn't a settings file of barometer.").into());
            return;
        }
        let (config, problems) = Config::from_toml(text);
        let known = self.config.commands();
        let mut commands = config.commands();
        commands.retain(|command| !known.contains(command));
        if !problems.is_empty() {
            state.said = Some(problems.join("\n"));
        }
        if commands.is_empty() {
            self.replace(ctx, config);
        } else {
            state.waiting = Some((config, commands));
        }
    }

    /// Settings from a file can start programs, so someone has to look first.
    fn waiting_settings(&mut self, ui: &mut Ui) {
        if is_searching() {
            return;
        }
        let Some((mut config, commands)) = self.pages.app.waiting.take() else {
            return;
        };
        let ctx = ui.ctx().clone();
        let title = "These settings start programs";
        notice(ui, Tone::Bad, title, &commands);
        ui.add_space(4.0);
        let (mut keep, mut done) = (true, false);
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr("Load without them")).clicked() {
                config.drop_commands();
                done = true;
            }
            if ui.button(tr("I know them, load everything")).clicked() {
                done = true;
            }
            keep = !ui.button(tr("Cancel")).clicked();
        });
        ui.add_space(8.0);
        if done {
            self.replace(&ctx, config);
        } else if keep {
            self.pages.app.waiting = Some((config, commands));
        }
    }

    fn reset_everything(&mut self, ui: &mut Ui) {
        let title = "Start over";
        let details = "Puts every setting back to its default, also of other widgets, monitors \
                       and profiles.";
        row(ui, title, details, CONTROL_WIDTH + 40.0, |ui| {
            if !self.pages.confirm_reset {
                self.pages.confirm_reset = ui.button(tr("Reset")).clicked();
                return;
            }
            if ui.button(tr("Cancel")).clicked() {
                self.pages.confirm_reset = false;
            }
            if ui.add(main_button(tr("Reset everything"), ui)).clicked() {
                self.pages.confirm_reset = false;
                let ctx = ui.ctx().clone();
                self.replace(&ctx, Config::default());
            }
        });
    }

    /// The same settings on several PCs.
    fn sharing_between_pcs(&mut self, ui: &mut Ui) {
        let id = ui.make_persistent_id("a folder to share");
        let chosen = self.files.answer(id);
        let state = &mut self.pages.app;
        state.shared.follow(&self.path);
        let mut result = None;
        if let Some(folder) = chosen {
            let folder = folder.display().to_string();
            if sync::differs(&self.path, &folder) {
                state.contested = Some(folder);
            } else {
                result = Some(sync::join(&self.path, &folder, true));
            }
        }
        heading(ui, "The same settings on several PCs");
        if !state.shared.asks.is_empty() && !is_searching() {
            let title = "Your other PC wants to start these programs here";
            notice(ui, Tone::Bad, title, &state.shared.asks);
            ui.add_space(4.0);
            if ui.button(tr("I know them, use its settings")).clicked() {
                result = Some(sync::step(&self.path, true));
            }
            ui.add_space(8.0);
        }
        card(ui, |ui| {
            let title = "Shared folder";
            if let Some(folder) = state.contested.clone() {
                let details = fill(tr("{} already has settings from another PC."), &[&folder]);
                row(ui, title, details, CONTROL_WIDTH + 80.0, |ui| {
                    if ui.button(tr("Cancel")).clicked() {
                        state.contested = None;
                    }
                    if ui.button(tr("Replace them")).clicked() {
                        result = Some(sync::join(&self.path, &folder, true));
                        state.contested = None;
                    }
                    if ui.add(main_button(tr("Use them"), ui)).clicked() {
                        result = Some(sync::join(&self.path, &folder, false));
                        state.contested = None;
                    }
                });
            } else if state.shared.folder.is_empty() {
                let details = "Choose one that OneDrive, Dropbox or a network keeps the same on \
                               all of them. Whoever can write there can change your settings. \
                               Graphics cards, monitors and the web page stay as they are on \
                               each PC.";
                if button(ui, title, details, "Choose a folder") {
                    self.files.ask(ui.ctx(), id, Ask::Folder);
                }
            } else {
                let details = state.shared.folder.clone();
                if button(ui, title, details, "Stop sharing") {
                    self.save_error = sync::leave(&self.path).err().map(|e| e.to_string());
                    state.shared.looked = None;
                }
            }
        });
        match result {
            Some(Err(problem)) => self.save_error = Some(problem),
            Some(Ok(_)) => state.shared.looked = None,
            None => {}
        }
    }

    fn help(&mut self, ui: &mut Ui) {
        let mut welcome = false;
        heading(ui, "Help");
        card(ui, |ui| {
            let title = "Report a problem";
            let details = "Shows what a report would say about this PC first. Nothing is sent by \
                           itself.";
            if button(ui, title, details, "Look at it") {
                self.pages.app.report = Some(report::text(&self.path));
            }
            toggle(
                ui,
                "Write down more",
                "Keeps detailed notes in a file on this PC, to find out what goes wrong.",
                &mut self.settings.keep_log,
            );
            if button(ui, "The notes", "Also has notes about crashes.", "Open") {
                let file = journal::path(&self.path);
                if file.exists() {
                    files::open(&file.to_string_lossy());
                } else {
                    self.pages.app.said = Some(tr("There are no notes yet.").into());
                }
            }
            if button(ui, "Guide", "How things work, and what to try.", "Open") {
                files::open(&format!("{HOME}/blob/main/docs/help.md"));
            }
            welcome = button(
                ui,
                "First steps",
                "The page from the first start.",
                "Show again",
            );
        });
        if welcome {
            self.go_to(Page::Welcome);
        }
        self.show_report(ui.ctx());
    }

    fn show_report(&mut self, ctx: &Context) {
        let Some(text) = self.pages.app.report.take() else {
            return;
        };
        let modal = Modal::new(Id::unique("report")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.label(RichText::new(tr("Report a problem")).font(look::semibold(20.0)));
            ui.add_space(4.0);
            ui.add(
                Label::new(tr(
                    "This is all a report says. Copy it, describe the problem on GitHub in your \
                     own words, and paste it there. Everyone can read it.",
                ))
                .wrap(),
            );
            ui.add_space(8.0);
            ScrollArea::both()
                .max_height(340.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let words = RichText::new(&text).small();
                    ui.add(Label::new(words).selectable(true).extend());
                });
            ui.add_space(12.0);
            let mut close = false;
            ui.horizontal(|ui| {
                if ui
                    .add(main_button(tr("Copy and open GitHub"), ui))
                    .clicked()
                {
                    ui.ctx().copy_text(text.clone());
                    files::open(&format!("{HOME}/issues/new?template=problem.yml"));
                }
                if ui.button(tr("Only copy")).clicked() {
                    ui.ctx().copy_text(text.clone());
                }
                close = ui.button(tr("Close")).clicked();
            });
            close
        });
        if !modal.inner && !modal.should_close() {
            self.pages.app.report = Some(text);
        }
    }

    /// Putting barometer where apps belong, and taking it away.
    fn this_pc(&mut self, ui: &mut Ui) {
        let id = ui.make_persistent_id("portable copy");
        if let Some(folder) = self.files.answer(id) {
            let result = make_portable(&folder, &self.config);
            self.pages.app.said = Some(match result {
                Ok(program) => {
                    let text = tr("Start it with {}");
                    fill(text, &[&program.display().to_string()])
                }
                Err(error) => failed(&error.to_string()),
            });
        }
        let mut start = None;
        heading(ui, "On this PC");
        card(ui, |ui| {
            if install::is_installed() {
                let title = "Uninstall";
                let details = "Removes barometer from this PC. It asks whether to keep your \
                               settings.";
                row(ui, title, details, CONTROL_WIDTH, |ui| {
                    if self.pages.app.confirm_uninstall {
                        if ui.add(main_button(tr("Uninstall it"), ui)).clicked() {
                            start = Some("--uninstall");
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            self.pages.app.confirm_uninstall = false;
                        }
                    } else {
                        self.pages.app.confirm_uninstall = ui.button(tr("Uninstall")).clicked();
                    }
                });
            } else if button(
                ui,
                "Install",
                "Copies barometer to where apps belong, with an entry in the Start menu and in \
                 Windows' list of apps. It works just as well without.",
                "Install",
            ) {
                start = Some("--install");
            }
            if button(
                ui,
                "Portable copy",
                "Puts barometer and these settings into one folder, such as on a USB stick.",
                "Choose a folder",
            ) {
                self.files.ask(ui.ctx(), id, Ask::Folder);
            }
        });
        if let Some(option) = start {
            self.save();
            let result = run_self(option, &self.path);
            match result {
                // It replaces or removes this program.
                Ok(()) => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
                Err(error) => self.save_error = Some(error.to_string()),
            }
        }
    }

    fn about(&mut self, ui: &mut Ui) {
        heading(ui, "About");
        card(ui, |ui| {
            let title = fill(tr("Version {}"), &[update::VERSION]);
            let details = "Free software under the GPL-3.0 license, without ads or tracking.";
            if button(ui, title, details, "Website") {
                files::open(HOME);
            }
            let title = "Where it comes from";
            let details = "barometer began as a port of the Windhawk mod Taskbar System Info by \
                           Yevhenii Starychenko.";
            if button(ui, title, details, "Open") {
                files::open(MOD);
            }
        });
    }
}

fn failed(problem: &str) -> String {
    fill(tr("That didn't work: {}"), &[problem])
}

fn run_self(option: &str, config: &Path) -> std::io::Result<()> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg(option);
    if !instance::is_usual(config) {
        command.arg("--config").arg(config);
    }
    command.spawn().map(|_| ())
}

/// A settings file next to the program makes it stay in its folder.
fn make_portable(folder: &Path, config: &Config) -> std::io::Result<PathBuf> {
    let program = folder.join("barometer.exe");
    if program.exists() || folder.join("barometer.toml").exists() {
        return Err(std::io::Error::other(tr(
            "There is a barometer in this folder already.",
        )));
    }
    update::copy_to(&std::env::current_exe()?, &program)?;
    std::fs::write(folder.join("barometer.toml"), config.to_toml())?;
    Ok(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_a_copy_that_stays_in_its_folder() {
        let name = format!("barometer-portable-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let mut config = Config::default();
        config.base.font_size = 17;
        let program = make_portable(&folder, &config).unwrap();
        assert!(program.exists());
        let settings = store::load(&folder.join("barometer.toml")).0;
        assert_eq!(settings.base.font_size, 17);
        // It never replaces another one.
        assert!(make_portable(&folder, &config).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
