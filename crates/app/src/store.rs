//! The settings file, and the one with places the widget was moved to.

use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

use barometer_core::config::Config;
use barometer_core::notes::Notes;
use barometer_core::positions::Places;

/// Next to the program if there is a settings file, or an empty file with that
/// name: then everything stays in one folder, such as on a USB stick.
pub fn default_path() -> PathBuf {
    portable_path()
        .filter(|path| path.exists())
        .unwrap_or_else(usual_path)
}

pub fn portable_path() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    Some(program.with_file_name("barometer.toml"))
}

pub fn usual_path() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("barometer")
        .join("config.toml")
}

/// A missing file means defaults. A damaged one keeps whatever is valid, and
/// the second value says what was wrong.
pub fn load(path: &Path) -> (Config, Vec<String>) {
    match std::fs::read_to_string(path) {
        // Some editors start a file with an invisible marker.
        Ok(text) => Config::from_toml(text.trim_start_matches('\u{feff}')),
        Err(error) if error.kind() == ErrorKind::NotFound => Default::default(),
        Err(error) => (
            Config::default(),
            vec![format!("settings file unreadable: {error}")],
        ),
    }
}

/// Keeps other barometers from changing the files at the same time. Without it,
/// two commands could each undo what the other one did.
struct Lock(HANDLE);

