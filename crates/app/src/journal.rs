//! What happened, for finding out why something doesn't work. It is kept in a
//! file next to the settings and never leaves this PC by itself.

use std::fmt::Arguments;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Instant;

use crate::clock;

/// Started with `--verbose`: tells everything, in the terminal.
pub static VERBOSE: AtomicBool = AtomicBool::new(false);

/// With the settings that it belongs to.
static FILE: Mutex<Option<(PathBuf, File)>> = Mutex::new(None);

/// When it gets longer than this, it starts again. The one before is kept.
const LONGEST: u64 = 256 * 1024;

pub fn is_verbose() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

/// Details that only help while watching: printed with `--verbose`.
#[macro_export]
macro_rules! log {
    ($($part:tt)*) => {
        if $crate::journal::is_verbose() {
            $crate::journal::tell(format_args!($($part)*));
        }
    };
}

/// Something worth knowing later, which goes into the file.
#[macro_export]
macro_rules! note {
    ($($part:tt)*) => {
        $crate::journal::write(&format!($($part)*))
    };
}

/// Prints a line, after the seconds since the first one.
pub fn tell(text: Arguments) {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    eprintln!("{:.2} {text}", START.elapsed().as_secs_f64());
}

pub fn path(config: &Path) -> PathBuf {
    config.with_extension("log")
}

pub fn older_path(config: &Path) -> PathBuf {
    config.with_extension("log.old")
}

/// Starts writing to the file, or stops.
pub fn keep(config: &Path, on: bool) {
    let mut file = FILE.lock().unwrap_or_else(PoisonError::into_inner);
    if !on {
        *file = None;
    } else if file.is_none() {
        *file = open(config);
    }
}

fn open(config: &Path) -> Option<(PathBuf, File)> {
    let path = path(config);
    if std::fs::metadata(&path).is_ok_and(|about| about.len() > LONGEST) {
        let _ = std::fs::rename(&path, older_path(config));
    }
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let file = OpenOptions::new().create(true).append(true).open(path);
    Some((config.into(), file.ok()?))
}

pub fn write(text: &str) {
    if is_verbose() {
        tell(format_args!("{text}"));
    }
    // Not even a crash while writing may cause another one.
    let mut kept = FILE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some((config, file)) = kept.as_mut() else {
        return;
    };
    let _ = writeln!(file, "{} {text}", clock::now());
    if file.metadata().is_ok_and(|about| about.len() > LONGEST) {
        let config = std::mem::take(config);
        *kept = None;
        *kept = open(&config);
    }
}

/// The last lines of the file.
pub fn latest(config: &Path, lines: usize) -> String {
    let text = std::fs::read(path(config)).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_latest_lines() {
        let folder = std::env::temp_dir().join(format!("barometer-log-{}", std::process::id()));
        let config = folder.join("config.toml");
        keep(&config, true);
        for number in 0..5 {
            note!("line {number}");
        }
        keep(&config, false);
        note!("nobody hears this");
        let read = latest(&config, 2);
        assert_eq!(read.lines().count(), 2);
        assert!(read.ends_with("line 4"), "{read}");

        // It starts again in time, also without a new start of the program.
        keep(&config, true);
        let long = "a".repeat(LONGEST as usize / 10);
        for number in 0..25 {
            note!("{long} {number}");
        }
        keep(&config, false);
        let size = |path: PathBuf| std::fs::metadata(path).unwrap().len();
        assert!(size(path(&config)) < LONGEST);
        assert!((LONGEST..LONGEST * 5 / 4).contains(&size(older_path(&config))));
        assert!(latest(&config, 1).ends_with(" 24"));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
