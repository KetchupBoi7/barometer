//! Version numbers, for telling whether a release is newer.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// Reads `1.2.3`, also with a `v` in front as in the names of releases.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
        let mut next = || {
            let part = parts.next()?;
            // `parse` alone would also take "+1".
            let digits = part.bytes().all(|byte| byte.is_ascii_digit());
            part.parse().ok().filter(|_| digits)
        };
        let version = Self(next()?, next()?, next()?);
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes() {
        for (text, expected) in [
            ("0.1.0", Some(Version(0, 1, 0))),
            ("v12.0.34", Some(Version(12, 0, 34))),
            ("1.2", None),
            ("1.2.3.4", None),
            ("1.2.3-beta", None),
            ("1.+2.3", None),
            ("", None),
            ("vv1.2.3", None),
        ] {
            assert_eq!(Version::parse(text), expected, "{text}");
        }
        assert_eq!(Version(1, 20, 3).to_string(), "1.20.3");
    }

    #[test]
    fn compares_numbers_and_not_letters() {
        let version = |text| Version::parse(text).unwrap();
        assert!(version("0.10.0") > version("0.9.9"));
        assert!(version("1.0.0") > version("0.99.99"));
        assert!(version("v0.2.0") == version("0.2.0"));
    }
}
