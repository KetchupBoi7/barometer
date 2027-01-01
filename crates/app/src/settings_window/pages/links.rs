//! Links: what phones, other PCs and other programs can get from barometer.
//! All of it is off until someone turns it on.

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui::*;

use barometer_core::lang::tr;
use barometer_core::limits;
use barometer_core::reading::Reading;
use barometer_core::remote::Remote;
use barometer_core::settings::Settings;

use super::items::is_ready;
use crate::settings_window::controls::*;
use crate::settings_window::{files, Window};
use crate::{http, links, widget};

const DISCORD: &str = "https://discord.com/developers/applications";
const OPEN_RGB: &str = "https://openrgb.org/";

pub struct State {
    asked: Option<Instant>,
    answer: Option<Receiver<bool>>,
    /// Whether the web page answers. `None` until it was asked.
    works: Option<bool>,
    /// The reading in the link for another barometer.
    reading: Reading,
}

impl Default for State {
    fn default() -> Self {
        Self {
            asked: None,
            answer: None,
            works: None,
            reading: Reading::CpuTemp,
        }
    }
}

impl State {
    /// Asks the web page now and then whether it is there.
    fn follow(&mut self, ctx: &Context, port: i32) {
        const EVERY: Duration = Duration::from_secs(3);
        if let Some(works) = self.answer.as_ref().and_then(|a| a.try_recv().ok()) {
            self.works = Some(works);
            self.answer = None;
        }
        ctx.request_repaint_after(EVERY);
        if self.answer.is_some() || self.asked.is_some_and(|asked| asked.elapsed() < EVERY) {
            return;
        }
        self.asked = Some(Instant::now());
        let (sender, answer) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let page = http::fetch_near(&format!("http://127.0.0.1:{port}/"));
            let own = page.is_some_and(|page| {
                let text = String::from_utf8_lossy(&page);
                text.contains("barometer")
            });
            let _ = sender.send(own);
            ctx.request_repaint();
        });
        self.answer = Some(answer);
    }
}

/// Where the web page is, for this PC or for others.
fn address(s: &Settings, path: &str, near: bool) -> String {
    let port = s.server_port;
    if near || !s.server_network {
        return format!("http://localhost:{port}{path}");
    }
    let host = links::address_of_this_pc().map_or_else(|| "?".into(), |ip| ip.to_string());
    let join = if path.contains('?') { '&' } else { '?' };
    format!("http://{host}:{port}{path}{join}key={}", s.server_key)
}

impl Window {
    pub(super) fn links(&mut self, ui: &mut Ui) {
        self.web_page(ui);
        if self.settings.server {
            self.programs(ui);
        }
        self.lights_and_friends(ui);
        commands(ui);
    }

    fn web_page(&mut self, ui: &mut Ui) {
        let state = &mut self.pages.links;
        let s = &mut self.settings;
        heading(ui, "Web page");
        card(ui, |ui| {
            toggle(
                ui,
                "Show the readings in a browser",
                "A page with every reading and its graph, for this PC only. Other programs can \
                 get them from there too.",
                &mut s.server,
            );
            if !s.server {
                state.works = None;
                return;
            }
            state.follow(ui.ctx(), s.server_port);
            let details = match state.works {
                Some(true) => "It works.",
                None => "Waiting for it.",
                Some(false) if widget::status(&self.path).is_none() => {
                    "barometer isn't running, so it doesn't answer."
                }
                Some(false) => "It doesn't answer. Another program may use this port.",
            };
            if button(ui, "Look at it", details, "Open") {
                files::open(&address(s, "/", true));
            }
            let before = s.server_port;
            number(
                ui,
                "Port",
                "Only matters if another program uses the same one.",
                &mut s.server_port,
                limits::PORT,
                "",
            );
            if s.server_port != before {
                (state.works, state.asked) = (None, Some(Instant::now()));
            }
            let changed = toggle(
                ui,
                "Also for phones and other PCs",
                "Only in your own network, and only with the key in the address. If Windows asks, \
                 allow barometer in private networks.",
                &mut s.server_network,
            );
            if changed && s.server_key.is_empty() {
                s.server_key = links::new_key();
            }
            if !s.server_network {
                return;
            }
            let link = address(s, "/", false);
            let details = format!(
                "{}\n{link}",
                tr("Open it there, and add it to the home screen if you like.")
            );
            copy(ui, "Address for your phone", details, &link);
            if button(
                ui,
                "Key",
                "With a new one, every address from before stops working.",
                "New key",
            ) {
                s.server_key = links::new_key();
            }
        });
    }

