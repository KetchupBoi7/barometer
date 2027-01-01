//! Keeps the settings of several PCs the same through a file in a folder that
//! another program keeps in step, such as OneDrive.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use barometer_core::config::Config;
use barometer_core::lang::{fill, tr};
use barometer_core::sync::{decide, fingerprint, shared_part, take, Step};

use crate::tray::{Message, TrayLink};
use crate::{log, store, widget};

const FILE: &str = "barometer.toml";
const PAUSE: Duration = Duration::from_secs(15);

pub fn shared_file(folder: &str) -> PathBuf {
    Path::new(folder).join(FILE)
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Off,
    Same,
    Sent,
    Taken,
    /// The shared settings start programs that this PC doesn't know. Whoever
    /// can write to the folder could have added them, so the user decides.
    Asks(Vec<String>),
}

pub fn start(config: PathBuf, tray: TrayLink) {
    std::thread::spawn(move || {
        let mut asked = Vec::new();
        loop {
            match step(&config, false) {
                Ok(Outcome::Asks(commands)) if commands != asked => {
                    tray.notify(Message {
                        title: tr("Your other PC wants to start programs here").into(),
                        text: tr("Click to look at them. Until then, its settings wait.").into(),
                        opens: Some("app"),
                    });
                    asked = commands;
                }
                Ok(Outcome::Asks(_)) => {}
                Ok(_) => asked.clear(),
                Err(problem) => log!("shared settings: {problem}"),
            }
            std::thread::sleep(PAUSE);
        }
    });
}

