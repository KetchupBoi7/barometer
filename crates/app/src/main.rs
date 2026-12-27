//! barometer: CPU, GPU, RAM and VRAM on the Windows 11 taskbar.
//!
//! barometer [--config FILE] [--verbose]   show the widget
//! barometer --readings [COUNT]            print sensor readings instead

mod render;
mod sensors;
mod taskbar;
mod widget;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
    let mut args = std::env::args().skip(1);
    let mut config = std::env::var_os("APPDATA")
        .map(|folder| PathBuf::from(folder).join("barometer").join("config.toml"));
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--readings" => {
                let count = args.next().and_then(|n| n.parse().ok()).unwrap_or(10);
                return print_readings(count);
            }
            "--config" => config = args.next().map(PathBuf::from),
            "--verbose" => VERBOSE.store(true, Ordering::Relaxed),
            other => {
                eprintln!("unknown option: {other}");
                std::process::exit(2);
            }
        }
    }
    if let Err(error) = widget::run(load_settings(config)) {
        eprintln!("barometer could not start: {error}");
        std::process::exit(1);
    }
}

/// A missing file means defaults. A damaged one keeps whatever is valid.
fn load_settings(path: Option<PathBuf>) -> Settings {
    let Some(text) = path.and_then(|path| std::fs::read_to_string(path).ok()) else {
        return Settings::default();
    };
    let (settings, problems) = Settings::from_toml(&text);
    for problem in problems {
        eprintln!("settings: {problem}");
    }
    settings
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
            format::network_rate(snapshot.network.map(|n| n.down), false),
            format::network_rate(snapshot.network.map(|n| n.up), false),
            snapshot.cpu_temp_provider.name(),
            snapshot.gpu_temp_provider.name(),
            took.as_secs_f64() * 1000.0,
        );
    }
}
