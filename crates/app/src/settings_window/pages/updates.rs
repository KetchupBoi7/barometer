//! Updates: what is new, installing it now or later, and going back.

use std::time::{Duration, Instant};

use eframe::egui::*;

use barometer_core::clock::Stamp;
use barometer_core::lang::{fill, tr};
use barometer_core::markdown::{self, Kind};
use barometer_core::notes::Notes;
use barometer_core::version::Version;

use crate::settings_window::controls::*;
use crate::settings_window::files::Ask;
use crate::settings_window::updater::Stage;
use crate::settings_window::{look, Window};
use crate::update::{self, Release};
use crate::{clock, store};

/// Comes with the program, so that it can be read without going online.
const CHANGELOG: &str = include_str!("../../../../../CHANGELOG.md");
const WEEK: i64 = 7 * 24 * 60;

#[derive(Default)]
pub struct State {
    notes: Notes,
    looked: Option<Instant>,
    /// The version whose notes are shown.
    open: Option<Version>,
}

/// What someone wants to do with a version.
enum Wish {
    Install(Release),
    Prepare(Release),
    Later,
    Skip(Version),
}

impl Window {
    /// The newest version, if it isn't this one and nobody wants to skip it.
    pub(super) fn newer_version(&self) -> Option<&Release> {
        let base = &self.config.base;
        update::newer(&self.updater.releases, base.beta_updates)
            .filter(|release| release.version.to_string() != base.skipped_version)
    }

    pub(super) fn updates(&mut self, ui: &mut Ui) {
        const LOOK_AGAIN: Duration = Duration::from_secs(1);
        let ctx = ui.ctx().clone();
        let state = &mut self.pages.updates;
        if state.looked.is_none_or(|time| time.elapsed() > LOOK_AGAIN) {
            state.notes = store::load_notes(&self.path);
            state.looked = Some(Instant::now());
        }
        // Whoever wants checks anyway needn't ask for this one.
        let wants_checks = self.settings.check_updates && !is_searching();
        let managed = self.updater.manager();
        if wants_checks && managed.is_none() && self.updater.stage == Stage::Idle {
            self.updater.check(&ctx);
        }
        let mut wish = None;
        if !is_searching() {
            ui.add_space(8.0);
        }
        card(ui, |ui| match managed {
            Some(command) => {
                let version = fill(tr("Version {}"), &[update::VERSION]);
                let details = fill(
                    tr("Another tool installed barometer, so it has to update it too: {}"),
                    &[command],
                );
                copy(ui, version, details, command);
            }
            None => self.version(ui),
        });
        if managed.is_none() && !is_searching() {
            if let Some(release) = self.newer_version().cloned() {
                wish = self.offer(ui, release);
            }
        }
        self.what_is_new(ui);
        self.automatic_checks(ui, managed.is_some());
        let other = self.other_versions(ui, managed.is_some());
        match wish.or(other) {
            Some(Wish::Install(release)) => self.updater.install(&ctx, release),
            Some(Wish::Prepare(release)) => self.updater.prepare(&ctx, release),
            Some(Wish::Later) => self.remind_later(),
            Some(Wish::Skip(version)) => self.settings.skipped_version = version.to_string(),
            None => {}
        }
    }

    /// This version, and what is going on.
    fn version(&mut self, ui: &mut Ui) {
        let title = fill(tr("Version {}"), &[update::VERSION]);
        let (details, label) = match &self.updater.stage {
            Stage::Idle => (self.last_check(), "Check for updates"),
            Stage::Checking => (tr("Asking GitHub.").into(), "Check for updates"),
            Stage::Listed if self.newer_version().is_some() => {
                (tr("There is a newer one.").into(), "Check again")
            }
            Stage::Listed => (tr("This is the newest version.").into(), "Check again"),
            Stage::Installing(version, done) => {
                let percent = format!("{:.0}%", done * 100.0);
                let text = tr("Downloading version {}: {}");
                (fill(text, &[&version.to_string(), &percent]), "Check again")
            }
            Stage::Prepared(version) => {
                let text = tr("Version {} takes over the next time barometer starts.");
                (fill(text, &[&version.to_string()]), "Check again")
            }
            Stage::Installed => (tr("Restarting barometer.").into(), "Check again"),
            Stage::Failed(problem) => (problem.clone(), "Try again"),
        };
        let busy = self.updater.is_busy();
        row(ui, title, details, CONTROL_WIDTH, |ui| {
            let button = Button::new(tr(label)).min_size(vec2(110.0, 32.0));
            if ui.add_enabled(!busy, button).clicked() {
                let ctx = ui.ctx().clone();
                self.updater.check(&ctx);
            }
            if busy {
                ui.spinner();
            }
        });
    }

