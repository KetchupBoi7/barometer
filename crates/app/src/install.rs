//! Puts barometer among the installed apps of Windows, and takes it away
//! again. It is only for the current user, so no administrator is needed.

use std::io::ErrorKind;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::core::{w, Interface, GUID, HSTRING};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellLink,
    KF_FLAG_DEFAULT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use barometer_core::lang::tr;

use crate::registry::Key;
use crate::{chronicle, journal, note, settings_window, startup, store, update, voice, widget};

const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\barometer";
const PROGRAM: &str = "barometer.exe";
const SHORTCUT: &str = "barometer.lnk";
const PAGE: &str = "https://github.com/KetchupBoi7/barometer";

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let folder = std::ffi::OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.0.cast()));
        Some(folder.into())
    }
}

fn home() -> Option<PathBuf> {
    Some(known_folder(&FOLDERID_LocalAppData)?.join(r"Programs\barometer"))
}

fn is_same(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Whether this program is the installed one.
pub fn is_installed() -> bool {
    let program = std::env::current_exe().ok();
    let installed = home().map(|home| home.join(PROGRAM));
    program.zip(installed).is_some_and(|(a, b)| is_same(&a, &b))
}

/// Copies this program to where apps belong and lets that copy do the rest.
pub fn add(config: &Path, quiet: bool) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let home = home().ok_or("Windows doesn't say where apps belong.")?;
    let installed = home.join(PROGRAM);
    if !is_same(&program, &installed) {
        std::fs::create_dir_all(&home).map_err(|error| error.to_string())?;
        let was_running = widget::close(config, &[&program, &installed]);
        update::copy_to(&program, &installed).map_err(|error| error.to_string())?;
        let mut command = Command::new(&installed);
        command.arg("--install");
        if quiet {
            command.arg("--quiet");
        }
        if !crate::instance::is_usual(config) {
            command.arg("--config").arg(config);
        }
        let done = command.status().map_err(|error| error.to_string())?;
        if !done.success() {
            return Err(tr("The installed copy could not be set up.").into());
        }
        if was_running || !quiet {
            crate::cli::start(&installed, config, None).map_err(|error| error.to_string())?;
        }
        return Ok(());
    }

    register(&installed, &home).map_err(|error| error.message())?;
    let shortcut = known_folder(&FOLDERID_Programs).map(|folder| folder.join(SHORTCUT));
    if let Some(shortcut) = shortcut {
        make_shortcut(&installed, &shortcut).map_err(|error| error.message())?;
    }
    if startup::is_registered() {
        // It may have started the copy from before.
        startup::set(config, true).map_err(|error| error.message())?;
    }
    Ok(())
}

fn register(program: &Path, home: &Path) -> windows::core::Result<()> {
    let entry = Key::create(ENTRY)?;
    let quoted = format!("\"{}\"", program.display());
    entry.set_text("DisplayName", "barometer")?;
    entry.set_text("DisplayVersion", update::VERSION)?;
    entry.set_text("Publisher", "KetchupBoi7")?;
    entry.set_text("DisplayIcon", &quoted)?;
    entry.set_text("InstallLocation", &home.to_string_lossy())?;
    entry.set_text("UninstallString", &format!("{quoted} --uninstall"))?;
    entry.set_text(
        "QuietUninstallString",
        &format!("{quoted} --uninstall --quiet"),
    )?;
    entry.set_text("URLInfoAbout", PAGE)?;
    entry.set_number("NoModify", 1)?;
    entry.set_number("NoRepair", 1)?;
    let size = std::fs::metadata(program).map_or(0, |about| about.len() / 1024);
    entry.set_number("EstimatedSize", size as u32)
}

/// After an update, so that Windows' list of apps shows the right version.
pub fn refresh_version() {
    let listed = Key::user(ENTRY).and_then(|entry| entry.text("DisplayVersion"));
    if listed.is_some_and(|listed| listed != update::VERSION) && is_installed() {
        let _ =
            Key::create(ENTRY).and_then(|entry| entry.set_text("DisplayVersion", update::VERSION));
    }
}

