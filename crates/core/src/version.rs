//! Version numbers, for telling whether a release is newer.

use std::fmt;

/// Such as `1.2.3`, or `1.2.3-beta.4`, which comes before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32, pub Stage);

/// Betas are sorted before the finished version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Beta(u32),
    Finished,
}

impl Version {
    /// Also with a `v` in front as in the names of releases.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let (numbers, stage) = match text.split_once("-beta.") {
            Some((numbers, beta)) => (numbers, Stage::Beta(number(beta)?)),
            None => (text, Stage::Finished),
        };
        let mut parts = numbers.split('.');
        let mut next = || number(parts.next()?);
        let version = Self(next()?, next()?, next()?, stage);
        parts.next().is_none().then_some(version)
    }

    pub fn is_beta(self) -> bool {
        self.3 != Stage::Finished
    }
}

fn number(text: &str) -> Option<u32> {
    // `parse` alone would also take "+1".
    let digits = text.bytes().all(|byte| byte.is_ascii_digit());
    text.parse().ok().filter(|_| digits)
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)?;
        match self.3 {
            Stage::Beta(number) => write!(f, "-beta.{number}"),
            Stage::Finished => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes() {
        let finished = |a, b, c| Some(Version(a, b, c, Stage::Finished));
        for (text, expected) in [
            ("0.1.0", finished(0, 1, 0)),
            ("v12.0.34", finished(12, 0, 34)),
            ("1.2.3-beta.4", Some(Version(1, 2, 3, Stage::Beta(4)))),
            ("1.2", None),
            ("1.2.3.4", None),
            ("1.2.3-beta", None),
            ("1.2.3-beta.x", None),
            ("1.+2.3", None),
            ("", None),
            ("vv1.2.3", None),
        ] {
            assert_eq!(Version::parse(text), expected, "{text}");
        }
        for text in ["1.20.3", "0.4.0-beta.12"] {
            assert_eq!(Version::parse(text).unwrap().to_string(), text);
        }
    }

    #[test]
    fn compares_numbers_and_not_letters() {
        let version = |text| Version::parse(text).unwrap();
        assert!(version("0.10.0") > version("0.9.9"));
        assert!(version("1.0.0") > version("0.99.99"));
        assert!(version("v0.2.0") == version("0.2.0"));
        assert!(version("0.3.0-beta.10") > version("0.3.0-beta.9"));
        assert!(version("0.3.0") > version("0.3.0-beta.10"));
        assert!(version("0.3.0-beta.1") > version("0.2.9"));
        assert!(version("0.3.0-beta.1").is_beta() && !version("0.3.0").is_beta());
    }
}
