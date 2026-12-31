//! Runs the user's own commands and shows the first line they write.

use std::io::Read;
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Threading::{WaitForSingleObject, CREATE_NO_WINDOW};

use barometer_core::explain::Missing;
use barometer_core::reading::Value;

const PATIENCE_MS: u32 = 20_000;
/// More than this doesn't fit on any taskbar.
const LONGEST: usize = 80;

/// Ends everything that the command started, once it is dropped.
struct Group(HANDLE);

impl Group {
    fn new() -> windows::core::Result<Self> {
        unsafe {
            let group = Self(CreateJobObjectW(None, None)?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                group.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
            Ok(group)
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn run(command: &str) -> Result<Value, Missing> {
    if command.trim().is_empty() {
        return Err(Missing::NotSet("a command"));
    }
    let failed = |error: std::io::Error| Missing::Failed(error.to_string());
    let group = Group::new().map_err(|error| Missing::Failed(error.message()))?;
    let mut child = Command::new("cmd.exe")
        // Quotes inside the command stay as they are this way.
        .raw_arg(format!("/d /s /c \"{command}\""))
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(failed)?;
    let handle = HANDLE(child.as_raw_handle());
    let _ = unsafe { AssignProcessToJobObject(group.0, handle) };
    let output = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(output) = output {
            let _ = output.take(64 * 1024).read_to_end(&mut bytes);
        }
        bytes
    });
    let late = unsafe { WaitForSingleObject(handle, PATIENCE_MS) } == WAIT_TIMEOUT;
    drop(group);
    let status = child.wait().map_err(failed)?;
    let bytes = reader.join().unwrap_or_default();
    if late {
        return Err(Missing::Idle("The command took too long."));
    }
    let text = String::from_utf8_lossy(&bytes);
    let line = text.lines().map(str::trim).find(|line| !line.is_empty());
    match line {
        Some(line) => Ok(Value::text(line.chars().take(LONGEST).collect::<String>())),
        None if status.success() => Err(Missing::Idle("The command wrote nothing.")),
        None => Err(Missing::Idle("The command failed.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_the_first_line() {
        let text = |command: &str| run(command).map(|value| value.text);
        assert_eq!(
            text("echo.& echo hello world& echo more"),
            Ok("hello world".into())
        );
        assert_eq!(text("echo \"a  b\""), Ok("\"a  b\"".into()));
        assert!(text("exit 3").is_err());
        assert!(text("").is_err());
    }
}
