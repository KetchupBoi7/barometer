//! The address of a reading on another PC, such as
//! `192.168.1.20:8790/cpuTemp?key=secret`.

use std::fmt;
use std::str::FromStr;

use crate::reading::Slot;

pub const PORT: u16 = 8790;

#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    pub host: String,
    pub port: u16,
    pub slot: Slot,
    pub key: String,
}

impl Remote {
    /// Where all the readings of that PC are.
    pub fn url(&self) -> String {
        let key = if self.key.is_empty() {
            String::new()
        } else {
            format!("?key={}", self.key)
        };
        format!("http://{}:{}/api/readings{key}", self.host, self.port)
    }
}

impl FromStr for Remote {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let text = text.trim();
        let text = text.strip_prefix("http://").unwrap_or(text);
        let (place, reading) = text.split_once('/').ok_or(())?;
        let (host, port) = match place.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().map_err(|_| ())?),
            None => (place, PORT),
        };
        let (slot, key) = reading.split_once("?key=").unwrap_or((reading, ""));
        let good = |text: &str| {
            text.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        if host.is_empty() || !good(host) || !good(key) {
            return Err(());
        }
        Ok(Self {
            host: host.into(),
            port,
            slot: slot.parse()?,
            key: key.into(),
        })
    }
}

impl fmt::Display for Remote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}/{}", self.host, self.port, self.slot)?;
        if self.key.is_empty() {
            Ok(())
        } else {
            write!(f, "?key={}", self.key)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reading::Reading;

    #[test]
    fn reads_and_writes_addresses() {
        let remote: Remote = "gaming-pc/cpuTemp".parse().unwrap();
        assert_eq!(
            (remote.port, &remote.slot.reading),
            (PORT, &Reading::CpuTemp)
        );
        assert_eq!(remote.url(), "http://gaming-pc:8790/api/readings");
        let text = "192.168.1.20:9000/gpuTemp:Intel?key=ab-3_";
        let remote: Remote = text.parse().unwrap();
        assert_eq!(remote.slot, Slot::new(Reading::GpuTemp, "Intel"));
        assert_eq!(remote.to_string(), text);
        assert_eq!(
            remote.url(),
            "http://192.168.1.20:9000/api/readings?key=ab-3_"
        );
        for bad in [
            "",
            "pc",
            "pc/unknown",
            "a b/cpuTemp",
            "pc:x/cpuTemp",
            "/cpuTemp",
            "a@b/cpuUse",
        ] {
            assert!(bad.parse::<Remote>().is_err(), "{bad}");
        }
    }
}
