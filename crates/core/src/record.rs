//! The history on disk: one line for each minute, in a file for each day that
//! any spreadsheet can open. Also the summaries after a game.

use std::time::{Duration, Instant};

use crate::clock::Stamp;
use crate::format;
use crate::lang::{fill, tr};
use crate::metrics::Snapshot;
use crate::reading::Reading;
use crate::settings::Settings;

/// What is kept, in the order of the columns.
pub const KEPT: [Reading; 13] = [
    Reading::CpuUse,
    Reading::CpuTemp,
    Reading::CpuPower,
    Reading::GpuUse,
    Reading::GpuTemp,
    Reading::GpuPower,
    Reading::Ram,
    Reading::Vram,
    Reading::NetDown,
    Reading::NetUp,
    Reading::DiskUse,
    Reading::Battery,
    Reading::Fps,
];

/// The average and the highest value of some time.
pub type Pair = (f64, f64);

/// One minute, or several after [`condense`].
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub time: Stamp,
    pub values: [Option<Pair>; KEPT.len()],
}

#[derive(Clone, Copy, Debug, Default)]
struct Sum {
    sum: f64,
    count: f64,
    highest: f64,
}

impl Sum {
    fn add(&mut self, value: f64) {
        self.highest = if self.count > 0.0 {
            self.highest.max(value)
        } else {
            value
        };
        self.sum += value;
        self.count += 1.0;
    }

    fn pair(&self) -> Option<Pair> {
        (self.count > 0.0).then_some((self.sum / self.count, self.highest))
    }
}

fn numbers(snapshot: &Snapshot) -> [Option<f64>; KEPT.len()] {
    KEPT.map(|reading| {
        let value = snapshot.value(&reading.into()).ok()?;
        Some(value.number).filter(|number| number.is_finite())
    })
}

/// Collects samples until a minute is over.
#[derive(Default)]
pub struct Recorder {
    minute: Option<Stamp>,
    sums: [Sum; KEPT.len()],
}

impl Recorder {
    /// Returns the minute before, once the next one has begun.
    pub fn push(&mut self, snapshot: &Snapshot, time: Stamp) -> Option<Row> {
        let done = match self.minute {
            Some(minute) if minute != time => self.finish(),
            _ => None,
        };
        self.minute = Some(time);
        for (sum, number) in self.sums.iter_mut().zip(numbers(snapshot)) {
            if let Some(number) = number {
                sum.add(number);
            }
        }
        done
    }

    /// What there is of the current minute.
    pub fn finish(&mut self) -> Option<Row> {
        let time = self.minute.take()?;
        let sums = std::mem::take(&mut self.sums);
        Some(Row {
            time,
            values: sums.map(|sum| sum.pair()),
        })
    }
}

/// The first line of every file.
pub fn header() -> String {
    let mut line = String::from("time");
    for reading in KEPT {
        let key = reading.key();
        line += &format!(",{key} average,{key} highest");
    }
    line
}

fn short(number: f64) -> String {
    let text = format!("{number:.2}");
    text.trim_end_matches('0').trim_end_matches('.').into()
}

impl Row {
    pub fn to_csv(&self) -> String {
        let mut line = self.time.to_string();
        for pair in self.values {
            line += &match pair {
                Some((average, highest)) => format!(",{},{}", short(average), short(highest)),
                None => ",,".into(),
            };
        }
        line
    }
}

/// Reads a file. The order of the columns may be that of another version.
pub fn parse(text: &str) -> Vec<Row> {
    let mut lines = text.lines();
    let names: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
    let columns = KEPT.map(|reading| {
        let place = |kind: &str| {
            let name = format!("{} {kind}", reading.key());
            names.iter().position(|n| *n == name)
        };
        Some((place("average")?, place("highest")?))
    });
    lines
        .filter_map(|line| {
            let cells: Vec<&str> = line.split(',').collect();
            let number = |index: usize| cells.get(index)?.parse::<f64>().ok();
            Some(Row {
                time: Stamp::parse(cells.first()?)?,
                values: columns.map(|place| {
                    let (average, highest) = place?;
                    Some((number(average)?, number(highest)?))
                }),
            })
        })
        .collect()
}

