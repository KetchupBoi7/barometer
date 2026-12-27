//! barometer: CPU, GPU, RAM and VRAM on the Windows 11 taskbar.
//!
//! barometer [--config FILE] [--verbose]   show the widget
//! barometer --settings [--config FILE]    show the settings window
//! barometer --readings [COUNT]            print sensor readings instead
//! barometer --version                     print the version

// Without this, a console window would open next to the widget.
#![windows_subsystem = "windows"]

mod icon;
mod monitors;
mod render;
mod sensors;
mod settings_window;
mod startup;
mod store;
mod taskbar;
mod tray;
mod update;
mod widget;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};

use barometer_core::format;
use barometer_core::metrics::Memory;
use barometer_core::settings::Settings;

pub static VERBOSE: AtomicBool = AtomicBool::new(false);

/// Prints a line when started with `--verbose`.
#[macro_export]
macro_rules! log {
    ($($part:tt)*) => {
        if $crate::VERBOSE.load(std::sync::atomic::Ordering::Relaxed) {
            eprintln!($($part)*);
        }
    };
}

fn main() {
    // Lets text reach the terminal this was started from, if there was one.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    let mut args = std::env::args_os().skip(1);
    let mut config = store::default_path();
    let mut settings = false;
    while let Some(arg) = args.next() {
        let arg = arg.to_string_lossy();
        match &*arg {
            "--readings" => {
                let count = args
                    .next()
                    .and_then(|n| n.to_str()?.parse().ok())
                    .unwrap_or(10);
                return print_readings(count);
            }
            "--config" => match args.next() {
                Some(path) => config = PathBuf::from(path),
                None => fail("--config needs a file"),
            },
            "--settings" => settings = true,
            "--version" => return println!("{}", update::describe(update::VERSION)),
            "--verbose" => VERBOSE.store(true, Ordering::Relaxed),
            other => fail(&format!("unknown option: {other}")),
        }
    }
    update::clean_up();
    // Starting it again is how people look for the settings.
    let result = if settings || already_running() {
        settings_window::run(config)
    } else {
        widget::run(config).map_err(|error| error.to_string())
    };
    if let Err(error) = result {
        fail(&error);
    }
}

/// Also claims the name, so a widget started later knows about this one.
fn already_running() -> bool {
    let name = w!("Local\\barometer-widget");
    unsafe {
        let Ok(claim) = CreateMutexW(None, false, name) else {
            return false;
        };
        let taken = GetLastError() == ERROR_ALREADY_EXISTS;
        if taken {
            // Or this settings window would keep the name after the widget ends.
            let _ = CloseHandle(claim);
        }
        // Otherwise kept until Windows closes it with the process.
        taken
    }
}

fn fail(problem: &str) -> ! {
    eprintln!("barometer: {problem}");
    let text = HSTRING::from(problem);
    unsafe { MessageBoxW(None, &text, w!("barometer"), MB_ICONERROR) };
    std::process::exit(1);
}

/// Prints samples once a second, for checking against other tools.
fn print_readings(count: u32) {
    let settings = Settings {
        show_network: true,
        ..Settings::default()
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    let _worker = sensors::Worker::start(settings, move |snapshot| {
        let _ = sender.send(snapshot);
    });
    println!("unix_ms,cpu,cpu_temp,gpu,gpu_temp,ram_pct,ram,vram_pct,vram,vram_mib,down,up,cpu_source,gpu_source,took_ms");
    for snapshot in receiver.iter().take(count as usize) {
        let took = snapshot.captured_at.elapsed();
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO)
            .saturating_sub(took);
        let percent = |m: Option<Memory>| format::percent(m.map(|m| m.percent));
        println!(
            "{},{},{},{},{},{},{},{},{},{:.0},{},{},{},{},{:.1}",
            time.as_millis(),
            format::percent(snapshot.cpu),
            format::temperature(snapshot.cpu_temp),
            format::percent(snapshot.gpu),
            format::temperature(snapshot.gpu_temp),
            percent(snapshot.ram),
            format::capacity(snapshot.ram, false),
            percent(snapshot.vram),
            format::capacity(snapshot.vram, true),
            snapshot.vram.map_or(-1.0, |m| m.used_gib * 1024.0),
            format::network_rate(snapshot.network.map(|n| n.down), false, false),
            format::network_rate(snapshot.network.map(|n| n.up), false, false),
            snapshot.cpu_temp_provider.name(),
            snapshot.gpu_temp_provider.name(),
            took.as_secs_f64() * 1000.0,
        );
    }
}
