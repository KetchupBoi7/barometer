//! The settings file, and the one with places the widget was moved to.

use std::fmt;
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, HANDLE, WAIT_ABANDONED,
    WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
};
use windows::Win32::System::Threading::{
    CreateMutexW, ReleaseMutex, WaitForSingleObject, INFINITE,
};

use barometer_core::config::Config;
use barometer_core::notes::Notes;
use barometer_core::positions::Places;
use barometer_core::settings;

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

/// Why nothing in a settings file can be used.
#[derive(Debug, PartialEq)]
pub struct Unreadable {
    /// Where the mistake is. Without one, it is the file that can't be opened.
    pub line: Option<usize>,
    pub reason: String,
}

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {line}: {}", self.reason),
            None => f.write_str(&self.reason),
        }
    }
}

impl From<Unreadable> for Error {
    fn from(problem: Unreadable) -> Self {
        let problem = format!("settings file unreadable: {problem}");
        Self::new(ErrorKind::InvalidData, problem)
    }
}

/// What a file says, or nothing if it is missing. Virus scanners and backups can
/// hold it for a moment.
fn read(path: &Path) -> std::result::Result<Option<String>, Unreadable> {
    const PATIENCE: Duration = Duration::from_secs(1);
    let held = [ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION].map(|code| Some(code.0 as i32));
    let started = Instant::now();
    let bytes = loop {
        match std::fs::read(path) {
            Ok(bytes) => break bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) if held.contains(&error.raw_os_error()) && started.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                return Err(Unreadable {
                    line: None,
                    reason: error.to_string(),
                })
            }
        }
    };
    match String::from_utf8(bytes) {
        // Some editors start a file with an invisible marker.
        Ok(text) => Ok(Some(text.trim_start_matches('\u{feff}').into())),
        Err(error) => {
            let good = &error.as_bytes()[..error.utf8_error().valid_up_to()];
            Err(Unreadable {
                line: Some(good.iter().filter(|byte| **byte == b'\n').count() + 1),
                reason: "a character that isn't saved as UTF-8".into(),
            })
        }
    }
}

/// The settings, and what was wrong with parts of them. A missing file means
/// defaults. Without an answer nothing may be saved: it would replace settings
/// that somebody only has to repair.
pub fn read_config(path: &Path) -> std::result::Result<(Config, Vec<String>), Unreadable> {
    let Some(text) = read(path)? else {
        return Ok(Default::default());
    };
    match settings::mistake(&text) {
        Some((line, reason)) => Err(Unreadable {
            line: Some(line),
            reason,
        }),
        None => Ok(Config::from_toml(&text)),
    }
}

/// The same for showing something in any case: defaults if nothing can be used.
pub fn load(path: &Path) -> (Config, Vec<String>) {
    read_config(path)
        .unwrap_or_else(|problem| (Config::default(), vec![Error::from(problem).to_string()]))
}

