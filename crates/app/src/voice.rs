//! The language and the sounds.

use std::path::Path;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Globalization::GetUserDefaultLocaleName;
use windows::Win32::Media::Audio::*;

use barometer_core::lang::Language;
use barometer_core::rules::USUAL_SOUND;

use crate::note;

/// The language to use, which is Windows' own unless one was chosen.
pub fn language(chosen: Language) -> Language {
    let mut name = [0u16; 85];
    let length = unsafe { GetUserDefaultLocaleName(&mut name) };
    let length = usize::try_from(length).unwrap_or(1).saturating_sub(1);
    chosen.resolve(&String::from_utf16_lossy(&name[..length]))
}

/// Plays a sound file, or the usual sound of Windows.
pub fn play(sound: &str) {
    let sound = sound.to_owned();
    // Reading a file could take a moment.
    std::thread::spawn(move || {
        let usual = sound == USUAL_SOUND || !Path::new(&sound).is_file();
        let (name, flags) = if usual {
            ("SystemNotification", SND_ALIAS)
        } else {
            (sound.as_str(), SND_FILENAME)
        };
        let name = HSTRING::from(name);
        let flags = flags | SND_SYNC | SND_SYSTEM;
        if !unsafe { PlaySoundW(PCWSTR(name.as_ptr()), None, flags) }.as_bool() {
            note!("the sound could not be played");
        }
    });
}
