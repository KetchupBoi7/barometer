//! Replacing this program with a newer release from GitHub.
//!
//! Nothing here runs by itself: the settings window asks when the user does.
//! A running program can't be overwritten, but it can be renamed. So the new
//! file takes the old one's name, and the old one goes once it has closed.

mod http;

use std::ffi::OsString;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Data::Json::JsonObject;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use barometer_core::version::Version;

use crate::{log, store, widget};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Where releases are listed. A fork can name its own when it is built.
const FEED: &str = match option_env!("BAROMETER_FEED") {
    Some(feed) => feed,
    None => "https://api.github.com/repos/KetchupBoi7/barometer/releases/latest",
};
const PAGE: PCWSTR = w!("https://github.com/KetchupBoi7/barometer/releases");
const FILE: &str = "barometer.exe";
/// Far more than a list or this program ever needs.
const LARGEST_LIST: usize = 4 << 20;
const LARGEST_PROGRAM: u64 = 100 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    url: String,
    size: u64,
    sha256: [u8; 32],
}

/// Opens the page with all releases in the browser.
pub fn open_page() {
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PAGE,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
}

/// The newest release, or `None` if this is it.
pub fn check() -> Result<Option<Release>, String> {
    let list = http::get(FEED, LARGEST_LIST, |_| true)?;
    let release = String::from_utf8(list)
        .ok()
        .and_then(|list| read_release(&list))
        .ok_or("GitHub's answer could not be read.")?;
    let own = Version::parse(VERSION);
    Ok(Some(release).filter(|release| own < Some(release.version)))
}

fn read_release(list: &str) -> Option<Release> {
    let list = JsonObject::Parse(&HSTRING::from(list)).ok()?;
    let version = list.GetNamedString(&"tag_name".into()).ok()?;
    let files = list.GetNamedArray(&"assets".into()).ok()?;
    (0..files.Size().ok()?).find_map(|index| {
        let file = files.GetObjectAt(index).ok()?;
        let text = |name: &str| Some(file.GetNamedString(&name.into()).ok()?.to_string_lossy());
        let release = Release {
            version: Version::parse(&version.to_string_lossy())?,
            url: text("browser_download_url")?,
            size: file.GetNamedNumber(&"size".into()).ok()? as u64,
            sha256: read_hash(text("digest")?.strip_prefix("sha256:")?)?,
        };
        // Only a feed that isn't encrypted itself may lead to such a file.
        let safe = release.url.starts_with("https://") || !FEED.starts_with("https://");
        let usable = safe && (1..=LARGEST_PROGRAM).contains(&release.size);
        (text("name")? == FILE && usable).then_some(release)
    })
}

fn read_hash(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut hash = [0; 32];
    for (index, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * index..2 * index + 2], 16).ok()?;
    }
    Some(hash)
}

fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    let mut hash = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }
        .is_ok()
        .then_some(hash)
}

/// Another name in the same folder, so that renaming never copies.
fn beside(program: &Path, ending: &str) -> PathBuf {
    let mut name = OsString::from(program);
    name.push(ending);
    name.into()
}

fn old_file(program: &Path) -> PathBuf {
    beside(program, ".update-old")
}

