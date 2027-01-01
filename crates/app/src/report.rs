//! What helps to find out why something doesn't work. The user sees all of it
//! before it goes anywhere, and nothing goes anywhere by itself.

use std::path::Path;

use barometer_core::config::Config;
use barometer_core::settings::Settings;
use barometer_core::toml;

use crate::registry::Key;
use crate::sensors::{self, apps, others};
use crate::{install, journal, monitors, startup, store, update, widget};

/// Programs that change the taskbar, which can explain a lot.
const TASKBAR_PROGRAMS: [&str; 7] = [
    "StartAllBackCfg",
    "Start11",
    "Start11Srv",
    "TranslucentTB",
    "windhawk",
    "RoundedTB",
    "TaskbarX",
];
/// Settings that could say something about the user.
const PRIVATE: [&str; 6] = [
    "serverKey",
    "discordApp",
    "pingHost",
    "networkAdapter",
    "views",
    "rules",
];

pub fn text(config: &Path) -> String {
    let (loaded, problems) = store::load(config);
    let mut lines = vec![
        format!(
            "{} ({}{})",
            update::describe(update::VERSION),
            std::env::consts::ARCH,
            if install::is_installed() {
                ", installed"
            } else {
                ""
            }
        ),
        windows(),
        format!("Processor: {}", processor()),
        format!("Graphics: {}", or_none(&sensors::graphics_cards())),
    ];
    for screen in monitors::all() {
        let (area, work) = (screen.bounds, screen.work);
        lines.push(format!(
            "Monitor {}: {}x{} at {:.0}%, {}x{} without the taskbar",
            screen.number,
            area.right - area.left,
            area.bottom - area.top,
            screen.scale * 100.0,
            work.right - work.left,
            work.bottom - work.top,
        ));
    }
    let running = |names: &[&str]| -> Vec<String> {
        let names = names.iter().filter(|name| apps::running_now(name));
        names.map(ToString::to_string).collect()
    };
    let changers = running(&TASKBAR_PROGRAMS);
    lines.push(format!(
        "Programs that change the taskbar: {}",
        or_none(&changers)
    ));
    lines.push(format!(
        "Programs with sensors: {}",
        or_none(&others::running())
    ));
    lines.push(match widget::status(config) {
        Some(status) => format!("Widget: {status:?}"),
        None => "Widget: not running".into(),
    });
    let starts = if startup::enabled(config) {
        "yes"
    } else {
        "no"
    };
    lines.push(format!("Starts with Windows: {starts}"));
    lines.push(String::new());
    lines.push("Changed settings:".into());
    lines.extend(changed(&loaded));
    lines.extend(
        problems
            .iter()
            .map(|problem| format!("  problem: {problem}")),
    );
    lines.push(String::new());
    lines.push("Latest notes:".into());
    lines.push(match journal::latest(config, 40) {
        notes if notes.trim().is_empty() => "  none".into(),
        notes => notes,
    });
    without_names(&lines.join("\n"))
}

fn or_none(list: &[String]) -> String {
    if list.is_empty() {
        "none".into()
    } else {
        list.join(", ")
    }
}

fn windows() -> String {
    let Some(about) = Key::machine(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion") else {
        return "Windows".into();
    };
    let text = |name: &str| about.text(name).unwrap_or_default();
    let build = text("CurrentBuildNumber");
    // Windows 11 still calls itself 10 here.
    let eleven = build.parse().is_ok_and(|build: u32| build >= 22_000);
    let mut name = text("ProductName");
    if eleven {
        name = name.replace("Windows 10", "Windows 11");
    }
    let update = about.number("UBR").unwrap_or(0);
    format!("{name} {}, build {build}.{update}", text("DisplayVersion"))
}

