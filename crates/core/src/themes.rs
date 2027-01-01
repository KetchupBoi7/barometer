//! Ready-made looks, looks for the seasons, and codes for sharing a look.

use toml::Table;

use crate::clock::Stamp;
use crate::code;
use crate::settings::{Settings, LOOK_KEYS};

pub struct Theme {
    pub name: &'static str,
    /// Only what differs from the usual look.
    look: &'static str,
}

/// Size and font are about reading well, so a theme leaves them alone unless
/// it names them. Following the seasons isn't a look by itself.
const KEPT: [&str; 4] = ["fontSize", "fontFamily", "textOpacity", "followSeasons"];

pub const ALL: [Theme; 9] = [
    Theme {
        name: "barometer",
        look: "",
    },
    Theme {
        name: "Windows accent",
        look: "colorBy = \"accent\"\ngraphStyle = \"area\"",
    },
    Theme {
        name: "Heat",
        look: "colorBy = \"heat\"\ngraphStyle = \"area\"\npulse = true",
    },
    Theme {
        name: "Rounded card",
        look: "background = \"card\"\nborder = true\ndividers = true\ncornerRadius = 8",
    },
    Theme {
        name: "Terminal",
        look: "adaptiveColors = false\ntextColor = \"#6BE38A\"\ngraphColor = \"#2EA043\"\n\
               warningColor = \"#E3B341\"\ncriticalColor = \"#F47067\"\ngraphStyle = \"columns\"\n\
               fontFamily = \"Consolas\"",
    },
    Theme {
        name: "Amber",
        look: "adaptiveColors = false\ntextColor = \"#F5B041\"\ngraphColor = \"#CA8A20\"\n\
               warningColor = \"#FF8C42\"\ncriticalColor = \"#FF5C5C\"\ngraphStyle = \"area\"",
    },
    Theme {
        name: "Neon",
        look: "adaptiveColors = false\ntextColor = \"#E9D5FF\"\ngraphColor = \"#22D3EE\"\n\
               warningColor = \"#FACC15\"\ncriticalColor = \"#F472B6\"\ngraphStyle = \"area\"\n\
               background = \"card\"\nbackgroundColor = \"#1E1038\"\nbackgroundOpacity = 85\n\
               cornerRadius = 10",
    },
    Theme {
        name: "Icons",
        look: "labels = \"icons\"\ngraphStyle = \"area\"\ncolorBy = \"accent\"",
    },
    Theme {
        name: "Easy to see",
        look: "colorBlind = true\nalertMarks = true\nboldText = true\nfontSize = 12\n\
               textOpacity = 100",
    },
];

/// A month and a day in it.
type Day = (u32, u32);

/// With the first and the last day. A month may end later than it really does.
const SEASONS: [(Theme, Day, Day); 6] = [
    (
        Theme {
            name: "Holidays",
            look: "adaptiveColors = false\ngraphColor = \"#E05252\"\nwarningColor = \"#E3B341\"\n\
                   criticalColor = \"#FF6B6B\"\ngraphStyle = \"area\"\nlabels = \"icons\"",
        },
        (12, 15),
        (1, 2),
    ),
    (
        Theme {
            name: "Halloween",
            look: "adaptiveColors = false\ngraphColor = \"#F28C28\"\nwarningColor = \"#B57EDC\"\n\
                   criticalColor = \"#FF5C5C\"\ngraphStyle = \"columns\"",
        },
        (10, 24),
        (11, 1),
    ),
    (
        Theme {
            name: "Winter",
            look: "adaptiveColors = false\ngraphColor = \"#7CC7F2\"\nwarningColor = \"#E3B341\"\n\
                   criticalColor = \"#FF6B6B\"\ngraphStyle = \"area\"",
        },
        (12, 1),
        (2, 31),
    ),
    (
        Theme {
            name: "Spring",
            look: "adaptiveColors = false\ngraphColor = \"#6FCF7F\"\nwarningColor = \"#F2A0C0\"\n\
                   criticalColor = \"#E85D75\"\ngraphStyle = \"area\"",
        },
        (3, 1),
        (5, 31),
    ),
    (
        Theme {
            name: "Summer",
            look: "adaptiveColors = false\ngraphColor = \"#F2B632\"\nwarningColor = \"#F27D42\"\n\
                   criticalColor = \"#E5484D\"\ngraphStyle = \"area\"",
        },
        (6, 1),
        (8, 31),
    ),
    (
        Theme {
            name: "Autumn",
            look: "adaptiveColors = false\ngraphColor = \"#D9822B\"\nwarningColor = \"#D4B106\"\n\
                   criticalColor = \"#D64545\"\ngraphStyle = \"area\"",
        },
        (9, 1),
        (11, 31),
    ),
];

impl Theme {
    /// The settings that make up this look, also those it puts back to normal.
    pub fn changes(&self) -> Table {
        look_of(&self.look.parse().unwrap_or_default())
    }

    pub fn apply(&self, settings: &mut Settings) {
        settings.change(&self.changes());
        settings.sanitize();
    }

