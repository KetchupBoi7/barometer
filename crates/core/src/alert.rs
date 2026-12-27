//! Warning and critical levels, with a margin that stops flicker.

/// How far a reading must fall below a threshold before the alert clears.
pub const RELEASE_MARGIN: f64 = 3.0;

/// When a reading turns into a warning, and when into something worse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Threshold {
    pub warning: i32,
    pub critical: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AlertLevel {
    #[default]
    Normal,
    Warning,
    Critical,
}

impl AlertLevel {
    /// The next level for `value`, given the level shown before it.
    pub fn next(self, value: Option<f64>, threshold: Threshold) -> Self {
        let Some(value) = value.filter(|v| v.is_finite()) else {
            return Self::Normal;
        };
        let warning = f64::from(threshold.warning);
        let critical = f64::from(threshold.critical);
        if value >= critical || (self == Self::Critical && value >= critical - RELEASE_MARGIN) {
            Self::Critical
        } else if value >= warning || (self != Self::Normal && value >= warning - RELEASE_MARGIN) {
            Self::Warning
        } else {
            Self::Normal
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AlertLevel::{self, *};
    use super::Threshold;

    const LIMIT: Threshold = Threshold {
        warning: 75,
        critical: 85,
    };

    fn next(previous: AlertLevel, value: f64) -> AlertLevel {
        previous.next(Some(value), LIMIT)
    }

    #[test]
    fn rises_at_the_threshold() {
        assert_eq!(next(Normal, 74.9), Normal);
        assert_eq!(next(Normal, 75.0), Warning);
        assert_eq!(next(Normal, 85.0), Critical);
    }

    #[test]
    fn releases_three_points_lower() {
        assert_eq!(next(Warning, 72.0), Warning);
        assert_eq!(next(Warning, 71.9), Normal);
        assert_eq!(next(Critical, 82.0), Critical);
        assert_eq!(next(Critical, 81.9), Warning);
        assert_eq!(next(Critical, 71.9), Normal);
    }

    #[test]
    fn missing_readings_clear_the_alert() {
        assert_eq!(Critical.next(None, LIMIT), Normal);
        assert_eq!(Critical.next(Some(f64::NAN), LIMIT), Normal);
    }
}
