//! The same settings on several PCs, through a folder that another program
//! keeps the same on all of them.

use toml::Table;

use crate::config::Config;

/// What belongs to a PC rather than to the person who uses it. These stay out
/// of the shared file.
const OWN_KEYS: &[&str] = &[
    "gpuAdapter",
    "gpuMemoryMode",
    "networkAdapter",
    "cpuTempSensor",
    "gpuTempSensor",
    "windowsThermalZoneFilter",
    "monitor",
    "leftOffset",
    "keepAwake",
    "keepScreensOn",
    "blackOff",
    "server",
    "serverPort",
    "serverNetwork",
    "serverKey",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    /// The shared file gets the settings of this PC.
    Send,
    /// This PC gets the shared ones.
    Take,
}

/// Compares fingerprints: of the settings here, of the shared ones and of what
/// both had when they were last the same.
pub fn decide(own: &str, shared: Option<&str>, agreed: &str, own_is_newer: bool) -> Step {
    match shared {
        None => Step::Send,
        Some(shared) if shared == own => Step::Nothing,
        Some(shared) if shared == agreed => Step::Send,
        Some(_) if own == agreed => Step::Take,
        // Both changed, so the last change wins.
        Some(_) if own_is_newer => Step::Send,
        Some(_) => Step::Take,
    }
}

/// What the shared file contains.
pub fn shared_part(config: &Config) -> String {
    let mut table: Table = config.to_toml().parse().unwrap_or_default();
    // Monitors have other names on every PC.
    table.remove("monitors");
    for key in OWN_KEYS {
        table.remove(*key);
    }
    toml::to_string(&table).unwrap_or_default()
}

/// The shared settings with what belongs to this PC. `None` if the file can't
/// be read, for example because only a part of it has arrived.
pub fn take(own: &Config, shared: &str) -> Option<Config> {
    let shared = shared.trim_start_matches('\u{feff}');
    if shared.trim().is_empty() || shared.parse::<Table>().is_err() {
        return None;
    }
    let mut config = Config::from_toml(shared).0;
    let mut kept = own.base.to_table();
    kept.retain(|key, _| OWN_KEYS.contains(&key));
    config.base.change(&kept);
    config.monitors.clone_from(&own.monitors);
    Some(config)
}

/// Tells whether two texts are the same without keeping either of them. This
/// is FNV-1a.
pub fn fingerprint(text: &str) -> String {
    let hash = text.bytes().fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
    });
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Layer;
    use crate::settings::Settings;

    #[test]
    fn the_side_that_changed_wins() {
        assert_eq!(decide("a", None, "", false), Step::Send);
        assert_eq!(decide("a", Some("a"), "", false), Step::Nothing);
        assert_eq!(decide("b", Some("a"), "a", false), Step::Send);
        assert_eq!(decide("a", Some("b"), "a", true), Step::Take);
        assert_eq!(decide("b", Some("c"), "a", true), Step::Send);
        assert_eq!(decide("b", Some("c"), "a", false), Step::Take);
    }

    #[test]
    fn keeps_what_belongs_to_the_pc() {
        let mut here = Config::from(Settings {
            gpu_adapter: "Card of this PC".into(),
            server_key: "secret".into(),
            left_offset: 77,
            ..Settings::default()
        });
        here.monitors.push(Layer {
            name: "monitor".into(),
            ..Layer::default()
        });
        let there = Config::from(Settings {
            gpu_adapter: "Another card".into(),
            font_size: 18,
            ..Settings::default()
        });
        let shared = shared_part(&there);
        assert!(!shared.contains("Another card"));
        assert!(!shared_part(&here).contains("secret"));
        let merged = take(&here, &shared).unwrap();
        assert_eq!(merged.base.font_size, 18);
        assert_eq!(merged.base.gpu_adapter, "Card of this PC");
        assert_eq!(merged.base.server_key, "secret");
        assert_eq!(merged.base.left_offset, 77);
        assert_eq!(merged.monitors, here.monitors);
        // Afterwards both have the same.
        assert_eq!(shared_part(&merged), shared);
    }

    #[test]
    fn leaves_a_damaged_file_alone() {
        let own = Config::default();
        assert!(take(&own, "").is_none());
        assert!(take(&own, "width = ").is_none());
        assert!(take(&own, "\u{feff}width = 300").is_some());
    }

    #[test]
    fn tells_texts_apart() {
        // From the reference implementation.
        assert_eq!(fingerprint(""), "cbf29ce484222325");
        assert_eq!(fingerprint("a"), "af63dc4c8601ec8c");
        assert_ne!(fingerprint("width = 300"), fingerprint("width = 301"));
    }
}
