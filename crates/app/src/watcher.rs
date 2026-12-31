//! Looks for a new version once a day, if the user wants that.

use std::path::{Path, PathBuf};
use std::time::Duration;

use barometer_core::clock::Stamp;
use barometer_core::lang::{fill, tr};
use barometer_core::version::Version;

use crate::tray::{Message, TrayLink};
use crate::{clock, log, note, store, update};

/// Right after signing in, there may be no connection yet.
const FIRST: Duration = Duration::from_secs(60);
const LOOK_AGAIN: Duration = Duration::from_secs(10 * 60);
/// After GitHub couldn't be reached.
const RETRY: Duration = Duration::from_secs(60 * 60);
const DAY: i64 = 24 * 60;

pub fn start(config: PathBuf, tray: TrayLink) {
    std::thread::spawn(move || {
        greet(&config, &tray);
        std::thread::sleep(FIRST);
        loop {
            let pause = match look(&config, &tray) {
                Ok(()) => LOOK_AGAIN,
                Err(problem) => {
                    log!("no news about versions: {problem}");
                    RETRY
                }
            };
            std::thread::sleep(pause);
        }
    });
}

/// Says so when this version runs for the first time after another one.
fn greet(config: &Path, tray: &TrayLink) {
    let before = store::load_notes(config).version;
    if before == update::VERSION {
        return;
    }
    let _ = store::change_notes(config, |notes| notes.version = update::VERSION.into());
    if before.is_empty() {
        return;
    }
    note!("version {before} was here before");
    if Version::parse(&before).is_some_and(|before| before < update::own_version()) {
        tray.notify(Message {
            title: fill(tr("barometer is now version {}"), &[update::VERSION]),
            text: tr("Click to see what's new.").into(),
            opens: Some("updates"),
        });
    }
}

fn is_due(last: &str, now: Stamp) -> bool {
    // A clock that was wrong must not stop it for years.
    Stamp::parse(last).is_none_or(|last| !(0..DAY).contains(&(now.minutes() - last.minutes())))
}

fn look(config: &Path, tray: &TrayLink) -> Result<(), String> {
    let settings = store::load(config).0.base;
    if !settings.check_updates {
        return Ok(());
    }
    let notes = store::load_notes(config);
    let now = clock::now();
    if !is_due(&notes.last_check, now) {
        return Ok(());
    }
    let releases = update::releases()?;
    let _ = store::change_notes(config, |notes| notes.last_check = now.to_string());
    let Some(release) = update::newer(&releases, settings.beta_updates) else {
        return Ok(());
    };
    let version = release.version.to_string();
    let later = Stamp::parse(&notes.quiet_until).is_some_and(|until| now < until);
    if version == settings.skipped_version || later || version == notes.ready {
        return Ok(());
    }
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut text = tr("Click to see what's new.").to_owned();
    if settings.update_at_start
        && update::manager(&program).is_none()
        && update::may_write(&program)
    {
        update::prepare(release, &program, config)?;
        text = tr("It takes over the next time barometer starts.").into();
    }
    tray.notify(Message {
        title: fill(tr("barometer {} is here"), &[&version]),
        text,
        opens: Some("updates"),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_once_a_day() {
        let now = Stamp::parse("2027-01-10 12:00").unwrap();
        for (last, due) in [
            ("", true),
            ("2027-01-10 11:00", false),
            ("2027-01-09 12:01", false),
            ("2027-01-09 12:00", true),
            ("2031-01-01 00:00", true),
        ] {
            assert_eq!(is_due(last, now), due, "{last}");
        }
    }
}
