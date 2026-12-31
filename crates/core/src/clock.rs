//! Local date and time, as far as history, quiet hours and seasons need it.

use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

impl Stamp {
    pub fn minute_of_day(self) -> i32 {
        (self.hour * 60 + self.minute) as i32
    }

    /// Such as `2027-01-31`, which also sorts by date.
    pub fn date(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Minutes since the start of 1970, for finding out how far apart two are.
    pub fn minutes(self) -> i64 {
        // Howard Hinnant's days_from_civil: years start in March, so that the
        // leap day comes last.
        let year = i64::from(self.year) - i64::from(self.month <= 2);
        let era = year.div_euclid(400);
        let year_of_era = year.rem_euclid(400);
        let month = (i64::from(self.month) + 9) % 12;
        let day_of_year = (153 * month + 2) / 5 + i64::from(self.day) - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        let days = era * 146_097 + day_of_era - 719_468;
        days * 1440 + i64::from(self.minute_of_day())
    }

    /// The opposite of [`Self::minutes`].
    pub fn from_minutes(minutes: i64) -> Self {
        let days = minutes.div_euclid(1440) + 719_468;
        let rest = minutes.rem_euclid(1440) as u32;
        let era = days.div_euclid(146_097);
        let day_of_era = days.rem_euclid(146_097);
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted = (5 * day_of_year + 2) / 153;
        let month = if shifted < 10 {
            shifted + 3
        } else {
            shifted - 9
        };
        Self {
            year: (year_of_era + era * 400 + i64::from(month <= 2)) as i32,
            month: month as u32,
            day: (day_of_year - (153 * shifted + 2) / 5 + 1) as u32,
            hour: rest / 60,
            minute: rest % 60,
        }
    }

    /// Reads `2027-01-31` or `2027-01-31 23:59`.
    pub fn parse(text: &str) -> Option<Self> {
        let (date, time) = text.trim().split_once(' ').unwrap_or((text.trim(), "0:0"));
        let mut date = date.split('-').map(|part| part.parse::<u32>().ok());
        let (year, month, day) = (date.next()??, date.next()??, date.next()??);
        let time = parse_time(time)? as u32;
        let valid = date.next().is_none() && (1..=12).contains(&month) && (1..=31).contains(&day);
        valid.then_some(Self {
            year: year as i32,
            month,
            day,
            hour: time / 60,
            minute: time % 60,
        })
    }
}

impl fmt::Display for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {:02}:{:02}", self.date(), self.hour, self.minute)
    }
}

/// Minutes since midnight, from `7:05` or `22:30`.
pub fn parse_time(text: &str) -> Option<i32> {
    let (hour, minute) = text.trim().split_once(':')?;
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if !digits(hour) || !digits(minute) {
        return None;
    }
    let (hour, minute): (i32, i32) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

/// Whether a time of day is within hours that may go past midnight. Hours that
/// aren't both filled in are never reached.
pub fn within(minute: i32, from: &str, to: &str) -> bool {
    match (parse_time(from), parse_time(to)) {
        (Some(from), Some(to)) if from <= to => (from..to).contains(&minute),
        (Some(from), Some(to)) => minute >= from || minute < to,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_survive_the_way_there_and_back() {
        for (text, minutes) in [
            ("1970-01-01 00:00", 0),
            ("2000-02-29 12:30", 15_863_790),
            ("2027-01-01 23:59", 29_980_799),
        ] {
            let stamp = Stamp::parse(text).unwrap();
            assert_eq!(stamp.to_string(), text);
            assert_eq!(stamp.minutes(), minutes, "{text}");
            assert_eq!(Stamp::from_minutes(minutes), stamp);
        }
        for day in 0..1500 {
            let stamp = Stamp::from_minutes(28_000_000 + day * 1440);
            assert_eq!(Stamp::parse(&stamp.to_string()), Some(stamp));
        }
        for bad in ["", "2027", "2027-13-01", "2027-01-32", "2027-01-01 25:00"] {
            assert_eq!(Stamp::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn hours_may_go_past_midnight() {
        assert!(within(600, "9:00", "17:00"));
        assert!(!within(1020, "9:00", "17:00"));
        assert!(within(1430, "22:00", "7:00") && within(60, "22:00", "7:00"));
        assert!(!within(600, "22:00", "7:00"));
        assert!(!within(600, "", "7:00") && !within(600, "24:00", "7:00"));
    }
}
