//! Translations. The English text itself is the key.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    /// The language that Windows uses, if barometer knows it.
    #[default]
    Automatic,
    English,
    Ukrainian,
}

impl Language {
    /// `system` is Windows' own language, such as `uk-UA`.
    pub fn resolve(self, system: &str) -> Self {
        match self {
            Self::Automatic if system.to_ascii_lowercase().starts_with("uk") => Self::Ukrainian,
            Self::Automatic => Self::English,
            chosen => chosen,
        }
    }

    /// The code for web pages and voices.
    pub fn code(self) -> &'static str {
        match self {
            Self::Ukrainian => "uk",
            _ => "en",
        }
    }
}

static UKRAINIAN: AtomicU8 = AtomicU8::new(0);

/// Changes the language of the whole program.
pub fn choose(language: Language) {
    UKRAINIAN.store(u8::from(language == Language::Ukrainian), Relaxed);
}

pub fn chosen() -> Language {
    if UKRAINIAN.load(Relaxed) == 1 {
        Language::Ukrainian
    } else {
        Language::English
    }
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static TABLE: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let lines = include_str!("uk.txt").lines();
        let mut table = HashMap::new();
        let mut english = None;
        for line in lines.filter(|line| !line.is_empty() && !line.starts_with('#')) {
            match english.take() {
                None => english = Some(line),
                Some(key) => {
                    table.insert(key, line);
                }
            }
        }
        table
    })
}

/// The text in the chosen language, or the English one if nobody translated it.
pub fn tr(english: &str) -> &str {
    #[cfg(debug_assertions)]
    missing::note(english);
    if chosen() != Language::Ukrainian {
        return english;
    }
    table().get(english).copied().unwrap_or(english)
}

/// Collects the texts that were shown and have no translation. The tests show
/// everything there is, so that none is forgotten.
#[cfg(debug_assertions)]
pub mod missing {
    use std::collections::BTreeSet;
    use std::sync::{Mutex, PoisonError};

    static TEXTS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

    pub(super) fn note(english: &str) {
        // An arrow or a number is the same everywhere.
        let has_words = english.bytes().any(|byte| byte.is_ascii_lowercase());
        if has_words && !super::table().contains_key(english) {
            let mut texts = TEXTS.lock().unwrap_or_else(PoisonError::into_inner);
            texts.insert(english.to_owned());
        }
    }

    pub fn texts() -> Vec<String> {
        let texts = TEXTS.lock().unwrap_or_else(PoisonError::into_inner);
        texts.iter().cloned().collect()
    }
}

/// Puts the values in place of each `{}`.
pub fn fill(template: &str, values: &[&str]) -> String {
    let mut parts = template.split("{}");
    let mut text = parts.next().unwrap_or_default().to_owned();
    let mut values = values.iter();
    for part in parts {
        text.push_str(values.next().unwrap_or(&""));
        text.push_str(part);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_windows_unless_told_otherwise() {
        use Language::{Automatic, English, Ukrainian};
        assert_eq!(Automatic.resolve("uk-UA"), Ukrainian);
        assert_eq!(Automatic.resolve("de-DE"), English);
        assert_eq!(English.resolve("uk-UA"), English);
    }

    #[test]
    fn fills_in_values() {
        assert_eq!(fill("{} of {}", &["1", "2"]), "1 of 2");
        assert_eq!(fill("nothing", &["1"]), "nothing");
        assert_eq!(fill("{} and {}", &["1"]), "1 and ");
    }

    #[test]
    fn translations_keep_the_places_for_values() {
        let table = table();
        assert!(table.len() > 5);
        for (english, other) in table {
            assert_eq!(
                english.matches("{}").count(),
                other.matches("{}").count(),
                "{english}"
            );
            assert!(!is_ascii_words(other) || english == other, "{other}");
        }
    }

    /// A line in the wrong place would pair English with English.
    fn is_ascii_words(text: &str) -> bool {
        text.is_ascii() && text.bytes().filter(u8::is_ascii_lowercase).count() > 6
    }
}
