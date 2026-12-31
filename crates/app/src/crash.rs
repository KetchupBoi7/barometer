//! Notes a crash in the log, and starts the widget again.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::Win32::System::Diagnostics::Debug::{
    SetUnhandledExceptionFilter, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
};

use crate::{cli, note};

/// Crashing again this soon would only go on forever.
const STABLE: Duration = Duration::from_secs(60);

struct Watch {
    config: PathBuf,
    /// Whether the widget runs here, which should come back.
    widget: bool,
    start: Instant,
}

static WATCH: OnceLock<Watch> = OnceLock::new();

pub fn watch(config: PathBuf, widget: bool) {
    let watch = Watch {
        config,
        widget,
        start: Instant::now(),
    };
    if WATCH.set(watch).is_err() {
        return;
    }
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |about| {
        note!("crashed: {about}");
        usual(about);
        // Only then does the whole program end.
        if cfg!(panic = "abort") {
            start_again();
        }
    }));
    unsafe { SetUnhandledExceptionFilter(Some(broken)) };
}

/// Something went wrong outside of this program's own code.
unsafe extern "system" fn broken(about: *const EXCEPTION_POINTERS) -> i32 {
    let record = about
        .as_ref()
        .and_then(|about| about.ExceptionRecord.as_ref());
    if let Some(record) = record {
        note!(
            "crashed: Windows error {:#010x} at {:?}",
            record.ExceptionCode.0,
            record.ExceptionAddress
        );
    }
    start_again();
    EXCEPTION_CONTINUE_SEARCH
}

fn start_again() {
    let Some(watch) = WATCH.get().filter(|watch| watch.widget) else {
        return;
    };
    if watch.start.elapsed() < STABLE {
        note!("not started again, because that was too soon");
        return;
    }
    let started =
        std::env::current_exe().and_then(|program| cli::start_again(&program, &watch.config));
    note!("started again: {}", started.is_ok());
}