fn make_shortcut(program: &Path, shortcut: &Path) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(program))?;
        link.SetDescription(&HSTRING::from(tr("What your PC is doing, on the taskbar")))?;
        link.cast::<IPersistFile>()?
            .Save(&HSTRING::from(shortcut), true)
    }
}

/// Removes everything that belongs to barometer, and asks before that.
pub fn remove(config: &Path, quiet: bool) -> Result<(), String> {
    let settings = store::load(config).0.base;
    barometer_core::lang::choose(voice::language(settings.language));
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut keep = true;
    if !quiet {
        let sure = tr("Remove barometer from this PC?");
        if ask(sure, MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
            return Ok(());
        }
        let question =
            tr("Keep your settings and the history, in case you install barometer again?");
        keep = ask(question, MB_YESNO | MB_ICONQUESTION) == IDYES;
    }
    settings_window::close(config);
    widget::close(config, &[&program]);
    journal::keep(config, false);
    if startup::is_registered() {
        startup::set(config, false).map_err(|error| error.message())?;
    }
    // Neither has to be there.
    let _ = Key::remove(ENTRY);
    if let Some(folder) = known_folder(&FOLDERID_Programs) {
        let _ = std::fs::remove_file(folder.join(SHORTCUT));
    }
    if !keep {
        forget(config).map_err(|error| error.to_string())?;
    }
    update::remove_leftovers(&program);
    let gone = is_installed()
        && match move_away(&program) {
            Ok(()) => true,
            Err(error) if quiet => return Err(error.to_string()),
            Err(error) => {
                note!("the program could not be moved: {error}");
                false
            }
        };
    if let Some(home) = home().filter(|_| gone) {
        // Stays if something else is in there.
        let _ = std::fs::remove_dir(home);
    }
    if !quiet {
        let words = if gone {
            tr("barometer is removed.")
        } else {
            tr("barometer is removed. You can delete its file now.")
        };
        ask(words, MB_OK | MB_ICONINFORMATION);
    }
    Ok(())
}

/// A running program can't be deleted, but it can be moved on the same drive.
/// Windows clears its folder for temporary files from time to time. Some people
/// have theirs on another drive, so this takes the usual one.
fn move_away(program: &Path) -> std::io::Result<()> {
    let folder = known_folder(&FOLDERID_LocalAppData).ok_or(ErrorKind::NotFound)?;
    let folder = folder.join("Temp");
    std::fs::create_dir_all(&folder)?;
    let name = format!("barometer-removed-{}.exe", std::process::id());
    std::fs::rename(program, folder.join(name))
}

/// Deletes the settings and everything that was written next to them.
fn forget(config: &Path) -> std::io::Result<()> {
    chronicle::forget(config)?;
    let _ = std::fs::remove_dir(chronicle::folder(config));
    for file in store::files(config) {
        match std::fs::remove_file(file) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    let _ = std::fs::remove_dir(store::backup_folder(config));
    if crate::instance::is_usual(config) {
        if let Some(folder) = config.parent() {
            // Stays if something else is in there.
            let _ = std::fs::remove_dir(folder);
        }
    }
    Ok(())
}

fn ask(words: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    note!("asked: {words}");
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(words),
            w!("barometer"),
            style | MB_SETFOREGROUND,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_a_shortcut() {
        let folder = std::env::temp_dir().join(format!("barometer-link-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = std::env::current_exe().unwrap();
        let shortcut = folder.join(SHORTCUT);
        make_shortcut(&program, &shortcut).unwrap();
        assert!(std::fs::metadata(&shortcut).unwrap().len() > 100);
        std::fs::remove_dir_all(folder).unwrap();
        assert!(!is_installed());
        assert!(home().unwrap().ends_with(r"Programs\barometer"));
    }

    #[test]
    fn forgets_everything() {
        let folder = std::env::temp_dir().join(format!("barometer-forget-{}", std::process::id()));
        let config = folder.join("config.toml");
        store::save(&config, &Default::default()).unwrap();
        store::save(&config, &Default::default()).unwrap();
        store::change_notes(&config, |notes| notes.welcomed = true).unwrap();
        std::fs::write(folder.join("mine.txt"), "").unwrap();
        forget(&config).unwrap();
        let left: Vec<_> = std::fs::read_dir(&folder).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "{left:?}");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
