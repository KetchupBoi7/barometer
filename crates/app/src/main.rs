//! barometer: what the PC is doing, on the Windows taskbar.
//!
//! `barometer --help` lists the options.

// Without this, a console window would open next to the widget.
#![windows_subsystem = "windows"]

mod awake;
mod black;
mod chronicle;
mod cli;
mod clock;
mod crash;
mod http;
mod icon;
mod install;
mod instance;
mod journal;
mod json;
mod library;
mod links;
mod monitors;
mod panel;
mod picture;
mod presence;
mod registry;
mod render;
mod report;
mod sensors;
mod settings_window;
mod startup;
mod store;
mod sync;
mod taskbar;
mod tray;
mod update;
mod voice;
mod watcher;
mod widget;

use std::path::Path;
use std::sync::atomic::Ordering;

use windows::core::{w, HSTRING};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};

use cli::{Command, Options};

fn main() {
    // Lets text reach the terminal this was started from, if there was one.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    let options = match cli::parse(std::env::args_os().skip(1), store::default_path()) {
        Ok(options) => options,
        Err(problem) => fail(&problem),
    };
    journal::VERBOSE.store(options.verbose, Ordering::Relaxed);
    if let Some(process) = options.after {
        cli::wait_for(process);
    }
    if let Err(problem) = run(&options) {
        match options.command {
            Command::Widget | Command::Settings(_) | Command::Install | Command::Uninstall
                if !options.quiet =>
            {
                fail(&problem)
            }
            _ => {
                eprintln!("barometer: {problem}");
                std::process::exit(1);
            }
        }
    }
}

fn run(options: &Options) -> Result<(), String> {
    let config = &options.config;
    match &options.command {
        Command::Widget => show_widget(config),
        Command::Settings(page) => {
            crash::watch(config.clone(), false);
            settings_window::run(config.clone(), page.clone())
        }
        Command::Install => install::add(config, options.quiet),
        Command::Uninstall => install::remove(config, options.quiet),
        Command::Report => {
            println!("{}", report::text(config));
            Ok(())
        }
        Command::InstallVersion(version) => update::install_version(version),
        _ => {
            if let Some(text) = cli::run(options)? {
                println!("{text}");
            }
            Ok(())
        }
    }
}

fn show_widget(config: &Path) -> Result<(), String> {
    if !instance::claim(config) {
        // Starting it again is how people look for the settings.
        return settings_window::run(config.into(), None);
    }
    crash::watch(config.into(), true);
    if update::finish_prepared(config) {
        let program = std::env::current_exe().map_err(|error| error.to_string())?;
        return cli::start_again(&program, config).map_err(|error| error.to_string());
    }
    update::clean_up();
    install::refresh_version();
    if !config.exists() && !store::load_notes(config).welcomed {
        // Only once, also if nobody presses anything there.
        let _ = store::change_notes(config, |notes| notes.welcomed = true);
        let _ = settings_window::open(config, Some("welcome"));
    }
    widget::run(config.into()).map_err(|error| error.to_string())
}

fn fail(problem: &str) -> ! {
    eprintln!("barometer: {problem}");
    let text = HSTRING::from(problem);
    unsafe { MessageBoxW(None, &text, w!("barometer"), MB_ICONERROR) };
    std::process::exit(1);
}