    fn last_check(&self) -> String {
        let last = &self.pages.updates.notes.last_check;
        if self.settings.check_updates || last.is_empty() {
            tr("barometer only goes online for this when you ask it to.").into()
        } else {
            fill(tr("Last checked: {}"), &[last])
        }
    }

    /// A new version, what is in it and when to install it.
    fn offer(&mut self, ui: &mut Ui, release: Release) -> Option<Wish> {
        let mut wish = None;
        let version = release.version;
        let busy = self.updater.is_busy();
        let prepared = self.pages.updates.notes.ready == version.to_string();
        ui.add_space(8.0);
        Frame::new()
            .fill(ui.visuals().faint_bg_color)
            .stroke(Stroke::new(1.0, ui.visuals().selection.bg_fill))
            .corner_radius(4)
            .inner_margin(Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let title = fill(tr("Version {} is here"), &[&version.to_string()]);
                ui.label(RichText::new(title).font(look::semibold(16.0)));
                ui.label(RichText::new(&release.date).small().weak());
                ui.add_space(6.0);
                notes(ui, &release.notes);
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        if ui.add(main_button(tr("Install now"), ui)).clicked() {
                            wish = Some(Wish::Install(release.clone()));
                        }
                        ui.add_enabled_ui(!prepared, |ui| {
                            if ui.button(tr("At the next start")).clicked() {
                                wish = Some(Wish::Prepare(release.clone()));
                            }
                        });
                    });
                    if ui.button(tr("Remind me in a week")).clicked() {
                        wish = Some(Wish::Later);
                    }
                    if ui.button(tr("Skip this version")).clicked() {
                        wish = Some(Wish::Skip(version));
                    }
                });
                let text = if prepared {
                    "It is downloaded and takes over the next time barometer starts."
                } else {
                    "Installing it restarts barometer and keeps your settings."
                };
                ui.add_space(4.0);
                ui.label(RichText::new(tr(text)).small().weak());
            });
        wish
    }

    fn remind_later(&mut self) {
        let until = Stamp::from_minutes(clock::now().minutes() + WEEK).to_string();
        let result = store::change_notes(&self.path, |notes| notes.quiet_until = until);
        self.save_error = result.err().map(|error| error.to_string());
        self.pages.updates.looked = None;
    }

    fn what_is_new(&mut self, ui: &mut Ui) {
        let text = markdown::section(CHANGELOG, update::VERSION);
        if is_searching() || text.is_empty() {
            return;
        }
        ui.add_space(8.0);
        card(ui, |ui| {
            let title = "New in this version";
            folded(ui, title, "What changed since the one before.", |ui| {
                ui.add_space(2.0);
                notes(ui, text);
                ui.add_space(12.0);
            });
        });
    }

    fn automatic_checks(&mut self, ui: &mut Ui, managed: bool) {
        let (later, now) = (&self.pages.updates.notes.quiet_until, clock::now());
        let quiet = Stamp::parse(later).is_some_and(|until| now < until);
        let quiet = quiet.then(|| later.clone());
        let mut remind = false;
        let s = &mut self.settings;
        heading(ui, "Automatic checks");
        card(ui, |ui| {
            toggle(
                ui,
                "Look for new versions",
                "Asks GitHub once a day and tells you with a notification. Nothing about you or \
                 your PC is sent.",
                &mut s.check_updates,
            );
            if s.check_updates && !managed {
                toggle(
                    ui,
                    "Install them at the next start",
                    "Downloads a new version when it finds one. It takes over when barometer \
                     starts again.",
                    &mut s.update_at_start,
                );
            }
            toggle(
                ui,
                "Beta versions",
                "Get new things early, before everything works.",
                &mut s.beta_updates,
            );
            if !s.skipped_version.is_empty() {
                let title = fill(tr("Version {} is skipped"), &[&s.skipped_version]);
                let details = "There is a reminder again for the one after it.";
                if button(ui, title, details, "Don't skip it") {
                    s.skipped_version.clear();
                }
            }
            if let Some(until) = quiet {
                let title = fill(tr("No reminders until {}"), &[&until]);
                remind = button(ui, title, "", "Remind me again");
            }
        });
        if remind {
            let result = store::change_notes(&self.path, |notes| notes.quiet_until.clear());
            self.save_error = result.err().map(|error| error.to_string());
            self.pages.updates.looked = None;
        }
    }

    /// To go back, or to look at what others brought.
    fn other_versions(&mut self, ui: &mut Ui, managed: bool) -> Option<Wish> {
        let mut wish = None;
        let id = ui.make_persistent_id("a version from a file");
        if let Some(file) = self.files.answer(id) {
            self.updater.install_file(ui.ctx(), file);
        }
        let own = update::own_version();
        let busy = self.updater.is_busy();
        heading(ui, "Other versions");
        card(ui, |ui| {
            if !is_searching() {
                for release in &self.updater.releases {
                    let version = release.version;
                    let mut open = self.pages.updates.open == Some(version);
                    let was_open = open;
                    let title = fill(tr("Version {}"), &[&version.to_string()]);
                    let label = match version.cmp(&own) {
                        std::cmp::Ordering::Less => tr("Go back to it"),
                        std::cmp::Ordering::Equal => tr("Install again"),
                        std::cmp::Ordering::Greater => tr("Install"),
                    };
                    ui.push_id(&release.date, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let width = if managed { 0.0 } else { 130.0 };
                        let date = release.date.clone();
                        opening(ui, title.clone(), date, &mut open, width, |ui| {
                            if managed {
                                return;
                            }
                            let button = ui.add_enabled(!busy, Button::new(label));
                            let name = format!("{label}: {title}");
                            if button.accessible_name(name).clicked() {
                                wish = Some(Wish::Install(release.clone()));
                            }
                        });
                        if open {
                            notes(ui, &release.notes);
                            ui.add_space(12.0);
                        }
                    });
                    if open != was_open {
                        self.pages.updates.open = open.then_some(version);
                    }
                }
            }
            if !managed {
                let title = "Install from a file";
                let details = "For a barometer.exe that you downloaded yourself, also without a \
                               connection.";
                if button(ui, title, details, "Choose a file") && !busy {
                    self.files.ask(ui.ctx(), id, Ask::Open("Programs", "*.exe"));
                }
            }
            let title = "All versions on GitHub";
            let details = "With their files, to download them yourself.";
            if button(ui, title, details, "Open") {
                update::open_page();
            }
        });
        if !self.updater.releases.is_empty() {
            hint(
                ui,
                "An older version ignores settings that it doesn't know, so save a copy of yours \
                 first on the App page.",
            );
        }
        wish
    }
}

/// Shows Markdown as plain lines.
fn notes(ui: &mut Ui, text: &str) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        for (kind, line) in markdown::lines(text) {
            match kind {
                Kind::Heading => {
                    ui.add_space(4.0);
                    ui.label(RichText::new(line).strong());
                }
                Kind::Point => {
                    ui.horizontal_top(|ui| {
                        ui.label("\u{2022}");
                        ui.add(Label::new(line).wrap());
                    });
                }
                Kind::Text => {
                    ui.add(Label::new(line).wrap());
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changelog_has_this_version() {
        let text = markdown::section(CHANGELOG, update::VERSION);
        assert!(!text.is_empty(), "no notes for {}", update::VERSION);
        assert!(markdown::lines(text).len() > 1);
    }
}
