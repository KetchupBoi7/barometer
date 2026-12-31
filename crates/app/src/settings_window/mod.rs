//! Stand-in until the settings window is rewritten.

use std::path::{Path, PathBuf};

pub fn open(_: &Path, _: Option<&str>) -> std::io::Result<()> {
    Ok(())
}

pub fn close(_: &Path) {}

pub fn run(_: PathBuf, _: Option<String>) -> Result<(), String> {
    Err("not there yet".into())
}