fn processor() -> String {
    Key::machine(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        .and_then(|key| key.text("ProcessorNameString"))
        .unwrap_or_default()
        .trim()
        .into()
}

/// The settings that aren't the usual ones, without anything private.
fn changed(config: &Config) -> Vec<String> {
    let usual = Settings::default().to_table();
    let describe = |key: &str, value: &toml::Value| {
        let text = value.to_string();
        if PRIVATE.contains(&key) || text.contains("run:") {
            return format!("  {key}: changed");
        }
        if let toml::Value::Array(list) = value {
            let names = list.iter().filter_map(|item| item.get("reading")?.as_str());
            return format!("  {key}: {}", names.collect::<Vec<_>>().join(", "));
        }
        format!("  {key} = {text}")
    };
    let mut lines: Vec<String> = config
        .base
        .to_table()
        .iter()
        .filter(|(key, value)| usual.get(*key) != Some(value))
        .map(|(key, value)| describe(key, value))
        .collect();
    let mut add = |what: &str, changes: &toml::Table| {
        let changes = changes.iter().map(|(key, value)| describe(key, value));
        lines.push(format!("  {what}:"));
        lines.extend(changes.map(|line| format!("  {line}")));
    };
    for (number, monitor) in config.monitors.iter().enumerate() {
        add(&format!("one monitor ({})", number + 1), &monitor.changes);
    }
    for widget in &config.widgets {
        add(&format!("widget {}", widget.name), &widget.changes);
    }
    for (number, profile) in config.profiles.iter().enumerate() {
        let what = format!("profile {} ({:?})", number + 1, profile.when);
        add(&what, &profile.changes);
    }
    if lines.is_empty() {
        lines.push("  none".into());
    }
    lines
}

/// Takes out the names of the user and of the PC.
fn without_names(text: &str) -> String {
    let mut text = text.to_owned();
    for (name, stand_in) in [
        ("USERPROFILE", "(user folder)"),
        ("USERNAME", "(user)"),
        ("COMPUTERNAME", "(PC)"),
    ] {
        if let Ok(value) = std::env::var(name) {
            text = replace(&text, &value, stand_in);
        }
    }
    text
}

/// Replaces it however it is written.
fn replace(text: &str, name: &str, stand_in: &str) -> String {
    // Shorter ones would hit parts of ordinary words.
    if name.chars().count() < 3 {
        return text.into();
    }
    // Same length as the original, unlike full lowercase.
    let (lower, name) = (text.to_ascii_lowercase(), name.to_ascii_lowercase());
    let mut result = String::new();
    let mut last = 0;
    for (start, found) in lower.match_indices(&name) {
        result += &text[last..start];
        result += stand_in;
        last = start + found.len();
    }
    result + &text[last..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use barometer_core::action::Action;
    use barometer_core::config::{Layer, Scope};

    #[test]
    fn says_nothing_private() {
        let mut config = Config::from(Settings {
            width: 300,
            server_key: "topsecret".into(),
            ping_host: "home.example.com".into(),
            left_click: Action::Run("notepad.exe my-diary.txt".into()),
            ..Settings::default()
        });
        config.monitors.push(Layer {
            name: r"\\?\DISPLAY#1".into(),
            changes: toml::Table::new(),
        });
        let mut wide = config.base.clone();
        wide.width = 500;
        config.store(&Scope::Monitor(r"\\?\DISPLAY#1".into()), &wide);
        let text = changed(&config).join("\n");
        for word in ["topsecret", "example.com", "diary", "DISPLAY"] {
            assert!(!text.contains(word), "{text}");
        }
        for line in [
            "  width = 300",
            "  serverKey: changed",
            "  leftClick: changed",
        ] {
            assert!(text.lines().any(|l| l == line), "{text}");
        }
        assert!(text.contains("    width = 500"), "{text}");
    }

    #[test]
    fn takes_out_names() {
        let text = r"C:\Users\Sam Ä\x and c:\users\sam Ä\y, SAM-PC";
        let text = replace(text, r"C:\Users\Sam Ä", "(user folder)");
        assert_eq!(
            replace(&text, "sam-pc", "(PC)"),
            r"(user folder)\x and (user folder)\y, (PC)"
        );
        assert_eq!(replace("a b", "a", "x"), "a b");
    }

    #[test]
    fn describes_this_pc() {
        let text = text(Path::new("there-is-no-such-file.toml"));
        for word in ["Windows ", ", build ", "Processor: ", "Graphics: "] {
            assert!(text.contains(word), "{text}");
        }
        assert!(text.contains("Widget: not running"));
        let user = std::env::var("USERNAME").unwrap_or_default();
        assert!(user.len() < 3 || !text.to_lowercase().contains(&user.to_lowercase()));
    }
}
