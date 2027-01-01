//! Keeps the history on this PC: a file for each day, and one with games.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Result, Write};
use std::path::{Path, PathBuf};

use barometer_core::clock::Stamp;
use barometer_core::metrics::Snapshot;
use barometer_core::record::{self, Games, Recorder, Row, Session};
use barometer_core::settings::Settings;

use crate::{clock, note};

const GAMES_FILE: &str = "games.csv";

pub struct Chronicle {
    config: PathBuf,
    recorder: Recorder,
    games: Games,
    /// The day on which old files were last removed.
    cleaned: String,
}

pub fn folder(config: &Path) -> PathBuf {
    config.with_extension("history")
}

fn day_file(config: &Path, date: &str) -> PathBuf {
    folder(config).join(format!("{date}.csv"))
}

impl Chronicle {
    pub fn new(config: PathBuf) -> Self {
        Self {
            config,
            recorder: Recorder::default(),
            games: Games::default(),
            cleaned: String::new(),
        }
    }

    /// Returns a game that has just ended.
    pub fn add(
        &mut self,
        snapshot: &Snapshot,
        settings: &Settings,
        game: Option<&str>,
    ) -> Option<Session> {
        let time = clock::now();
        let done = self.recorder.push(snapshot, time);
        if settings.record_days > 0 {
            if let Some(row) = done {
                let file = day_file(&self.config, &row.time.date());
                if let Err(error) = append(&file, &record::header(), &row.to_csv()) {
                    note!("the history could not be saved: {error}");
                }
            }
        }
        if self.cleaned != time.date() {
            self.cleaned = time.date();
            clean(&self.config, time, settings.record_days);
        }
        let game = game.filter(|_| settings.game_summary);
        let session = self.games.push(game, snapshot, time)?;
        if settings.record_days > 0 {
            let file = folder(&self.config).join(GAMES_FILE);
            if let Err(error) = append(&file, &Session::header(), &session.to_csv()) {
                note!("the game could not be saved: {error}");
            }
        }
        Some(session)
    }
}

/// Adds a line to a file. One with other columns, from another version, is
/// written anew first.
fn append(file: &Path, header: &str, line: &str) -> Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let first = first_line(file);
    if first.as_deref() != Some(header) {
        let old = match read(file) {
            // Somebody holds it. The next line comes in a minute.
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
            old => old.unwrap_or_default(),
        };
        let mut text = format!("{header}\n");
        if header == record::header() {
            for row in record::parse(&old) {
                text += &format!("{}\n", row.to_csv());
            }
        } else {
            for session in Session::parse(&old) {
                text += &format!("{}\n", session.to_csv());
            }
        }
        std::fs::write(file, text)?;
    }
    writeln!(OpenOptions::new().append(true).open(file)?, "{line}")
}

/// Also if another program saved it in an encoding of its own.
fn read(file: &Path) -> Result<String> {
    Ok(String::from_utf8_lossy(&std::fs::read(file)?).into_owned())
}

fn first_line(file: &Path) -> Option<String> {
    use std::io::{BufRead, BufReader};
    let mut line = String::new();
    BufReader::new(std::fs::File::open(file).ok()?)
        .read_line(&mut line)
        .ok()?;
    Some(line.trim_end().to_owned())
}

/// The dates there is a history of, the oldest first.
pub fn days(config: &Path) -> Vec<String> {
    let Ok(files) = std::fs::read_dir(folder(config)) else {
        return Vec::new();
    };
    let mut days: Vec<String> = files
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            let date = name.strip_suffix(".csv")?.to_owned();
            Stamp::parse(&date).map(|_| date)
        })
        .collect();
    days.sort();
    days
}

fn clean(config: &Path, now: Stamp, kept_days: i32) {
    let oldest = now.minutes() - i64::from(kept_days) * 1440;
    for day in days(config) {
        let old = Stamp::parse(&day).is_some_and(|day| day.minutes() < oldest - 1440);
        if old || kept_days == 0 {
            let _ = std::fs::remove_file(day_file(config, &day));
        }
    }
}

/// What was recorded since then.
pub fn load(config: &Path, since: Stamp) -> Vec<Row> {
    let mut rows = Vec::new();
    for day in days(config) {
        if day >= since.date() {
            let text = read(&day_file(config, &day)).unwrap_or_default();
            let read = record::parse(&text);
            rows.extend(read.into_iter().filter(|row| row.time >= since));
        }
    }
    rows
}

/// The games that were played, the latest first.
pub fn games(config: &Path) -> Vec<Session> {
    let text = read(&folder(config).join(GAMES_FILE)).unwrap_or_default();
    let mut sessions = Session::parse(&text);
    sessions.reverse();
    sessions
}

/// Removes all of it.
pub fn forget(config: &Path) -> Result<()> {
    for day in days(config) {
        std::fs::remove_file(day_file(config, &day))?;
    }
    match std::fs::remove_file(folder(config).join(GAMES_FILE)) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn keeps_some_days() {
        let folder = std::env::temp_dir().join(format!("barometer-history-{}", std::process::id()));
        let config = folder.join("config.toml");
        let row = |text: &str| Row {
            time: Stamp::parse(text).unwrap(),
            values: [Some((1.0, 2.0)); record::KEPT.len()],
        };
        let rows = [
            row("2027-01-01 10:00"),
            row("2027-01-04 23:59"),
            row("2027-01-05 00:00"),
        ];
        for row in &rows {
            let file = day_file(&config, &row.time.date());
            append(&file, &record::header(), &row.to_csv()).unwrap();
        }
        assert_eq!(load(&config, Stamp::parse("2027-01-01").unwrap()), rows);
        let since = Stamp::parse("2027-01-04 12:00").unwrap();
        assert_eq!(load(&config, since), rows[1..]);
        // A file with other columns keeps what both have.
        let file = day_file(&config, "2027-01-05");
        std::fs::write(
            &file,
            "time,cpuUse average,cpuUse highest\n2027-01-05 00:00,3,4\n",
        )
        .unwrap();
        append(&file, &record::header(), &rows[2].to_csv()).unwrap();
        let read = load(&config, Stamp::parse("2027-01-05").unwrap());
        assert_eq!(read.len(), 2);
        assert_eq!(read[1], rows[2]);
        // Held by another program, it stays as it is.
        let before = std::fs::read(&file).unwrap();
        let held = OpenOptions::new().read(true).share_mode(0).open(&file);
        assert!(append(&file, &record::header(), &rows[2].to_csv()).is_err());
        drop(held);
        assert_eq!(std::fs::read(&file).unwrap(), before);
        clean(&config, Stamp::parse("2027-01-05 12:00").unwrap(), 2);
        assert_eq!(days(&config), ["2027-01-04", "2027-01-05"]);
        clean(&config, Stamp::parse("2027-01-05 12:00").unwrap(), 0);
        assert!(days(&config).is_empty());
        assert!(games(&config).is_empty());
        forget(&config).unwrap();
        std::fs::remove_dir_all(folder).unwrap();
    }
}