    fn programs(&mut self, ui: &mut Ui) {
        let state = &mut self.pages.links;
        let s = &self.settings;
        heading(ui, "For other programs");
        card(ui, |ui| {
            for (title, details, path, near) in [
                (
                    "OBS",
                    "Add a browser source with this address. Its background is see-through.",
                    "/overlay",
                    true,
                ),
                (
                    "Stream Deck and small screens",
                    "The widget as a picture, for anything that can show one from an address.",
                    "/widget.png?scale=2",
                    true,
                ),
                (
                    "Home Assistant and your own programs",
                    "Every reading as JSON.",
                    "/api/readings",
                    false,
                ),
                (
                    "Prometheus and Grafana",
                    "Every reading as metrics.",
                    "/metrics",
                    false,
                ),
            ] {
                let link = address(s, path, near);
                copy(ui, title, format!("{}\n{link}", tr(details)), &link);
            }
            if !s.server_network {
                return;
            }
            let host = links::address_of_this_pc().map_or_else(String::new, |ip| ip.to_string());
            let link = Remote {
                host,
                port: s.server_port.try_into().unwrap_or_default(),
                slot: state.reading.into(),
                key: s.server_key.clone(),
            }
            .to_string();
            let details = format!(
                "{}\n{link}",
                tr("There, add the item \u{201C}A reading of another PC\u{201D} and paste this link.")
            );
            copy(ui, "barometer on another PC", details, &link);
            let title = "Reading for the other PC";
            row(ui, title, "It is part of the link.", CONTROL_WIDTH, |ui| {
                reading_box(ui, CONTROL_WIDTH, tr(title), &mut state.reading, is_ready);
            });
        });
    }

    fn lights_and_friends(&mut self, ui: &mut Ui) {
        let s = &mut self.settings;
        heading(ui, "Lights");
        card(ui, |ui| {
            toggle(
                ui,
                "Color the lights by heat",
                "Keyboard, fans and so on go from blue to red with the hottest temperature. \
                 OpenRGB has to run with its SDK server on.",
                &mut s.open_rgb,
            );
            if s.open_rgb && button(ui, "OpenRGB", "A free program for many brands.", "Website") {
                files::open(OPEN_RGB);
            }
        });
        heading(ui, "Discord");
        card(ui, |ui| {
            toggle(
                ui,
                "Show readings in your Discord status",
                "Everyone who can see your status can see them. Discord has to run on this PC.",
                &mut s.discord,
            );
            if !s.discord {
                return;
            }
            let details = "Discord wants an application for this. Create one with any name, and \
                           copy its application ID here.";
            row(ui, "Application ID", details, CONTROL_WIDTH, |ui| {
                let label = tr("Create one on Discord's website");
                if icon_button(ui, "\u{E8A7}", label).clicked() {
                    files::open(DISCORD);
                }
                let width = ui.available_width();
                text_box(ui, &mut s.discord_app, "", width).accessible_name(tr("Application ID"));
            });
        });
    }
}

/// What scripts and other programs can start.
fn commands(ui: &mut Ui) {
    const COMMANDS: [(&str, &str); 6] = [
        ("Write one reading", "--get cpuTemp"),
        ("Write everything as JSON", "--json"),
        ("Hide or show the widget", "--do toggle"),
        ("Change a setting", "--set preferredLayout=compactOneRow"),
        ("List all readings and actions", "--list"),
        ("Every other option", "--help"),
    ];
    let program = std::env::current_exe().unwrap_or_default();
    heading(ui, "Commands for scripts");
    card(ui, |ui| {
        for (title, options) in COMMANDS {
            let command = format!("\"{}\" {options}", program.display());
            copy(ui, title, format!("barometer {options}"), &command);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_have_a_key_only_for_others() {
        let mut settings = Settings {
            server_port: 8795,
            server_key: "abc".into(),
            ..Settings::default()
        };
        assert_eq!(address(&settings, "/", false), "http://localhost:8795/");
        settings.server_network = true;
        assert_eq!(address(&settings, "/", true), "http://localhost:8795/");
        let link = address(&settings, "/widget.png?scale=2", false);
        assert!(link.ends_with(":8795/widget.png?scale=2&key=abc"), "{link}");
        assert!(address(&settings, "/", false).ends_with(":8795/?key=abc"));
    }
}