/// Downloads a release and puts it in the place of `program`. `progress` hears
/// how much is done, up to 1.0, and returns false to stop.
pub fn install(
    release: &Release,
    program: &Path,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<(), String> {
    let data = http::get(&release.url, release.size as usize, |done| {
        progress(done as f32 / release.size as f32)
    })?;
    if data.len() as u64 != release.size || sha256(&data) != Some(release.sha256) {
        return Err("The download was damaged. Nothing was changed.".into());
    }
    let new = beside(program, ".update-new");
    let result = std::fs::write(&new, data)
        .map_err(|error| match error.kind() {
            ErrorKind::PermissionDenied => {
                "barometer may not change its own folder. Move it to another one, or download the \
                 new version yourself."
                    .into()
            }
            _ => format!("The new version could not be saved: {error}"),
        })
        .and_then(|()| try_out(&new, release.version))
        .and_then(|()| {
            swap(program, &new)
                .map_err(|error| format!("The new version could not be put in place: {error}"))
        });
    if result.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    result
}

/// Makes sure that Windows starts the new file, before the old one is gone.
fn try_out(program: &Path, version: Version) -> Result<(), String> {
    const PATIENCE: Duration = Duration::from_secs(20);
    let blocked = |error| format!("Windows didn't start the new version: {error}");
    let mut child = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(blocked)?;
    let started = Instant::now();
    while child.try_wait().map_err(blocked)?.is_none() {
        if started.elapsed() > PATIENCE {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The new version didn't answer. Nothing was changed.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut answer = String::new();
    if let Some(mut output) = child.stdout.take() {
        let _ = output.read_to_string(&mut answer);
    }
    if answer.trim() == describe(&version.to_string()) {
        Ok(())
    } else {
        Err("The download is not the version it should be. Nothing was changed.".into())
    }
}

/// What `--version` prints.
pub fn describe(version: &str) -> String {
    format!("barometer {version}")
}

fn swap(program: &Path, new: &Path) -> std::io::Result<()> {
    let old = old_file(program);
    match std::fs::remove_file(&old) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    std::fs::rename(program, &old)?;
    std::fs::rename(new, program).inspect_err(|_| {
        // Nothing has taken its name, so this puts it back.
        let _ = std::fs::rename(&old, program);
    })
}

/// Starts the new version, with the widget if that was running.
pub fn restart(program: &Path, config: &Path) -> std::io::Result<()> {
    if widget::close(&[program, &old_file(program)]) {
        let mut widget = Command::new(program);
        if config != store::default_path() {
            widget.arg("--config").arg(config);
        }
        widget.spawn()?;
    }
    Command::new(program)
        .arg("--settings")
        .arg("--config")
        .arg(config)
        .spawn()?;
    Ok(())
}

/// Removes the version from before an update, which may still be closing.
pub fn clean_up() {
    let Ok(old) = std::env::current_exe().map(|program| old_file(&program)) else {
        return;
    };
    if !old.exists() {
        return;
    }
    std::thread::spawn(move || {
        for _ in 0..20 {
            match std::fs::remove_file(&old) {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    log!("old version not removed yet: {error}");
                }
                _ => return,
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn list(tag: &str, name: &str, url: &str, digest: &str) -> String {
        format!(
            r#"{{"tag_name": "{tag}", "body": "a \"quoted\" note", "assets": [
                {{"name": "notes.txt", "size": 3, "digest": null, "browser_download_url": "https://a/n"}},
                {{"name": "{name}", "size": 6277632, "digest": "{digest}", "browser_download_url": "{url}"}}
            ]}}"#
        )
    }

    #[test]
    fn reads_what_github_answers() {
        let digest = format!("sha256:{HASH}");
        let found = read_release(&list("v1.2.3", FILE, "https://a/b.exe", &digest)).unwrap();
        assert_eq!(found.version, Version(1, 2, 3));
        assert_eq!(
            (found.url.as_str(), found.size),
            ("https://a/b.exe", 6_277_632)
        );
        assert_eq!(Some(found.sha256), sha256(b"abc"));
        // Anything missing or odd means no update, rather than a guess.
        for list in [
            list("nightly", FILE, "https://a/b.exe", &digest),
            list("v1.2.3", "other.exe", "https://a/b.exe", &digest),
            list("v1.2.3", FILE, "http://a/b.exe", &digest),
            list("v1.2.3", FILE, "https://a/b.exe", "sha256:123"),
            list("v1.2.3", FILE, "https://a/b.exe", HASH),
            r#"{"tag_name": "v1.2.3", "assets": []}"#.into(),
            "[]".into(),
            "<html>".into(),
        ] {
            assert_eq!(read_release(&list), None, "{list}");
        }
    }

    #[test]
    fn swaps_files_and_puts_them_back() {
        let folder = std::env::temp_dir().join(format!("barometer-update-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("my barometer.exe");
        let new = beside(&program, ".update-new");
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        std::fs::write(&program, "one").unwrap();
        for (before, after) in [("one", "two"), ("two", "three")] {
            std::fs::write(&new, after).unwrap();
            swap(&program, &new).unwrap();
            assert_eq!(read(&program), after);
            assert_eq!(read(&old_file(&program)), before);
            assert!(!new.exists());
        }
        // Without a new file, the old one keeps its place.
        assert!(swap(&program, &new).is_err());
        assert_eq!(read(&program), "three");
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Needs the internet, so only when asked for:
    /// `cargo test -p barometer -- --ignored`
    #[test]
    #[ignore]
    fn the_real_release_matches_its_checksum() {
        let list = http::get(FEED, LARGEST_LIST, |_| true).unwrap();
        let release = read_release(&String::from_utf8(list).unwrap()).unwrap();
        let mut calls = 0;
        let data = http::get(&release.url, release.size as usize, |_| {
            calls += 1;
            true
        })
        .unwrap();
        assert!(calls > 1 && data.starts_with(b"MZ"));
        assert_eq!(sha256(&data), Some(release.sha256));
        assert!(http::get(&release.url, 1000, |_| true).is_err());
        assert!(http::get(&release.url, release.size as usize, |_| false).is_err());
    }
}