/// Puts rows of so many minutes together, for long times. Times without any
/// row stay out.
pub fn condense(rows: &[Row], minutes: i64) -> Vec<Row> {
    let mut result: Vec<(i64, Row, [f64; KEPT.len()])> = Vec::new();
    for row in rows {
        let bucket = row.time.minutes().div_euclid(minutes);
        match result.last_mut() {
            Some((last, together, counts)) if *last == bucket => {
                for index in 0..KEPT.len() {
                    let Some((average, highest)) = row.values[index] else {
                        continue;
                    };
                    let count = &mut counts[index];
                    let (sum, top) = together.values[index].unwrap_or((0.0, highest));
                    // The average so far counts as often as it has rows.
                    let average = (sum * *count + average) / (*count + 1.0);
                    together.values[index] = Some((average, top.max(highest)));
                    *count += 1.0;
                }
            }
            _ => {
                let counts = row
                    .values
                    .map(|pair| if pair.is_some() { 1.0 } else { 0.0 });
                let time = Stamp::from_minutes(bucket * minutes);
                let row = Row {
                    time,
                    values: row.values,
                };
                result.push((bucket, row, counts));
            }
        }
    }
    result.into_iter().map(|(_, row, _)| row).collect()
}

/// Shorter ones aren't worth a summary.
pub const SHORTEST_GAME: Duration = Duration::from_secs(5 * 60);
/// A look at something else for less than this doesn't end a game.
const PAUSE: Duration = Duration::from_secs(90);

/// Watches one game from its start to its end.
#[derive(Default)]
pub struct Games {
    current: Option<Game>,
}

struct Game {
    name: String,
    start: (Instant, Stamp),
    last_seen: Instant,
    sums: [Sum; KEPT.len()],
}

/// How a game went.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub name: String,
    pub start: Stamp,
    pub minutes: i64,
    pub values: [Option<Pair>; KEPT.len()],
}

impl Games {
    /// `game` is the name of the one being played. Returns a session when it
    /// is over.
    pub fn push(
        &mut self,
        game: Option<&str>,
        snapshot: &Snapshot,
        time: Stamp,
    ) -> Option<Session> {
        let now = snapshot.captured_at;
        let over = self.current.as_ref().is_some_and(|current| {
            let other = game.is_some_and(|name| name != current.name);
            other || now.saturating_duration_since(current.last_seen) > PAUSE
        });
        let done = if over { self.finish() } else { None };
        if let Some(name) = game {
            let current = self.current.get_or_insert_with(|| Game {
                name: name.into(),
                start: (now, time),
                last_seen: now,
                sums: Default::default(),
            });
            current.last_seen = now;
            for (sum, number) in current.sums.iter_mut().zip(numbers(snapshot)) {
                if let Some(number) = number {
                    sum.add(number);
                }
            }
        }
        done
    }

    pub fn finish(&mut self) -> Option<Session> {
        let game = self.current.take()?;
        let played = game.last_seen.saturating_duration_since(game.start.0);
        (played >= SHORTEST_GAME).then(|| Session {
            name: game.name,
            start: game.start.1,
            minutes: (played.as_secs() / 60) as i64,
            values: game.sums.map(|sum| sum.pair()),
        })
    }
}

impl Session {
    pub fn value(&self, reading: Reading) -> Option<Pair> {
        let index = KEPT.iter().position(|kept| *kept == reading)?;
        self.values[index]
    }

    /// The first line of the file with all sessions.
    pub fn header() -> String {
        header().replacen("time", "time,game,minutes", 1)
    }

