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
        for line in lines.filter(|line| !line.is_empty() && !line.starts_with("# ")) {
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
    use std::path::Path;

    use super::*;
    use crate::action::Action;
    use crate::item::{ready_made_views, Look};
    use crate::reading::Reading;
    use crate::themes;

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

    #[test]
    fn every_text_has_a_translation() {
        let mut texts: Vec<String> = Vec::new();
        for reading in Reading::ALL {
            texts.extend([reading.about().title, reading.about().group.title()].map(str::to_owned));
        }
        texts.extend(Action::choices().map(|(_, title)| title.to_owned()));
        texts.extend(Look::ALL.iter().map(|(_, title)| (*title).to_owned()));
        texts.extend(themes::ALL.iter().map(|theme| theme.name.to_owned()));
        texts.extend(ready_made_views().into_iter().map(|view| view.name));
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut folders = vec![crates.to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|ending| ending == "rs") {
                    let source = std::fs::read_to_string(path).unwrap();
                    let program = source.split("#[cfg(test)]\nmod tests {").next().unwrap();
                    // Where a text is translated, and reasons that are later.
                    for before in ["tr(", "Idle(", "NoHardware(", "NotAllowed(", "NotSet("] {
                        let calls = program.split(before).skip(1);
                        texts.extend(calls.filter_map(|after| literal(after.trim_start())));
                    }
                }
            }
        }
        assert!(texts.len() > 400, "only {} texts", texts.len());
        texts.retain(|text| {
            let has_words = text.bytes().any(|byte| byte.is_ascii_lowercase());
            has_words && !table().contains_key(text.as_str())
        });
        assert!(texts.is_empty(), "not in uk.txt: {texts:#?}");
    }

    /// The string that some source code begins with.
    fn literal(source: &str) -> Option<String> {
        let mut rest = source.strip_prefix('"')?.chars();
        let mut text = String::new();
        loop {
            match rest.next()? {
                '"' => return Some(text),
                '\\' => match rest.next()? {
                    'n' => text.push('\n'),
                    'u' => {
                        let code: String = rest.by_ref().take_while(|c| *c != '}').collect();
                        let code = u32::from_str_radix(code.trim_start_matches('{'), 16).ok()?;
                        text.push(char::from_u32(code)?);
                    }
                    // The text goes on in the next line of the source.
                    '\n' => {
                        let line = rest.as_str().trim_start();
                        rest = line.chars();
                    }
                    other => text.push(other),
                },
                other => text.push(other),
            }
        }
    }

    /// A line in the wrong place would pair English with English.
    fn is_ascii_words(text: &str) -> bool {
        text.is_ascii() && text.bytes().filter(u8::is_ascii_lowercase).count() > 6
    }
}