impl Lock {
    fn take() -> Option<Self> {
        const PATIENCE: u32 = 5000;
        unsafe {
            let handle = CreateMutexW(None, false, w!("Local\\barometer-files")).ok()?;
            let taken = WaitForSingleObject(handle, PATIENCE);
            if taken == WAIT_OBJECT_0 || taken == WAIT_ABANDONED {
                return Some(Self(handle));
            }
            // Someone hangs. Saving still matters more.
            let _ = CloseHandle(handle);
            None
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

/// Replaces the file in one step, so it is never left half written.
pub fn replace(path: &Path, text: &str) -> Result<()> {
    let _lock = Lock::take();
    let folder = path
        .parent()
        .ok_or_else(|| Error::from(ErrorKind::InvalidInput))?;
    std::fs::create_dir_all(folder)?;
    let unfinished = path.with_extension("toml.new");
    std::fs::write(&unfinished, text)?;
    std::fs::rename(&unfinished, path)
}

pub fn save(path: &Path, config: &Config) -> Result<()> {
    keep_older(path);
    replace(path, &config.to_toml())
}

/// Changes something in the file, whoever wrote it last.
pub fn change(path: &Path, change: impl FnOnce(&mut Config)) -> Result<()> {
    let _lock = Lock::take();
    let old = load(path).0;
    let mut config = old.clone();
    change(&mut config);
    if config == old {
        return Ok(());
    }
    save(path, &config)
}

/// Keeps the settings of the last days in which something changed, one file for
/// each day.
fn keep_older(path: &Path) {
    let folder = backup_folder(path);
    let copy = folder.join(format!("{}.toml", crate::clock::now().date()));
    if !copy.exists() {
        keep_as(path, &copy);
    }
}

/// Keeps the settings as they are now, before something replaces all of them.
/// The day and the reason become the name.
pub fn keep_copy(path: &Path, reason: &str) {
    let name = format!("{} {reason}.toml", crate::clock::now().date());
    keep_as(path, &backup_folder(path).join(name));
}

fn keep_as(path: &Path, copy: &Path) {
    const KEPT: usize = 7;
    if !path.exists() || std::fs::create_dir_all(backup_folder(path)).is_err() {
        return;
    }
    // Without a backup, saving still matters more.
    let _ = std::fs::copy(path, copy);
    let backups = backups(path);
    for old in backups.iter().skip(KEPT) {
        let _ = std::fs::remove_file(old);
    }
}

pub fn backup_folder(path: &Path) -> PathBuf {
    path.with_extension("backups")
}

/// Every file that belongs to these settings. Not all of them have to exist.
pub fn files(path: &Path) -> Vec<PathBuf> {
    let mut files = backups(path);
    files.extend([
        path.to_owned(),
        path.with_extension("toml.new"),
        path.with_extension("toml.bak"),
        positions_path(path),
        notes_path(path),
        crate::journal::path(path),
        crate::journal::older_path(path),
    ]);
    files
}

/// The files with earlier settings, the newest first.
pub fn backups(path: &Path) -> Vec<PathBuf> {
    let Ok(folder) = std::fs::read_dir(backup_folder(path)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = folder
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|file| file.extension().is_some_and(|ending| ending == "toml"))
        .collect();
    files.sort();
    files.reverse();
    files
}

fn positions_path(config: &Path) -> PathBuf {
    config.with_extension("positions.toml")
}

/// Leaves out places that these settings replaced, also in the file: the old
/// values could come back later, and the places must not.
pub fn load_places(path: &Path, config: &Config) -> Places {
    let text = std::fs::read_to_string(positions_path(path)).unwrap_or_default();
    let saved = Places::from_toml(&text);
    let mut places = saved.clone();
    places.reconcile(config);
    if places != saved && !saved.is_empty() {
        // If this fails, the same happens the next time.
        let _ = save_places(path, &places);
    }
    places
}

pub fn save_places(path: &Path, places: &Places) -> Result<()> {
    replace(&positions_path(path), &places.to_toml())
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
    let _lock = Lock::take();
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
    use barometer_core::settings::Settings;

    fn folder(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("barometer-{name}-{}", std::process::id()))
    }

    #[test]
    fn saves_loads_and_backs_up() {
        let folder = folder("test");
        let path = folder.join("nested").join("config.toml");
        assert_eq!(load(&path), (Config::default(), Vec::new()));

        let config = Config::from(Settings {
            width: 555,
            gpu_adapter: "RTX".into(),
            ..Settings::default()
        });
        save(&path, &config).unwrap();
        assert!(backups(&path).is_empty());
        save(&path, &config).unwrap(); // Replaces an existing file too.
        assert_eq!(load(&path), (config, Vec::new()));
        change(&path, |config| config.base.width = 600).unwrap();
        assert_eq!(load(&path).0.base.width, 600);
        // One a day, from before the first change.
        let kept = backups(&path);
        assert_eq!(kept.len(), 1);
        assert_eq!(load(&kept[0]).0.base.width, 555);

        std::fs::write(&path, "\u{feff}width = 500\nmystery = 1").unwrap();
        let (loaded, problems) = load(&path);
        assert_eq!((loaded.base.width, problems.len()), (500, 1));
        let copy = back_up(&path).unwrap();
        assert!(std::fs::read_to_string(copy).unwrap().contains("mystery"));

        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn changes_at_the_same_time_all_count() {
        let folder = folder("together");
        let path = folder.join("config.toml");
        let changes: [fn(&mut Settings); 4] = [
            |s| s.width = 300,
            |s| s.graph_width = 100,
            |s| s.font_size = 14,
            |s| s.column_gap = 20,
        ];
        std::thread::scope(|scope| {
            for one in changes {
                let path = &path;
                scope.spawn(move || change(path, |config| one(&mut config.base)).unwrap());
            }
        });
        let settings = load(&path).0.base;
        let values = [
            settings.width,
            settings.graph_width,
            settings.font_size,
            settings.column_gap,
        ];
        assert_eq!(values, [300, 100, 14, 20]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn replaced_positions_do_not_come_back() {
        let folder = folder("moved");
        let path = folder.join("config.toml");
        let config = Config::default();
        let settings = &config.base;
        assert!(load_places(&path, &config).is_empty());
        assert!(!folder.exists());

        let mut places = Places::default();
        let main = places.of_mut("");
        main.record(settings, settings, "a", Dropped::Share(0.5));
        save_places(&path, &places).unwrap();
        assert_eq!(load_places(&path, &config), places);
        let other = Config::from(Settings {
            left_offset: 50,
            ..settings.clone()
        });
        let spot = |places: &Places| places.of("").spot(settings, "a");
        assert_eq!(spot(&load_places(&path, &other)), Spot::Offset(10.0));
        assert_eq!(spot(&load_places(&path, &config)), Spot::Offset(10.0));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
