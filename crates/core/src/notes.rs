//! What barometer remembers between starts without anyone setting it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::clock::Stamp;

/// How long a card can be away before it counts as sold.
const FORGET_AFTER_DAYS: i64 = 30;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Notes {
    /// The first start is over.
    pub welcomed: bool,
    /// When GitHub was last asked for a new version.
    pub last_check: String,
    /// No reminder about a new version until then.
    pub quiet_until: String,
    /// A new version that waits next to the program for the next start, and its
    /// checksum.
    pub ready: String,
    pub ready_sha256: String,
    /// The version that ran last, to tell when there was an update.
    pub version: String,
    /// The profile chosen in the menu, if any.
    pub profile: String,
    /// The folder that keeps the settings of several PCs the same, and the
    /// fingerprint of what all of them had last.
    pub sync_folder: String,
    pub synced: String,
    /// Graphics cards, and when each was last there.
    pub cards: BTreeMap<String, String>,
}

impl Notes {
    /// A damaged file only costs what it says.
    pub fn from_toml(text: &str) -> Self {
        toml::from_str(text).unwrap_or_default()
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }

    /// Writes down which cards are there. Returns whether something changed,
    /// which happens once a day.
    pub fn see_cards(&mut self, present: &[String], now: Stamp) -> bool {
        let before = self.cards.clone();
        let recent = |seen: &str| {
            let days = |stamp: Stamp| stamp.minutes().div_euclid(24 * 60);
            Stamp::parse(seen).is_some_and(|seen| days(now) - days(seen) <= FORGET_AFTER_DAYS)
        };
        self.cards.retain(|_, seen| recent(seen));
        for card in present {
            let seen = self.cards.get(card).and_then(|seen| Stamp::parse(seen));
            if seen.is_none_or(|seen| seen.date() != now.date()) {
                self.cards.insert(card.clone(), now.to_string());
            }
        }
        self.cards != before
    }

    /// A card that was there before and isn't now.
    pub fn lost_card(&self, present: &[String]) -> Option<&str> {
        let mut known = self.cards.keys().map(String::as_str);
        known.find(|card| !present.iter().any(|p| p == card))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_a_lost_card_and_forgets_it_later() {
        let at = |text: &str| Stamp::parse(text).unwrap();
        let cards = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let (both, one) = (cards(&["NVIDIA", "Intel"]), cards(&["Intel"]));
        let mut notes = Notes::default();
        assert!(notes.see_cards(&both, at("2026-12-20 10:00")));
        assert!(!notes.see_cards(&both, at("2026-12-20 11:00")));
        assert_eq!(notes.lost_card(&both), None);
        assert!(notes.see_cards(&one, at("2026-12-27 10:00")));
        assert_eq!(notes.lost_card(&one), Some("NVIDIA"));
        let read = Notes::from_toml(&notes.to_toml());
        assert_eq!(read, notes);
        assert!(notes.see_cards(&one, at("2027-02-01 10:00")));
        assert_eq!(notes.lost_card(&one), None);
        assert_eq!(Notes::from_toml("cards = 5"), Notes::default());
    }
}
