//! The settings file, and the one with places the widget was moved to.

use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

use barometer_core::notes::Notes;
use barometer_core::positions::Positions;
use barometer_core::settings::Settings;

pub fn default_path() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("barometer")
        .join("config.toml")
}

/// A missing file means defaults. A damaged one keeps whatever is valid, and
/// the second value says what was wrong.
pub fn load(path: &Path) -> (Settings, Vec<String>) {
    match std::fs::read_to_string(path) {
        // Some editors start a file with an invisible marker.
        Ok(text) => Settings::from_toml(text.trim_start_matches('\u{feff}')),
        Err(error) if error.kind() == ErrorKind::NotFound => Default::default(),
        Err(error) => (
            Settings::default(),
            vec![format!("settings file unreadable: {error}")],
        ),
    }
}

/// Replaces the file in one step, so it is never left half written.
fn replace(path: &Path, text: &str) -> Result<()> {
    let folder = path
        .parent()
        .ok_or_else(|| Error::from(ErrorKind::InvalidInput))?;
    std::fs::create_dir_all(folder)?;
    let unfinished = path.with_extension("toml.new");
    std::fs::write(&unfinished, text)?;
    std::fs::rename(&unfinished, path)
}

pub fn save(path: &Path, settings: &Settings) -> Result<()> {
    replace(path, &settings.to_toml())
}

fn positions_path(config: &Path) -> PathBuf {
    config.with_extension("positions.toml")
}

/// Leaves out positions that these settings replaced, also in the file: the
/// old values could come back later, and the positions must not.
pub fn load_positions(config: &Path, settings: &Settings) -> Positions {
    let text = std::fs::read_to_string(positions_path(config)).unwrap_or_default();
    let saved = Positions::from_toml(&text);
    let mut positions = saved.clone();
    positions.reconcile(settings);
    if positions != saved && !saved.is_empty() {
        // If this fails, the same happens the next time.
        let _ = save_positions(config, &positions);
    }
    positions
}

pub fn save_positions(config: &Path, positions: &Positions) -> Result<()> {
    replace(&positions_path(config), &positions.to_toml())
}

fn notes_path(config: &Path) -> PathBuf {
    config.with_extension("notes.toml")
}

pub fn load_notes(config: &Path) -> Notes {
    let text = std::fs::read_to_string(notes_path(config)).unwrap_or_default();
    Notes::from_toml(&text)
}

/// Reads them again first, because the settings window changes them too.
pub fn change_notes(config: &Path, change: impl FnOnce(&mut Notes)) -> Result<()> {
    let old = load_notes(config);
    let mut notes = old.clone();
    change(&mut notes);
    if notes == old {
        return Ok(());
    }
    replace(&notes_path(config), &notes.to_toml())
}

/// Keeps a copy of a damaged file before it is replaced.
pub fn back_up(path: &Path) -> Result<PathBuf> {
    let copy = path.with_extension("toml.bak");
    std::fs::copy(path, &copy)?;
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use barometer_core::placement::Spot;
    use barometer_core::positions::Dropped;

    #[test]
    fn saves_loads_and_backs_up() {
        let folder = std::env::temp_dir().join(format!("barometer-test-{}", std::process::id()));
        let path = folder.join("nested").join("config.toml");
        assert_eq!(load(&path), (Settings::default(), Vec::new()));

        let settings = Settings {
            width: 555,
            gpu_adapter: "RTX".into(),
            ..Settings::default()
        };
        save(&path, &settings).unwrap();
        save(&path, &settings).unwrap(); // Replaces an existing file too.
        assert_eq!(load(&path), (settings, Vec::new()));

        std::fs::write(&path, "\u{feff}width = 500\nmystery = 1").unwrap();
        let (loaded, problems) = load(&path);
        assert_eq!((loaded.width, problems.len()), (500, 1));
        let copy = back_up(&path).unwrap();
        assert!(std::fs::read_to_string(copy).unwrap().contains("mystery"));

        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn replaced_positions_do_not_come_back() {
        let folder = std::env::temp_dir().join(format!("barometer-moved-{}", std::process::id()));
        let path = folder.join("config.toml");
        let settings = Settings::default();
        assert!(load_positions(&path, &settings).is_empty());
        assert!(!folder.exists());

        let mut positions = Positions::default();
        positions.record(&settings, "a", Dropped::Share(0.5));
        save_positions(&path, &positions).unwrap();
        assert_eq!(load_positions(&path, &settings), positions);
        let other = Settings {
            left_offset: 50,
            ..settings.clone()
        };
        let spot = |positions: &Positions| positions.spot(&settings, "a");
        assert_eq!(spot(&load_positions(&path, &other)), Spot::Offset(10.0));
        assert_eq!(spot(&load_positions(&path, &settings)), Spot::Offset(10.0));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
