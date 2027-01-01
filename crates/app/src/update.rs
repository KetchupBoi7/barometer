//! Replacing this program with another version from GitHub.
//!
//! A running program can't be overwritten, but it can be renamed. So the new
//! file takes the old one's name, and the old one goes once it has closed.

use std::ffi::OsString;
use std::io::{ErrorKind, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Data::Json::{JsonArray, JsonObject};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, WAIT_OBJECT_0,
};
use windows::Win32::Security::Cryptography::*;
use windows::Win32::System::Threading::{
    GetExitCodeProcess, WaitForSingleObject, CREATE_NO_WINDOW,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, ShellExecuteW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

use barometer_core::lang::{fill, tr};
use barometer_core::notes::Notes;
use barometer_core::version::{Stage, Version};

use crate::http::{self, Place, Problem};
use crate::{cli, json, note, store, widget};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Where releases are listed. A fork can name its own when it is built.
const FEED: &str = match option_env!("BAROMETER_FEED") {
    Some(feed) => feed,
    None => "https://api.github.com/repos/KetchupBoi7/barometer/releases?per_page=30",
};
/// The public half of the key that signs releases: 128 hexadecimal digits.
/// Built without one, the checksum that GitHub gives has to do.
const KEY: Option<&str> = match option_env!("BAROMETER_UPDATE_KEY") {
    // Empty is what GitHub gives for a variable that nobody set. Any other
    // length would let everything through.
    Some(key) if !key.is_empty() => {
        assert!(
            key.len() == 128,
            "BAROMETER_UPDATE_KEY has the wrong length"
        );
        Some(key)
    }
    _ => None,
};
const PAGE: PCWSTR = w!("https://github.com/KetchupBoi7/barometer/releases");
pub const FILE: &str = if cfg!(target_arch = "aarch64") {
    "barometer-arm64.exe"
} else {
    "barometer.exe"
};
/// Far more than a list or this program ever needs.
const LARGEST_LIST: usize = 8 << 20;
const LARGEST_PROGRAM: u64 = 100 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    /// What is new, in Markdown.
    pub notes: String,
    /// Such as `2027-01-31`.
    pub date: String,
    url: String,
    size: u64,
    sha256: [u8; 32],
    /// Where its signature is.
    signature: Option<String>,
}

pub fn own_version() -> Version {
    Version::parse(VERSION).unwrap_or(Version(0, 0, 0, Stage::Finished))
}

/// What `--version` prints.
pub fn describe(version: &str) -> String {
    format!("barometer {version}")
}

/// Opens the page with all releases in the browser.
pub fn open_page() {
    let none = PCWSTR::null();
    unsafe { ShellExecuteW(None, w!("open"), PAGE, none, none, SW_SHOWNORMAL) };
}

fn fetch(url: &str, limit: usize, progress: impl FnMut(usize) -> bool) -> Result<Vec<u8>, String> {
    let reply =
        http::fetch(url, Place::Internet, limit, progress).map_err(|problem| match problem {
            Problem::Unreachable(error) => {
                fill(tr("GitHub could not be reached. {}"), &[&error.message()])
            }
            Problem::TooLarge => tr("The download is larger than it should be.").into(),
            Problem::Stopped => tr("The download was stopped.").into(),
        })?;
    match reply.status {
        200 => Ok(reply.body),
        403 | 429 => Err(tr("GitHub is busy. Try again in an hour.").into()),
        404 => Err(tr("There is no release to download.").into()),
        other => Err(fill(
            tr("GitHub answered with error {}."),
            &[&other.to_string()],
        )),
    }
}

/// Every version that can be installed here, the newest first.
pub fn releases() -> Result<Vec<Release>, String> {
    let list = fetch(FEED, LARGEST_LIST, |_| true)?;
    read_list(&list).ok_or_else(|| tr("GitHub's answer could not be read.").into())
}

/// The newest of them, if this one is older.
pub fn newer(releases: &[Release], betas: bool) -> Option<&Release> {
    releases
        .iter()
        .filter(|release| betas || !release.version.is_beta())
        .max_by_key(|release| release.version)
        .filter(|release| release.version > own_version())
}

