//! The history of a reading, and the lines and columns drawn from it.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sample {
    time: Instant,
    value: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct History {
    samples: VecDeque<Sample>,
    /// Columns are counted from here, so that they don't change while moving.
    start: Option<Instant>,
}

/// Left, top, width and height, in logical pixels.
pub type Column = [f32; 4];

/// The least width of a column with the space after it.
const COLUMN_STEP: f64 = 3.0;

/// Connected points, in logical pixels from the graph's top left.
pub type Run = Vec<(f32, f32)>;

impl History {
    /// A `None` value is kept so the graph shows a gap there.
    pub fn push(&mut self, time: Instant, value: Option<f64>, seconds: i32) {
        let value = value.filter(|v| v.is_finite());
        self.start.get_or_insert(time);
        self.samples.push_back(Sample { time, value });
        self.prune(time, seconds);
    }

    pub fn prune(&mut self, end: Instant, seconds: i32) {
        let window = Duration::from_secs(seconds.max(0) as u64);
        while self
            .samples
            .front()
            .is_some_and(|s| end.saturating_duration_since(s.time) > window)
        {
            self.samples.pop_front();
        }
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// Whether there is nothing left to show.
    pub fn is_empty(&self) -> bool {
        self.samples.iter().all(|sample| sample.value.is_none())
    }

    /// The highest value of the last seconds.
    pub fn peak(&self, seconds: i32, end: Instant) -> f64 {
        self.samples
            .iter()
            .filter(|sample| age(sample.time, end) <= f64::from(seconds))
            .filter_map(|sample| sample.value)
            .fold(0.0, f64::max)
    }

    /// The last values that weren't missing, in their order.
    pub fn latest(&self, count: usize) -> Vec<f64> {
        let mut values: Vec<f64> = self
            .samples
            .iter()
            .rev()
            .filter_map(|sample| sample.value)
            .take(count)
            .collect();
        values.reverse();
        values
    }

    /// The history as columns that each stand for the highest value of their
    /// time. `top` is the value that reaches the upper edge.
    pub fn columns(
        &self,
        seconds: i32,
        (width, height): (f64, f64),
        end: Instant,
        top: f64,
    ) -> Vec<(Column, f64)> {
        let Some(start) = self.start.filter(|_| seconds > 0 && width > COLUMN_STEP) else {
            return Vec::new();
        };
        let count = (width / COLUMN_STEP).floor().min(f64::from(seconds));
        let (step, time) = (width / count, f64::from(seconds) / count);
        let since = |time: Instant| -age(time, start);
        let mut columns: Vec<(i64, f64)> = Vec::new();
        for sample in &self.samples {
            let Some(value) = sample.value else { continue };
            let index = (since(sample.time) / time).floor() as i64;
            match columns.last_mut() {
                Some((last, highest)) if *last == index => *highest = highest.max(value),
                _ => columns.push((index, value)),
            }
        }
        let newest = (since(end) / time).floor();
        columns
            .into_iter()
            .filter_map(|(index, value)| {
                let right = width - (newest - index as f64) * step;
                let share = (value / top).clamp(0.0, 1.0);
                let tall = (share * height).max(1.0);
                let inside = right - step > -0.5 && right <= width + 0.5;
                inside.then_some((
                    [
                        (right - step) as f32,
                        (height - tall) as f32,
                        (step - 1.0) as f32,
                        tall as f32,
                    ],
                    share,
                ))
            })
            .collect()
    }

    /// Splits the history into lines, leaving gaps where samples are missing.
    /// `top` is the value that reaches the upper edge.
    pub fn runs(
        &self,
        seconds: i32,
        update_interval: i32,
        (width, height): (f64, f64),
        end: Instant,
        top: f64,
    ) -> Vec<Run> {
        if seconds <= 0 || width <= 1.0 || height <= 2.0 {
            return Vec::new();
        }
        let window = f64::from(seconds);
        let mut runs: Vec<Run> = Vec::new();
        let mut previous: Option<Instant> = None;
        for sample in &self.samples {
            let age = age(sample.time, end);
            let Some(value) = sample.value.filter(|_| age <= window) else {
                previous = None;
                continue;
            };
            let connected = previous.is_some_and(|before| {
                sample.time.duration_since(before).as_secs_f64() <= f64::from(update_interval) * 1.5
            });
            if !connected {
                runs.push(Run::new());
            }
            let point = (
                (width * (1.0 - age / window)) as f32,
                (1.0 + (1.0 - (value / top).clamp(0.0, 1.0)) * (height - 2.0)) as f32,
            );
            if let Some(run) = runs.last_mut() {
                run.push(point);
            }
            previous = Some(sample.time);
        }
        // One reading has no duration, so there is no line to draw.
        runs.retain(|run| run.len() >= 2);
        runs
    }
}

/// In seconds. Negative for a sample that is yet to come into view.
fn age(time: Instant, end: Instant) -> f64 {
    match end.checked_duration_since(time) {
        Some(age) => age.as_secs_f64(),
        None => -time.duration_since(end).as_secs_f64(),
    }
}

/// A round number that is at least this high, so that a graph's scale doesn't
/// change with every sample.
pub fn round_up(value: f64) -> f64 {
    if !value.is_finite() || value <= 0.0 {
        return 1.0;
    }
    let step = 10_f64.powf(value.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|factor| factor * step)
        .find(|top| *top >= value * 0.999)
        .unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history(values: &[(u64, Option<f64>)]) -> (History, Instant) {
        let start = Instant::now();
        let mut history = History::default();
        for (second, value) in values {
            history.push(start + Duration::from_secs(*second), *value, 60);
        }
        (history, start)
    }

    #[test]
    fn maps_age_and_value_to_the_graph() {
        let (history, start) = history(&[(0, Some(100.0)), (1, Some(0.0))]);
        let runs = history.runs(60, 1, (60.0, 12.0), start + Duration::from_secs(1), 100.0);
        assert_eq!(runs, vec![vec![(59.0, 1.0), (60.0, 11.0)]]);
    }

    #[test]
    fn missing_and_late_samples_leave_gaps() {
        let (missing, start) = history(&[
            (0, Some(1.0)),
            (1, Some(1.0)),
            (2, None),
            (3, Some(1.0)),
            (4, Some(1.0)),
        ]);
        let end = start + Duration::from_secs(4);
        assert_eq!(missing.runs(60, 1, (60.0, 12.0), end, 100.0).len(), 2);

        let (late, start) = history(&[
            (0, Some(1.0)),
            (1, Some(1.0)),
            (10, Some(1.0)),
            (11, Some(1.0)),
        ]);
        let end = start + Duration::from_secs(11);
        assert_eq!(late.runs(60, 1, (60.0, 12.0), end, 100.0).len(), 2);
    }

    #[test]
    fn a_single_reading_draws_nothing() {
        let (history, start) = history(&[(0, Some(50.0))]);
        assert!(history.runs(60, 1, (60.0, 12.0), start, 100.0).is_empty());
    }

    #[test]
    fn old_samples_age_out() {
        let (mut history, start) = history(&[(0, Some(1.0)), (1, Some(2.0)), (61, Some(3.0))]);
        assert_eq!(history.samples.len(), 2);
        history.prune(start + Duration::from_secs(200), 60);
        assert!(history.samples.is_empty());
    }

    #[test]
    fn values_are_clamped_and_nan_is_missing() {
        let (history, start) = history(&[(0, Some(250.0)), (1, Some(-9.0)), (2, Some(f64::NAN))]);
        let runs = history.runs(60, 1, (60.0, 12.0), start + Duration::from_secs(2), 100.0);
        assert_eq!(runs, vec![vec![(58.0, 1.0), (59.0, 11.0)]]);
        assert_eq!(history.samples[2].value, None);
        assert_eq!(history.peak(60, start), 250.0);
    }

    #[test]
    fn columns_keep_their_place_while_time_passes() {
        let values: Vec<(u64, Option<f64>)> =
            (0..60).map(|i| (i, Some((i % 7) as f64 * 10.0))).collect();
        let (history, start) = history(&values);
        let at = |ms: u64| {
            let end = start + Duration::from_millis(ms);
            history.columns(60, (60.0, 12.0), end, 100.0)
        };
        let columns = at(59_000);
        assert_eq!(columns.len(), 20);
        for ([x, y, width, height], share) in &columns {
            assert!(*x >= -0.5 && x + width <= 60.0 && *width == 2.0);
            assert!((y + height - 12.0).abs() < 1e-4 && *share <= 0.6);
        }
        // Nothing moves until a new column begins, and then by a whole one.
        assert_eq!(at(59_900), columns);
        assert_eq!(at(60_500)[0].1, columns[1].1);
    }

    #[test]
    fn scales_are_round_numbers() {
        for (value, top) in [
            (0.0, 1.0),
            (3.0, 5.0),
            (100.0, 100.0),
            (140_000.0, 200_000.0),
        ] {
            assert_eq!(round_up(value), top);
        }
    }
}