/// What is in the shared file, if there is one.
fn read(folder: &str) -> Result<Option<String>, String> {
    if !Path::new(folder).is_dir() {
        return Err(fill(tr("{} isn't there."), &[folder]));
    }
    match std::fs::read_to_string(shared_file(folder)) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

/// The settings of this PC. While there is a mistake in them, the other PCs must
/// not get the defaults in their place.
fn own_settings(config: &Path) -> Result<Config, String> {
    let (own, _) = store::read_config(config)
        .map_err(|problem| format!("{}: {problem}", tr("The settings file can't be read")))?;
    Ok(own)
}

/// Whether the folder already has other settings than this PC.
pub fn differs(config: &Path, folder: &str) -> bool {
    let Ok(own) = own_settings(config) else {
        return false;
    };
    match read(folder) {
        Ok(Some(text)) => {
            take(&own, &text).is_some_and(|shared| shared_part(&shared) != shared_part(&own))
        }
        _ => false,
    }
}

/// Uses a folder from now on. With `mine`, its file gets the settings of this
/// PC, and otherwise the other way round.
pub fn join(config: &Path, folder: &str, mine: bool) -> Result<Outcome, String> {
    let own = own_settings(config)?;
    let agreed = match read(folder)? {
        // As if only the other side had changed since the last time.
        Some(_) if !mine => fingerprint(&shared_part(&own)),
        Some(text) => {
            let shared = take(&own, &text);
            shared.map_or_else(String::new, |s| fingerprint(&shared_part(&s)))
        }
        None => String::new(),
    };
    store::change_notes(config, |notes| {
        notes.sync_folder = folder.into();
        notes.synced = agreed;
    })
    .map_err(|error| error.to_string())?;
    step(config, false)
}

pub fn leave(config: &Path) -> std::io::Result<()> {
    store::change_notes(config, |notes| {
        notes.sync_folder.clear();
        notes.synced.clear();
    })
}

/// Compares both sides once. `accepted` means that the user has seen which
/// programs the shared settings would start.
pub fn step(config: &Path, accepted: bool) -> Result<Outcome, String> {
    let notes = store::load_notes(config);
    if notes.sync_folder.is_empty() {
        return Ok(Outcome::Off);
    }
    let shared_text = read(&notes.sync_folder)?;
    let own = own_settings(config)?;
    let own_part = shared_part(&own);
    let own_print = fingerprint(&own_part);
    let shared = match shared_text {
        Some(text) => Some(take(&own, &text).ok_or(tr("The shared file can't be read yet."))?),
        None => None,
    };
    let shared_print = shared.as_ref().map(|s| fingerprint(&shared_part(s)));
    let file = shared_file(&notes.sync_folder);
    let changed = |path: &Path| {
        std::fs::metadata(path)
            .and_then(|about| about.modified())
            .ok()
    };
    let own_is_newer = changed(config) > changed(&file);
    let agree = |print: &str| {
        store::change_notes(config, |notes| notes.synced = print.into())
            .map_err(|error| error.to_string())
    };
    match decide(
        &own_print,
        shared_print.as_deref(),
        &notes.synced,
        own_is_newer,
    ) {
        Step::Nothing => {
            if notes.synced != own_print {
                agree(&own_print)?;
            }
            Ok(Outcome::Same)
        }
        Step::Send => {
            store::replace(&file, &own_part).map_err(|error| error.to_string())?;
            agree(&own_print)?;
            log!("sent the settings to {}", file.display());
            Ok(Outcome::Sent)
        }
        Step::Take => {
            let Some(shared) = shared else {
                return Ok(Outcome::Same);
            };
            let new = new_commands(&own, &shared);
            if !new.is_empty() && !accepted {
                return Ok(Outcome::Asks(new));
            }
            store::keep_copy(config, "before sharing");
            store::save(config, &shared).map_err(|error| error.to_string())?;
            agree(&fingerprint(&shared_part(&shared)))?;
            widget::notify_saved(config);
            log!("took the settings from {}", file.display());
            Ok(Outcome::Taken)
        }
    }
}

/// The programs that wait for the user's word, if any.
pub fn new_programs(config: &Path) -> Vec<String> {
    let notes = store::load_notes(config);
    let Ok(own) = own_settings(config) else {
        return Vec::new();
    };
    let shared = match read(&notes.sync_folder) {
        Ok(Some(text)) if !notes.sync_folder.is_empty() => take(&own, &text),
        _ => None,
    };
    let Some(shared) = shared else {
        return Vec::new();
    };
    let print = |config: &Config| fingerprint(&shared_part(config));
    // Only if the change came from there.
    if print(&shared) == notes.synced {
        return Vec::new();
    }
    new_commands(&own, &shared)
}

fn new_commands(own: &Config, shared: &Config) -> Vec<String> {
    let known = own.commands();
    let mut commands = shared.commands();
    commands.retain(|command| !known.contains(command));
    commands
}

#[cfg(test)]
mod tests {
    use super::*;
    use barometer_core::action::Action;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("barometer-sync-{}-{name}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(folder.join("shared")).unwrap();
            Self(folder)
        }

        fn pc(&self, name: &str) -> PathBuf {
            self.0.join(name).join("config.toml")
        }

        fn shared(&self) -> String {
            self.0.join("shared").display().to_string()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn font(config: &Path) -> i32 {
        store::load(config).0.base.font_size
    }

    fn set_font(config: &Path, size: i32) {
        store::change(config, |config| config.base.font_size = size).unwrap();
    }

    #[test]
    fn two_pcs_follow_each_other() {
        let folder = Folder::new("follow");
        let (one, two) = (folder.pc("one"), folder.pc("two"));
        set_font(&one, 15);
        assert_eq!(step(&one, false), Ok(Outcome::Off));
        assert_eq!(join(&one, &folder.shared(), true), Ok(Outcome::Sent));
        assert_eq!(step(&one, false), Ok(Outcome::Same));
        set_font(&two, 11);
        assert!(differs(&two, &folder.shared()));
        assert_eq!(join(&two, &folder.shared(), false), Ok(Outcome::Taken));
        assert_eq!(font(&two), 15);
        // A change on either side reaches the other one.
        set_font(&two, 20);
        assert_eq!(step(&two, false), Ok(Outcome::Sent));
        assert_eq!(step(&one, false), Ok(Outcome::Taken));
        assert_eq!(font(&one), 20);
        assert_eq!(step(&one, false), Ok(Outcome::Same));
        // The settings from before are still there.
        let copies = store::backups(&one);
        let old = copies.iter().any(|copy| font(copy) == 15);
        assert!(old, "{copies:?}");
        leave(&one).unwrap();
        assert_eq!(step(&one, false), Ok(Outcome::Off));
    }

    #[test]
    fn replaces_what_was_there_if_asked_to() {
        let folder = Folder::new("replace");
        let (one, two) = (folder.pc("one"), folder.pc("two"));
        set_font(&one, 15);
        set_font(&two, 11);
        join(&one, &folder.shared(), true).unwrap();
        assert_eq!(join(&two, &folder.shared(), true), Ok(Outcome::Sent));
        assert_eq!(step(&one, false), Ok(Outcome::Taken));
        assert_eq!(font(&one), 11);
    }

    #[test]
    fn asks_before_it_starts_new_programs() {
        let folder = Folder::new("asks");
        let (one, two) = (folder.pc("one"), folder.pc("two"));
        set_font(&one, 15);
        set_font(&two, 15);
        join(&one, &folder.shared(), true).unwrap();
        join(&two, &folder.shared(), false).unwrap();
        store::change(&one, |config| {
            config.base.left_click = Action::Run("new.exe".into());
        })
        .unwrap();
        assert_eq!(step(&one, false), Ok(Outcome::Sent));
        let asks = Outcome::Asks(vec!["new.exe".into()]);
        assert_eq!(step(&two, false), Ok(asks));
        assert_eq!(new_programs(&two), ["new.exe"]);
        assert!(new_programs(&one).is_empty());
        assert!(store::load(&two).0.commands().is_empty());
        assert_eq!(step(&two, true), Ok(Outcome::Taken));
        assert!(new_programs(&two).is_empty());
        assert_eq!(store::load(&two).0.commands(), ["new.exe"]);
    }

    #[test]
    fn a_typo_stays_on_its_own_pc() {
        let folder = Folder::new("typo");
        let (one, two) = (folder.pc("one"), folder.pc("two"));
        set_font(&one, 15);
        set_font(&two, 15);
        join(&one, &folder.shared(), true).unwrap();
        join(&two, &folder.shared(), false).unwrap();
        let good = std::fs::read_to_string(&one).unwrap();
        std::fs::write(&one, format!("{good}width = \"400")).unwrap();
        for mine in [true, false] {
            assert!(join(&one, &folder.shared(), mine).is_err());
        }
        assert!(step(&one, false).is_err());
        assert!(!differs(&one, &folder.shared()));
        assert!(new_programs(&one).is_empty());
        assert_eq!(step(&two, false), Ok(Outcome::Same));
        assert_eq!(font(&two), 15);
        std::fs::write(&one, good).unwrap();
        assert_eq!(step(&one, false), Ok(Outcome::Same));
    }

    #[test]
    fn waits_for_a_missing_folder_or_half_a_file() {
        let folder = Folder::new("missing");
        let one = folder.pc("one");
        set_font(&one, 15);
        join(&one, &folder.shared(), true).unwrap();
        std::fs::write(shared_file(&folder.shared()), "fontSize = ").unwrap();
        assert!(step(&one, false).is_err());
        std::fs::remove_dir_all(folder.0.join("shared")).unwrap();
        assert!(step(&one, false).is_err());
        assert_eq!(font(&one), 15);
    }
}