fn read_list(list: &[u8]) -> Option<Vec<Release>> {
    let text = HSTRING::from(std::str::from_utf8(list).ok()?);
    let releases = match JsonArray::Parse(&text) {
        Ok(list) => json::objects(&list),
        // One release alone is fine too.
        Err(_) => vec![JsonObject::Parse(&text).ok()?],
    };
    let mut releases: Vec<Release> = releases.iter().filter_map(read_release).collect();
    releases.sort_by_key(|release| std::cmp::Reverse(release.version));
    Some(releases)
}

fn read_release(release: &JsonObject) -> Option<Release> {
    if json::flag(release, "draft") == Some(true) {
        return None;
    }
    let files = json::objects(&json::list(release, "assets")?);
    let named = |name: &str| {
        files
            .iter()
            .find(|file| json::text(file, "name").as_deref() == Some(name))
    };
    // Only a feed that isn't encrypted itself may lead to such a file.
    let safe = |url: &String| url.starts_with("https://") || !FEED.starts_with("https://");
    let address = |file| json::text(file, "browser_download_url").filter(safe);
    let file = named(FILE)?;
    let size = json::number(file, "size")? as u64;
    (1..=LARGEST_PROGRAM).contains(&size).then_some(())?;
    let date = json::text(release, "published_at").unwrap_or_default();
    Some(Release {
        version: Version::parse(&json::text(release, "tag_name")?)?,
        notes: news(&json::text(release, "body").unwrap_or_default()).into(),
        date: date.chars().take(10).collect(),
        url: address(file)?,
        size,
        sha256: read_hash(json::text(file, "digest")?.strip_prefix("sha256:")?)?,
        signature: named(&format!("{FILE}.sig")).and_then(address),
    })
}

/// The notes of a release without what only matters on GitHub, such as how to
/// install it.
fn news(notes: &str) -> &str {
    let end = notes.find("<!-- more -->").unwrap_or(notes.len());
    notes[..end].trim()
}

fn read_hash(text: &str) -> Option<[u8; 32]> {
    read_hex(text)?.try_into().ok()
}

fn read_hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.trim().as_bytes();
    if digits.len() % 2 != 0 || !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

fn write_hash(hash: &[u8; 32]) -> String {
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    let mut hash = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }
        .is_ok()
        .then_some(hash)
}