    pub fn to_csv(&self) -> String {
        let row = Row {
            time: self.start,
            values: self.values,
        };
        // A name must not look like two columns, or like a formula.
        let name: String = self
            .name
            .chars()
            .map(|c| {
                if matches!(c, ',' | '"' | '\n' | '\r') {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let name = name.trim_start_matches(['=', '+', '-', '@']);
        let time = self.start.to_string();
        row.to_csv()
            .replacen(&time, &format!("{time},{name},{}", self.minutes), 1)
    }

    pub fn parse(text: &str) -> Vec<Self> {
        let mut lines = text.lines();
        let header = lines.next().unwrap_or_default();
        let rest = header.replacen("time,game,minutes", "time", 1);
        lines
            .filter_map(|line| {
                let mut cells = line.splitn(4, ',');
                let (time, name) = (cells.next()?, cells.next()?);
                let minutes = cells.next()?.parse().ok()?;
                let row = format!("{rest}\n{time},{}", cells.next().unwrap_or_default());
                let row = parse(&row).pop()?;
                Some(Self {
                    name: name.into(),
                    start: row.time,
                    minutes,
                    values: row.values,
                })
            })
            .collect()
    }

    /// Such as `Processor temperature: 71°C on average, 84°C at most`.
    pub fn lines(&self, settings: &Settings) -> Vec<String> {
        [
            Reading::CpuTemp,
            Reading::GpuTemp,
            Reading::Fps,
            Reading::CpuUse,
            Reading::GpuUse,
        ]
        .into_iter()
        .filter_map(|reading| {
            let (average, highest) = self.value(reading)?;
            let text = |number: f64| {
                let value = crate::reading::Value::number(number);
                format::value(reading, Some(&value), settings.units())
            };
            let title = tr(reading.about().title);
            Some(fill(
                tr("{}: {} on average, {} at most"),
                &[title, &text(average), &text(highest)],
            ))
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Stamp {
        Stamp::parse(text).unwrap()
    }

    fn sample(now: Instant, cpu: f64, temperature: Option<f64>) -> Snapshot {
        Snapshot {
            cpu: Some(cpu),
            cpu_temp: temperature,
            ..Snapshot::empty(now)
        }
    }

    #[test]
    fn a_minute_becomes_a_line_and_back() {
        let mut recorder = Recorder::default();
        let now = Instant::now();
        let first = at("2027-01-01 12:00");
        assert!(recorder.push(&sample(now, 10.0, None), first).is_none());
        assert!(recorder.push(&sample(now, 25.5, None), first).is_none());
        let next = at("2027-01-01 12:01");
        let row = recorder.push(&sample(now, 1.0, Some(60.0)), next).unwrap();
        assert_eq!(row.values[0], Some((17.75, 25.5)));
        let line = row.to_csv();
        assert!(line.starts_with("2027-01-01 12:00,17.75,25.5,,,"), "{line}");
        assert_eq!(line.split(',').count(), header().split(',').count());
        let last = recorder.finish().unwrap();
        let text = format!("{}\n{line}\nrubbish\n{}\n", header(), last.to_csv());
        assert_eq!(parse(&text), [row, last]);
    }

    #[test]
    fn long_times_are_put_together() {
        let row = |minute: i64, value: Option<Pair>| {
            let mut values = [None; KEPT.len()];
            values[0] = value;
            Row {
                time: Stamp::from_minutes(29_980_800 + minute),
                values,
            }
        };
        let rows = [
            row(0, Some((10.0, 20.0))),
            row(1, None),
            row(2, Some((20.0, 90.0))),
            row(3, Some((60.0, 70.0))),
            row(7, None),
        ];
        let condensed = condense(&rows, 5);
        assert_eq!(condensed.len(), 2);
        assert_eq!(condensed[0].values[0], Some((30.0, 90.0)));
        assert_eq!(condensed[1].time, Stamp::from_minutes(29_980_805));
        assert_eq!(condensed[1].values[0], None);
    }

    #[test]
    fn a_game_ends_when_it_stays_away() {
        let mut games = Games::default();
        let start = Instant::now();
        let time = at("2027-01-01 20:00");
        let mut play = |second: u64, game: Option<&str>, temperature: f64| {
            let now = start + Duration::from_secs(second);
            games.push(game, &sample(now, 50.0, Some(temperature)), time)
        };
        for step in 0..16 {
            let temperature = if step % 2 == 0 { 60.0 } else { 80.0 };
            assert!(play(step * 40, Some("game.exe"), temperature).is_none());
            // A short look at the desktop.
            assert!(play(step * 40 + 20, None, 20.0).is_none());
        }
        assert!(play(650, None, 20.0).is_none());
        let session = play(700, None, 20.0).unwrap();
        assert_eq!((session.name.as_str(), session.minutes), ("game.exe", 10));
        assert_eq!(session.value(Reading::CpuTemp), Some((70.0, 80.0)));
        let lines = session.lines(&Settings::default());
        assert_eq!(
            lines[0],
            "Processor temperature: 70°C on average, 80°C at most"
        );
        let text = format!("{}\n{}\n", Session::header(), session.to_csv());
        assert_eq!(Session::parse(&text), [session]);
        // Too short.
        assert!(play(1000, Some("other.exe"), 60.0).is_none());
        assert!(play(1060, Some("game.exe"), 60.0).is_none());
    }

    #[test]
    fn names_cannot_break_the_file() {
        let session = Session {
            name: "=cmd|' /C calc'!A0, \"x\"".into(),
            start: at("2027-01-01 20:00"),
            minutes: 7,
            values: [None; KEPT.len()],
        };
        let line = session.to_csv();
        assert!(line.contains(",cmd|") && !line.contains('"'));
        let count = Session::header().split(',').count();
        assert_eq!(line.split(',').count(), count);
    }
}