    /// Whether these settings look like this theme.
    pub fn is_used(&self, settings: &Settings) -> bool {
        let table = settings.to_table();
        let changes = self.changes();
        changes
            .iter()
            .all(|(key, value)| table.get(key) == Some(value))
    }
}

/// A whole look from the few settings that differ from the usual one.
fn look_of(differences: &Table) -> Table {
    let mut look = Settings::default().to_table();
    look.retain(|key, _| LOOK_KEYS.contains(&key) && !KEPT.contains(&key));
    let known = |key: &&String| LOOK_KEYS.contains(&key.as_str()) && *key != "followSeasons";
    for key in differences.keys().filter(known) {
        look.insert(key.clone(), differences[key].clone());
    }
    look
}

pub fn seasons() -> impl Iterator<Item = &'static Theme> {
    SEASONS.iter().map(|(theme, ..)| theme)
}

/// The look for a day of the year. Short seasons come before the long ones.
pub fn of_season(date: Stamp) -> Option<&'static Theme> {
    let day = (date.month, date.day);
    SEASONS
        .iter()
        .find(|(_, first, last)| {
            if first <= last {
                (*first..=*last).contains(&day)
            } else {
                day >= *first || day <= *last
            }
        })
        .map(|(theme, ..)| theme)
}

const PREFIX: &str = "barometer-look:";

/// A code that gives others the same look.
pub fn share(settings: &Settings) -> String {
    let usual = Settings::default().to_table();
    let mut look = settings.to_table();
    look.retain(|key, value| {
        LOOK_KEYS.contains(&key) && key != "followSeasons" && usual.get(key) != Some(value)
    });
    let text = toml::to_string(&look).unwrap_or_default();
    format!("{PREFIX}{}", code::encode(text.as_bytes()))
}

/// Takes over the look from a code. Nothing else in it counts.
pub fn receive(settings: &mut Settings, text: &str) -> bool {
    let look = text
        .trim()
        .strip_prefix(PREFIX)
        .and_then(code::decode)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| text.parse::<Table>().ok());
    let Some(look) = look else { return false };
    settings.change(&look_of(&look));
    settings.sanitize();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_contain_only_valid_looks() {
        for theme in ALL.iter().chain(seasons()) {
            let look: Table = theme.look.parse().unwrap();
            for key in look.keys() {
                assert!(LOOK_KEYS.contains(&key.as_str()), "{}: {key}", theme.name);
            }
            let mut settings = Settings::default();
            assert!(settings.change(&look).is_empty(), "{}", theme.name);
            let before = settings.clone();
            assert!(settings.sanitize().is_empty(), "{}", theme.name);
            assert_eq!(settings, before);
        }
    }

    #[test]
    fn a_theme_replaces_the_one_before() {
        let mut settings = Settings {
            width: 300,
            font_size: 12,
            ..Settings::default()
        };
        let named = |name| ALL.iter().find(|t| t.name == name).unwrap();
        named("Neon").apply(&mut settings);
        assert!(named("Neon").is_used(&settings));
        named("barometer").apply(&mut settings);
        assert!(named("barometer").is_used(&settings) && !named("Neon").is_used(&settings));
        assert_eq!((settings.width, settings.font_size), (300, 12));
        assert!(settings.background_color.is_empty());
    }

    #[test]
    fn every_day_has_a_season() {
        let name = |month, day| {
            let date = Stamp {
                month,
                day,
                ..Stamp::default()
            };
            of_season(date).unwrap().name
        };
        assert_eq!(name(12, 24), "Holidays");
        assert_eq!(name(1, 2), "Holidays");
        assert_eq!(name(1, 3), "Winter");
        assert_eq!(name(12, 1), "Winter");
        assert_eq!(name(10, 31), "Halloween");
        assert_eq!(name(11, 2), "Autumn");
        for month in 1..=12 {
            for day in 1..=31 {
                name(month, day);
            }
        }
    }

    #[test]
    fn a_code_carries_the_look_and_nothing_else() {
        let mut settings = Settings {
            width: 300,
            left_click: crate::action::Action::Run("bad.exe".into()),
            ..Settings::default()
        };
        ALL[4].apply(&mut settings);
        let code = share(&settings);
        assert!(!code.contains(char::is_whitespace));
        let mut other = Settings::default();
        assert!(receive(&mut other, &format!(" {code}\n")));
        assert_eq!(other.text_color, settings.text_color);
        assert_eq!(
            (other.width, &other.left_click),
            (410, &Settings::default().left_click)
        );

        let sneaky = format!(
            "{PREFIX}{}",
            code::encode(b"leftClick = \"run:bad.exe\"\nborder = true")
        );
        assert!(receive(&mut other, &sneaky));
        assert!(other.border && other.left_click == Settings::default().left_click);
        for bad in ["", "hello", "barometer-look:!!", "barometer-look:TWFu"] {
            assert!(!receive(&mut other, bad), "{bad}");
        }
    }
}
