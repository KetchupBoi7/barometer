//! Key combinations such as `Ctrl+Alt+M`, written the way the mod does.

use std::fmt;

const F1: u32 = 0x70;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Windows' code for the key.
    pub key: u32,
}

impl Hotkey {
    /// Empty text means no hotkey. Otherwise any of Ctrl, Alt, Shift and Win
    /// with one letter, digit or F1 to F24.
    pub fn parse(text: &str) -> Result<Option<Self>, &'static str> {
        if text.is_empty() {
            return Ok(None);
        }
        let mut hotkey = Self::default();
        for part in text.split('+') {
            let part = part.trim().to_ascii_lowercase();
            let modifier = match part.as_str() {
                "" => return Err("A part of the combination is missing"),
                "ctrl" => Some(&mut hotkey.ctrl),
                "alt" => Some(&mut hotkey.alt),
                "shift" => Some(&mut hotkey.shift),
                "win" => Some(&mut hotkey.win),
                _ => None,
            };
            if let Some(pressed) = modifier {
                if std::mem::replace(pressed, true) {
                    return Err("The same key is in it twice");
                }
                continue;
            }
            if hotkey.key != 0 {
                return Err("Only one letter, digit or function key is allowed");
            }
            hotkey.key =
                key(&part).ok_or("Use Ctrl, Alt, Shift or Win with A to Z, 0 to 9 or F1 to F24")?;
        }
        if hotkey.key == 0 {
            return Err("It needs a letter, digit or function key");
        }
        Ok(Some(hotkey))
    }
}

fn key(name: &str) -> Option<u32> {
    let bytes = name.as_bytes();
    if let [letter] = bytes {
        return letter
            .is_ascii_alphanumeric()
            .then(|| u32::from(letter.to_ascii_uppercase()));
    }
    let number = name.strip_prefix('f')?;
    if number.starts_with('0') || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number: u32 = number.parse().ok()?;
    (1..=24).contains(&number).then(|| F1 + number - 1)
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (pressed, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.win, "Win"),
        ] {
            if pressed {
                write!(f, "{name}+")?;
            }
        }
        match char::from_u32(self.key) {
            Some(letter) if letter.is_ascii_alphanumeric() && self.key < F1 => {
                write!(f, "{letter}")
            }
            _ => write!(f, "F{}", self.key.saturating_sub(F1) + 1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_combinations() {
        assert_eq!(Hotkey::parse(""), Ok(None));
        for (text, written) in [
            ("Ctrl+Alt+M", "Ctrl+Alt+M"),
            (" win + shift + 7 ", "Shift+Win+7"),
            ("f9", "F9"),
            ("alt+F24", "Alt+F24"),
        ] {
            let hotkey = Hotkey::parse(text).unwrap().unwrap();
            assert_eq!(hotkey.to_string(), written);
            assert_eq!(Hotkey::parse(written), Ok(Some(hotkey)));
        }
        let hotkey = Hotkey::parse("ctrl+m").unwrap().unwrap();
        assert_eq!((hotkey.ctrl, hotkey.key), (true, 0x4D));
        assert_eq!(Hotkey::parse("F12").unwrap().unwrap().key, 0x7B);
    }

    #[test]
    fn refuses_what_the_mod_refuses() {
        for text in [
            "Ctrl",
            "Ctrl+",
            "+M",
            "Ctrl+Ctrl+M",
            "Ctrl+M+N",
            "F0",
            "F25",
            "F01",
            "Ctrl+Space",
            "Ctrl+é",
            "f+",
        ] {
            assert!(Hotkey::parse(text).is_err(), "{text}");
        }
    }
}
