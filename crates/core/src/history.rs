//! CPU and GPU history, and the line segments drawn from it.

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
}

/// Connected points, in logical pixels from the graph's top left.
pub type Run = Vec<(f32, f32)>;

impl History {
    /// A `None` value is kept so the graph shows a gap there.
    pub fn push(&mut self, time: Instant, value: Option<f64>, seconds: i32) {
        let value = value.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 100.0));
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

    /// Splits the history into lines, leaving gaps where samples are missing.
    pub fn runs(
        &self,
        seconds: i32,
        update_interval: i32,
        width: f64,
        height: f64,
        end: Instant,
    ) -> Vec<Run> {
        if seconds <= 0 || width <= 1.0 || height <= 2.0 {
            return Vec::new();
        }
        let window = f64::from(seconds);
        let mut runs: Vec<Run> = Vec::new();
        let mut previous: Option<Instant> = None;
        for sample in &self.samples {
            let age = end.saturating_duration_since(sample.time).as_secs_f64();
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
                (1.0 + (100.0 - value) / 100.0 * (height - 2.0)) as f32,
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
        let runs = history.runs(60, 1, 60.0, 12.0, start + Duration::from_secs(1));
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
        assert_eq!(missing.runs(60, 1, 60.0, 12.0, end).len(), 2);

        let (late, start) = history(&[
            (0, Some(1.0)),
            (1, Some(1.0)),
            (10, Some(1.0)),
            (11, Some(1.0)),
        ]);
        let end = start + Duration::from_secs(11);
        assert_eq!(late.runs(60, 1, 60.0, 12.0, end).len(), 2);
    }

    #[test]
    fn a_single_reading_draws_nothing() {
        let (history, start) = history(&[(0, Some(50.0))]);
        assert!(history.runs(60, 1, 60.0, 12.0, start).is_empty());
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
        let (history, _) = history(&[(0, Some(250.0)), (1, Some(f64::NAN))]);
        assert_eq!(history.samples[0].value, Some(100.0));
        assert_eq!(history.samples[1].value, None);
    }
}