/// Tells whenever the file is another one than before, whoever changed it.
pub fn follow(path: &Path, changed: impl Fn() + Send + 'static) {
    /// Some editors save in several steps.
    const SETTLE: Duration = Duration::from_millis(300);
    /// The folder may not exist yet, or be on a drive that comes and goes.
    const LATE: Duration = Duration::from_secs(10);
    let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
    let folder = HSTRING::from(path.parent().unwrap_or(&path).as_os_str());
    let state = move || {
        let about = std::fs::metadata(&path).ok()?;
        Some((about.modified().ok()?, about.len()))
    };
    std::thread::spawn(move || {
        let mut known = state();
        loop {
            let kinds = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
            let watch = unsafe { FindFirstChangeNotificationW(&folder, false, kinds) };
            let Ok(watch) = watch else {
                std::thread::sleep(LATE);
                continue;
            };
            loop {
                let now = state();
                if now != known {
                    known = now;
                    changed();
                }
                let told = unsafe { WaitForSingleObject(watch, INFINITE) };
                std::thread::sleep(SETTLE);
                let goes_on = unsafe { FindNextChangeNotification(watch) };
                if told != WAIT_OBJECT_0 || goes_on.is_err() {
                    break;
                }
            }
            let _ = unsafe { FindCloseChangeNotification(watch) };
        }
    });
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
    let (old, problems) = read_config(path)?;
    let mut config = old.clone();
    change(&mut config);
    if config == old {
        return Ok(());
    }
    if !problems.is_empty() {
        // What could not be used gets lost.
        let _ = back_up(path);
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
    let text = read(&positions_path(path)).ok().flatten();
    let saved = Places::from_toml(&text.unwrap_or_default());
    let mut places = saved.clone();
    places.reconcile(config);
    if places != saved && !saved.is_empty() {
        // If this fails, the same happens the next time.
        let _ = save_places(path, &places);
    }
    places
}

/// While the settings can't be read, these places belong to the defaults, and
/// must not replace the ones that the user chose.
pub fn save_places(path: &Path, places: &Places) -> Result<()> {
    read_config(path)?;
    replace(&positions_path(path), &places.to_toml())
}

fn notes_path(config: &Path) -> PathBuf {
    config.with_extension("notes.toml")
}

fn read_notes(config: &Path) -> Result<Notes> {
    let text = read(&notes_path(config))?;
    Ok(Notes::from_toml(&text.unwrap_or_default()))
}

pub fn load_notes(config: &Path) -> Notes {
    read_notes(config).unwrap_or_default()
}

/// Reads them again first, because the settings window changes them too.
pub fn change_notes(config: &Path, change: impl FnOnce(&mut Notes)) -> Result<()> {
    let _lock = Lock::take();
    let old = read_notes(config)?;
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
    use std::os::windows::fs::OpenOptionsExt;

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
    fn a_typo_does_not_cost_the_other_settings() {
        let folder = folder("typo");
        let path = folder.join("config.toml");
        std::fs::create_dir_all(&folder).unwrap();
        // The places of the widgets belong to the settings.
        std::fs::write(&path, "leftOffset = 50").unwrap();
        let settings = load(&path).0.base;
        let mut places = Places::default();
        let main = places.of_mut("");
        main.record(&settings, &settings, "a", Dropped::Share(0.5));
        save_places(&path, &places).unwrap();

        // The second one is what older editors write.
        for typo in [
            &b"width = 500\nfontFamily = \"Arial"[..],
            b"width = 500\nlabel = \"Gr\xf6\xdfe\"",
        ] {
            std::fs::write(&path, typo).unwrap();
            assert_eq!(read_config(&path).unwrap_err().line, Some(2));
            let problem = change(&path, |config| config.base.font_size = 14).unwrap_err();
            assert!(problem.to_string().contains("line 2"), "{problem}");
            let (shown, problems) = load(&path);
            assert_eq!((&shown, problems.len()), (&Config::default(), 1));
            load_places(&path, &shown);
            assert!(save_places(&path, &Places::default()).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), typo);
        }
        std::fs::write(&path, "leftOffset = 50").unwrap();
        assert_eq!(load_places(&path, &load(&path).0), places);

        // Something unknown only costs itself, and stays in the copy.
        std::fs::write(&path, "width = 500\nmystery = 1").unwrap();
        assert_eq!(read_config(&path).unwrap().1.len(), 1);
        change(&path, |config| config.base.font_size = 14).unwrap();
        let settings = load(&path).0.base;
        assert_eq!((settings.width, settings.font_size), (500, 14));
        let copy = std::fs::read_to_string(path.with_extension("toml.bak")).unwrap();
        assert!(copy.contains("mystery"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn waits_for_a_file_that_somebody_holds() {
        let folder = folder("held");
        let path = folder.join("config.toml");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&path, "width = 500").unwrap();
        change_notes(&path, |notes| notes.welcomed = true).unwrap();
        let hold = |path: &Path| {
            let alone = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(path);
            alone.unwrap()
        };
        let held = hold(&path);
        let soon = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        assert_eq!(load(&path).0.base.width, 500);
        soon.join().unwrap();

        // Too long: nothing is better than saving the defaults.
        let held = [hold(&path), hold(&notes_path(&path))];
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let problem = change(&path, |config| config.base.font_size = 14);
                assert!(problem.is_err());
            });
            scope
                .spawn(|| assert!(change_notes(&path, |notes| notes.synced = "a".into()).is_err()));
        });
        drop(held);
        let settings = load(&path).0.base;
        assert_eq!((settings.width, settings.font_size), (500, 11));
        assert!(load_notes(&path).welcomed);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn notices_edits_by_hand() {
        let folder = folder("follow");
        let path = folder.join("config.toml");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&path, "width = 500").unwrap();
        let (sender, changes) = std::sync::mpsc::channel();
        follow(&path, move || {
            let _ = sender.send(());
        });
        let wait = |milliseconds| changes.recv_timeout(Duration::from_millis(milliseconds));
        assert!(wait(200).is_err());
        std::fs::write(&path, "width = 5000").unwrap();
        assert!(wait(5000).is_ok());
        // Another file says nothing about this one.
        std::fs::write(folder.join("config.log"), "something").unwrap();
        assert!(wait(700).is_err());
        // Many programs replace the file instead of writing into it.
        replace(&path, "width = 400").unwrap();
        assert!(wait(5000).is_ok());
        std::fs::remove_file(&path).unwrap();
        assert!(wait(5000).is_ok());
        assert!(wait(700).is_err());
        let _ = std::fs::remove_dir_all(folder);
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