/// Whether the owner of the key signed something with this checksum.
fn is_signed(hash: &[u8; 32], signature: &[u8], key: &[u8]) -> bool {
    if key.len() != 64 || signature.len() != 64 {
        return false;
    }
    let mut blob = Vec::with_capacity(72);
    blob.extend(BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes());
    blob.extend(32u32.to_le_bytes());
    blob.extend(key);
    unsafe {
        let mut handle = BCRYPT_KEY_HANDLE::default();
        let kind = BCRYPT_ECCPUBLIC_BLOB;
        let algorithm = BCRYPT_ECDSA_P256_ALG_HANDLE;
        if BCryptImportKeyPair(algorithm, None, kind, &mut handle, &blob, 0).is_err() {
            return false;
        }
        let good = BCryptVerifySignature(handle, None, hash, signature, BCRYPT_FLAGS(0)).is_ok();
        let _ = BCryptDestroyKey(handle);
        good
    }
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

fn new_file(program: &Path) -> PathBuf {
    beside(program, ".update-new")
}

/// Waits for the next start.
fn ready_file(program: &Path) -> PathBuf {
    beside(program, ".update-ready")
}

/// Fetches a version and makes sure that nobody changed it on the way.
/// `progress` hears how much is done, up to 1.0, and returns false to stop.
fn download(release: &Release, mut progress: impl FnMut(f32) -> bool) -> Result<Vec<u8>, String> {
    let data = fetch(&release.url, release.size as usize, |done| {
        progress(done as f32 / release.size as f32)
    })?;
    if data.len() as u64 != release.size || sha256(&data) != Some(release.sha256) {
        return Err(tr("The download was damaged. Nothing was changed.").into());
    }
    if let Some(key) = KEY.and_then(read_hex) {
        let unsigned = || tr("This version isn't signed by barometer. Nothing was changed.");
        let address = release.signature.as_ref().ok_or_else(unsigned)?;
        let signature = fetch(address, 1000, |_| true)?;
        let signature = std::str::from_utf8(&signature).ok().and_then(read_hex);
        if !signature.is_some_and(|signature| is_signed(&release.sha256, &signature, &key)) {
            return Err(unsigned().into());
        }
    }
    Ok(data)
}

/// Writes a program under another name beside this one and tries it out.
fn put_beside(path: &Path, data: &[u8], version: Option<Version>) -> Result<Version, String> {
    let result = std::fs::write(path, data)
        .map_err(|error| match error.kind() {
            ErrorKind::PermissionDenied => {
                tr("Windows protects the folder that barometer is in.").into()
            }
            _ => fill(
                tr("The new version could not be saved: {}"),
                &[&error.to_string()],
            ),
        })
        .and_then(|()| try_out(path))
        .and_then(|found| match version {
            Some(version) if version != found => {
                Err(tr("The download is not the version it should be. Nothing was changed.").into())
            }
            _ => Ok(found),
        });
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

/// Whether this program may change its own folder.
pub fn may_write(program: &Path) -> bool {
    let probe = beside(program, ".update-test");
    let written = std::fs::write(&probe, "").is_ok();
    written && std::fs::remove_file(probe).is_ok()
}

/// Downloads a release and puts it in the place of `program`.
pub fn install(
    release: &Release,
    program: &Path,
    progress: impl FnMut(f32) -> bool,
) -> Result<(), String> {
    if !may_write(program) {
        return install_as_admin(release, program);
    }
    let data = download(release, progress)?;
    put_in_place(program, &data, Some(release.version))?;
    note!("version {} is in place", release.version);
    Ok(())
}

/// Takes the new version from a file that the user chose.
pub fn install_file(file: &Path, program: &Path) -> Result<Version, String> {
    let unreadable =
        |error: std::io::Error| fill(tr("The file could not be read: {}"), &[&error.to_string()]);
    let size = std::fs::metadata(file).map_err(unreadable)?.len();
    if size > LARGEST_PROGRAM {
        return Err(tr("That file isn't barometer.").into());
    }
    let data = std::fs::read(file).map_err(unreadable)?;
    if !data.starts_with(b"MZ") {
        return Err(tr("That file isn't barometer.").into());
    }
    put_in_place(program, &data, None)
}

fn put_in_place(program: &Path, data: &[u8], version: Option<Version>) -> Result<Version, String> {
    let new = new_file(program);
    let version = put_beside(&new, data, version)?;
    swap(program, &new).map_err(|error| {
        let _ = std::fs::remove_file(&new);
        fill(
            tr("The new version could not be put in place: {}"),
            &[&error.to_string()],
        )
    })?;
    Ok(version)
}

/// Downloads a release that takes over the next time barometer starts.
pub fn prepare(release: &Release, program: &Path, config: &Path) -> Result<(), String> {
    let data = download(release, |_| true)?;
    put_beside(&ready_file(program), &data, Some(release.version))?;
    store::change_notes(config, |notes| {
        notes.ready = release.version.to_string();
        notes.ready_sha256 = write_hash(&release.sha256);
    })
    .map_err(|error| error.to_string())
}

/// Puts a prepared version in place. Returns whether it has to be started.
pub fn finish_prepared(config: &Path) -> bool {
    let Ok(program) = std::env::current_exe() else {
        return false;
    };
    let ready = ready_file(&program);
    let Ok(data) = std::fs::read(&ready) else {
        return false;
    };
    let notes = store::load_notes(config);
    let newer = Version::parse(&notes.ready).is_some_and(|ready| ready > own_version());
    let whole = sha256(&data).is_some_and(|hash| write_hash(&hash) == notes.ready_sha256);
    let _ = store::change_notes(config, |notes: &mut Notes| {
        notes.ready.clear();
        notes.ready_sha256.clear();
    });
    if !newer || !whole {
        let _ = std::fs::remove_file(ready);
        return false;
    }
    let done = swap(&program, &ready);
    if let Err(error) = &done {
        note!("the prepared version could not be put in place: {error}");
    }
    done.is_ok()
}

/// The version that a file says it is. This starts the file, so Windows can
/// refuse it before the old one is gone.
fn try_out(program: &Path) -> Result<Version, String> {
    const PATIENCE: Duration = Duration::from_secs(20);
    let blocked = |error: std::io::Error| {
        fill(
            tr("Windows didn't start the new version: {}"),
            &[&error.to_string()],
        )
    };
    let mut child = Command::new(program)
        .arg("--version")
        .creation_flags(CREATE_NO_WINDOW.0)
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
            return Err(tr("The new version didn't answer. Nothing was changed.").into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut answer = String::new();
    if let Some(output) = child.stdout.take() {
        let _ = output.take(1000).read_to_string(&mut answer);
    }
    answer
        .trim()
        .strip_prefix("barometer ")
        .and_then(Version::parse)
        .ok_or_else(|| tr("That file isn't barometer.").into())
}

fn swap(program: &Path, new: &Path) -> std::io::Result<()> {
    let old = old_file(program);
    match patiently(|| std::fs::remove_file(&old)) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    patiently(|| std::fs::rename(program, &old))?;
    patiently(|| std::fs::rename(new, program)).inspect_err(|_| {
        // Nothing has taken its name, so this puts it back.
        let _ = patiently(|| std::fs::rename(&old, program));
    })
}

/// Virus scanners like to look at programs that just changed, and nobody can
/// rename them during that.
fn patiently(work: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    const PATIENCE: Duration = Duration::from_secs(3);
    let busy = [
        ERROR_ACCESS_DENIED,
        ERROR_SHARING_VIOLATION,
        ERROR_LOCK_VIOLATION,
    ]
    .map(|code| Some(code.0 as i32));
    let started = Instant::now();
    loop {
        match work() {
            Err(error) if busy.contains(&error.raw_os_error()) && started.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

/// In a folder such as Program Files: Windows asks, and then this same program
/// fetches the version again by itself. Only its number is handed over, so
/// nobody can slip in another file.
fn install_as_admin(release: &Release, program: &Path) -> Result<(), String> {
    let refused = || tr("Windows didn't allow the change. Nothing was changed.").to_string();
    let file = HSTRING::from(program);
    let words = HSTRING::from(format!("--install-version {}", release.version));
    let mut about = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(words.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut about).map_err(|_| refused())?;
        let done = WaitForSingleObject(about.hProcess, 10 * 60 * 1000) == WAIT_OBJECT_0;
        let mut code = 1;
        let known = GetExitCodeProcess(about.hProcess, &mut code).is_ok();
        let _ = CloseHandle(about.hProcess);
        (done && known && code == 0)
            .then_some(())
            .ok_or_else(refused)
    }
}

/// The other half of [`install_as_admin`].
pub fn install_version(version: &str) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let wanted = Version::parse(version).ok_or("not a version")?;
    let releases = releases()?;
    let release = releases.iter().find(|release| release.version == wanted);
    let release = release.ok_or("there is no such version")?;
    if !may_write(&program) {
        return Err("no permission".into());
    }
    let data = download(release, |_| true)?;
    put_in_place(&program, &data, Some(wanted)).map(|_| ())
}

/// Puts a copy of this program somewhere else, also over an older one.
pub fn copy_to(program: &Path, target: &Path) -> std::io::Result<()> {
    let new = new_file(target);
    std::fs::copy(program, &new)?;
    if target.exists() {
        swap(target, &new)
    } else {
        std::fs::rename(new, target)
    }
}

/// Whatever updates left beside a program that is about to go.
pub fn remove_leftovers(program: &Path) {
    for file in [old_file(program), new_file(program), ready_file(program)] {
        let _ = std::fs::remove_file(file);
    }
}

/// The tool that installed this program and wants to update it itself.
pub fn manager(program: &Path) -> Option<&'static str> {
    let path = program.to_string_lossy().to_lowercase();
    [
        (r"\winget\packages\", "winget upgrade KetchupBoi7.barometer"),
        (r"\scoop\apps\", "scoop update barometer"),
        (r"\chocolatey\lib\", "choco upgrade barometer"),
    ]
    .into_iter()
    .find_map(|(folder, command)| path.contains(folder).then_some(command))
}

/// Starts the new version, with the widget if that was running.
pub fn restart(program: &Path, config: &Path) -> std::io::Result<()> {
    if widget::close(config, &[program, &old_file(program)]) {
        cli::start(program, config, None)?;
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
                Err(error) if error.kind() != ErrorKind::NotFound => {}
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

    fn release(tag: &str, name: &str, url: &str, digest: &str) -> String {
        format!(
            r#"{{"tag_name": "{tag}", "body": "a \"quoted\" note", "draft": false,
                "published_at": "2027-01-31T10:00:00Z", "assets": [
                {{"name": "notes.txt", "size": 3, "digest": null, "browser_download_url": "https://a/n"}},
                {{"name": "{name}", "size": 6277632, "digest": "{digest}", "browser_download_url": "{url}"}},
                {{"name": "{name}.sig", "size": 128, "digest": null, "browser_download_url": "{url}.sig"}}
            ]}}"#
        )
    }

    #[test]
    fn reads_what_github_answers() {
        let digest = format!("sha256:{HASH}");
        let good = |tag: &str| release(tag, FILE, "https://a/b.exe", &digest);
        let list = format!(
            "[{}, {}, {}]",
            good("v1.2.3"),
            good("v1.3.0-beta.1"),
            good("v0.1.0")
        );
        let found = read_list(list.as_bytes()).unwrap();
        let names: Vec<String> = found.iter().map(|r| r.version.to_string()).collect();
        assert_eq!(names, ["1.3.0-beta.1", "1.2.3", "0.1.0"]);
        assert_eq!(newer(&found, true), Some(&found[0]));
        assert_eq!(newer(&found, false), Some(&found[1]));
        assert_eq!(newer(&found[2..], true), None);
        let first = &found[1];
        assert_eq!(
            (first.url.as_str(), first.size),
            ("https://a/b.exe", 6_277_632)
        );
        assert_eq!(first.signature.as_deref(), Some("https://a/b.exe.sig"));
        assert_eq!(
            (first.notes.as_str(), first.date.as_str()),
            ("a \"quoted\" note", "2027-01-31")
        );
        assert_eq!(Some(first.sha256), sha256(b"abc"));
        assert_eq!(write_hash(&first.sha256), HASH);
        // Anything missing or odd means no such release, rather than a guess.
        for list in [
            release("nightly", FILE, "https://a/b.exe", &digest),
            release("v1.2.3", "other.exe", "https://a/b.exe", &digest),
            release("v1.2.3", FILE, "http://a/b.exe", &digest),
            release("v1.2.3", FILE, "https://a/b.exe", "sha256:123"),
            release("v1.2.3", FILE, "https://a/b.exe", HASH),
            good("v1.2.3").replace("\"draft\": false", "\"draft\": true"),
            r#"{"tag_name": "v1.2.3", "assets": []}"#.into(),
            "[]".into(),
        ] {
            assert_eq!(read_list(list.as_bytes()), Some(Vec::new()), "{list}");
        }
        assert_eq!(read_list(b"<html>"), None);
    }

    #[test]
    fn swaps_files_and_puts_them_back() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = std::env::temp_dir().join(format!("barometer-update-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("my barometer.exe");
        let new = new_file(&program);
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        std::fs::write(&program, "one").unwrap();
        for (before, after) in [("one", "two"), ("two", "three")] {
            std::fs::write(&new, after).unwrap();
            swap(&program, &new).unwrap();
            assert_eq!(read(&program), after);
            assert_eq!(read(&old_file(&program)), before);
            assert!(!new.exists());
        }
        // Somebody else looks at both files for a moment.
        std::fs::write(&new, "three").unwrap();
        let looks = [&program, &new].map(|file| {
            let mut options = std::fs::OpenOptions::new();
            options.read(true).share_mode(1).open(file).unwrap()
        });
        assert!(std::fs::rename(&program, folder.join("elsewhere")).is_err());
        let reader = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(looks);
        });
        swap(&program, &new).unwrap();
        reader.join().unwrap();
        assert_eq!(read(&program), "three");
        // Without a new file, the old one keeps its place.
        assert!(swap(&program, &new).is_err());
        assert_eq!(read(&program), "three");
        assert!(may_write(&program));
        // Something else than barometer changes nothing.
        let other = folder.join("other.exe");
        std::fs::write(&other, "no program").unwrap();
        assert!(install_file(&other, &program).is_err());
        std::fs::write(&other, "MZ, but no program").unwrap();
        assert!(install_file(&other, &program).is_err());
        assert_eq!(read(&program), "three");
        assert!(!new.exists());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn copies_itself_and_knows_who_updates_it() {
        let folder = std::env::temp_dir().join(format!("barometer-copy-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (from, to) = (folder.join("from.exe"), folder.join("to.exe"));
        for text in ["one", "two"] {
            std::fs::write(&from, text).unwrap();
            copy_to(&from, &to).unwrap();
            assert_eq!(std::fs::read_to_string(&to).unwrap(), text);
        }
        assert!(old_file(&to).exists());
        remove_leftovers(&to);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        std::fs::remove_dir_all(folder).unwrap();

        let manager = |path: &str| manager(Path::new(path));
        let scoop = manager(r"C:\Users\a\scoop\apps\barometer\current\barometer.exe");
        assert_eq!(scoop, Some("scoop update barometer"));
        assert_eq!(manager(r"C:\Users\a\Apps\barometer.exe"), None);
    }

    /// Signs with a key made just for this and checks that.
    #[test]
    fn leaves_out_how_to_install_it() {
        assert_eq!(news("- New\n\n<!-- more -->\n## Installing"), "- New");
        assert_eq!(news("All of it"), "All of it");
    }

    #[test]
    fn checks_signatures() {
        let hash = sha256(b"abc").unwrap();
        let (key, signature) = unsafe {
            let mut pair = BCRYPT_KEY_HANDLE::default();
            let algorithm = BCRYPT_ECDSA_P256_ALG_HANDLE;
            BCryptGenerateKeyPair(algorithm, &mut pair, 256, 0).unwrap();
            BCryptFinalizeKeyPair(pair, 0).unwrap();
            let mut signature = [0; 64];
            let mut size = 0;
            let flags = BCRYPT_FLAGS(0);
            BCryptSignHash(pair, None, &hash, Some(&mut signature), &mut size, flags).unwrap();
            let mut blob = [0; 72];
            let kind = BCRYPT_ECCPUBLIC_BLOB;
            BCryptExportKey(pair, None, kind, Some(&mut blob), &mut size, 0).unwrap();
            let _ = BCryptDestroyKey(pair);
            (blob[8..].to_vec(), signature)
        };
        assert!(is_signed(&hash, &signature, &key));
        assert!(!is_signed(&sha256(b"abd").unwrap(), &signature, &key));
        assert!(!is_signed(&hash, &signature[1..], &key));
        let mut other = signature;
        other[5] ^= 1;
        assert!(!is_signed(&hash, &other, &key));
        assert_eq!(read_hex("0aFF"), Some(vec![10, 255]));
        assert_eq!((read_hex("0"), read_hex("0g")), (None, None));
        // Something that scripts/update-key.ps1 signed, as its key and name.
        if let Ok(signed) = std::env::var("BAROMETER_SIGNED") {
            let (key, file) = signed.split_once('|').unwrap();
            let hash = sha256(&std::fs::read(file).unwrap()).unwrap();
            let signature = std::fs::read_to_string(format!("{file}.sig")).unwrap();
            let (key, signature) = (read_hex(key).unwrap(), read_hex(&signature).unwrap());
            assert!(is_signed(&hash, &signature, &key));
        }
    }

    /// Needs the internet, so only when asked for:
    /// `cargo test -p barometer -- --ignored`
    #[test]
    #[ignore]
    fn the_real_release_matches_its_checksum() {
        let releases = releases().unwrap();
        let release = releases.first().unwrap();
        let mut calls = 0;
        let data = fetch(&release.url, release.size as usize, |_| {
            calls += 1;
            true
        })
        .unwrap();
        assert!(calls > 1 && data.starts_with(b"MZ"));
        assert_eq!(sha256(&data), Some(release.sha256));
        assert!(!release.notes.is_empty() && release.date.len() == 10);
        assert!(fetch(&release.url, 1000, |_| true).is_err());
        assert!(fetch(&release.url, release.size as usize, |_| false).is_err());
    }
}
