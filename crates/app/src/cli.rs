//! The options of the program, and the commands for scripts.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use barometer_core::action::Action;
use barometer_core::clock::Stamp;
use barometer_core::config::Config;
use barometer_core::explain::Missing;
use barometer_core::format;
use barometer_core::metrics::Snapshot;
use barometer_core::reading::{Kind, Reading, Slot};

use crate::sensors::{Needs, Worker};
use crate::{clock, instance, links, store, update, widget};

pub const HELP: &str = "\
barometer                       show the widget, or the settings if it is running
  --settings [--page NAME]      show the settings
  --config FILE                 use another settings file
  --verbose                     tell what happens in the terminal

  --readings [COUNT] [--all]    print readings once a second
  --json                        print all readings once, for other programs
  --get READING                 print one reading, such as cpuUse
  --do ACTION                   let the running widget do something, such as details
  --list                        print the names of all readings and actions
  --set KEY=VALUE               change a setting, such as width=300
  --export FILE                 save all settings in a file
  --import FILE                 load them again
  --allow-commands              also load settings that start programs

  --install                     add barometer to the Start menu and to Windows' list of apps
  --uninstall [--quiet]         remove it
  --report                      print what a problem report says
  --version, --help";

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Widget,
    /// The settings, perhaps at a certain page.
    Settings(Option<String>),
    Readings {
        count: u32,
        all: bool,
    },
    Json,
    Get(Slot),
    Do(Action),
    List,
    Set(String, String),
    Export(PathBuf),
    Import(PathBuf),
    Install,
    Uninstall,
    Report,
    /// Used by barometer itself to change a protected folder.
    InstallVersion(String),
    Version,
    Help,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub config: PathBuf,
    pub command: Command,
    pub verbose: bool,
    /// Asks and shows nothing.
    pub quiet: bool,
    pub allow_commands: bool,
    /// Waits until this process is gone. Used when barometer starts again.
    pub after: Option<u32>,
}

pub fn parse(args: impl Iterator<Item = OsString>, usual: PathBuf) -> Result<Options, String> {
    let mut args = args.peekable();
    let mut options = Options {
        config: usual,
        command: Command::Widget,
        verbose: false,
        quiet: false,
        allow_commands: false,
        after: None,
    };
    let (mut page, mut all) = (None, false);
    while let Some(arg) = args.next() {
        let arg = arg.to_string_lossy().into_owned();
        let mut file = || args.next().ok_or(format!("{arg} needs a file"));
        match arg.as_str() {
            "--config" => options.config = file()?.into(),
            "--export" => options.command = Command::Export(file()?.into()),
            "--import" => options.command = Command::Import(file()?.into()),
            "--settings" => options.command = Command::Settings(None),
            "--readings" => {
                let count = args.peek().and_then(|n| n.to_str()?.parse().ok());
                if count.is_some() {
                    args.next();
                }
                options.command = Command::Readings {
                    count: count.unwrap_or(10),
                    all: false,
                };
            }
            "--all" => all = true,
            "--json" => options.command = Command::Json,
            "--list" => options.command = Command::List,
            "--install" => options.command = Command::Install,
            "--uninstall" => options.command = Command::Uninstall,
            "--report" => options.command = Command::Report,
            "--version" => options.command = Command::Version,
            "--help" | "-h" | "/?" => options.command = Command::Help,
            "--verbose" => options.verbose = true,
            "--quiet" => options.quiet = true,
            "--allow-commands" => options.allow_commands = true,
            "--page" | "--get" | "--do" | "--set" | "--install-version" | "--after" => {
                let word = args.next().ok_or(format!("{arg} needs a value"))?;
                let word = word.to_string_lossy().into_owned();
                let unknown = |kind: &str| format!("unknown {kind}: {word}");
                match arg.as_str() {
                    "--page" => page = Some(word),
                    "--get" => {
                        let slot = word.parse().map_err(|_| unknown("reading"))?;
                        options.command = Command::Get(slot);
                    }
                    "--do" => {
                        let action = word.parse().map_err(|_| unknown("action"))?;
                        options.command = Command::Do(action);
                    }
                    "--set" => {
                        let (key, value) = word
                            .split_once('=')
                            .ok_or("--set needs a setting and a value, such as width=300")?;
                        options.command = Command::Set(key.trim().into(), value.trim().into());
                    }
                    "--install-version" => options.command = Command::InstallVersion(word),
                    _ => options.after = Some(word.parse().map_err(|_| unknown("process"))?),
                }
            }
            _ => return Err(format!("unknown option: {arg}\n\n{HELP}")),
        }
    }
    match &mut options.command {
        Command::Settings(shown) => *shown = page,
        Command::Readings { all: wanted, .. } => *wanted = all,
        Command::Widget if page.is_some() => options.command = Command::Settings(page),
        _ => {}
    }
    Ok(options)
}

/// Does what doesn't need a window. The text goes to the terminal.
pub fn run(options: &Options) -> Result<Option<String>, String> {
    let config = &options.config;
    let done = |text: &str| Ok(Some(text.to_owned()));
    match &options.command {
        Command::Version => done(&update::describe(update::VERSION)),
        Command::Help => done(HELP),
        Command::List => done(&list()),
        Command::Readings { count, all } => {
            print_readings(config, *count, *all);
            Ok(None)
        }
        Command::Json => {
            let loaded = store::load(config).0;
            let needs = needs_for_all(&loaded);
            done(&links::as_json(&sample(config, needs), &loaded.base))
        }
        Command::Get(slot) => {
            let settings = store::load(config).0.base;
            let mut needs = Needs::new(settings.clone());
            needs.wanted.insert(slot.clone());
            let snapshot = sample(config, needs);
            let value = snapshot.value(slot).map_err(|missing| missing.why())?;
            done(&format::value(slot.reading, Some(&value), settings.units()))
        }
        Command::Do(Action::Run(_)) => Err("only a click may start programs".into()),
        Command::Do(action) => {
            widget::command(config, action)?;
            Ok(None)
        }
        Command::Set(key, value) => {
            let mut problem = Ok(());
            store::change(config, |config| problem = config.base.set(key, value))
                .map_err(|error| error.to_string())?;
            problem?;
            widget::notify_saved(config);
            Ok(None)
        }
        Command::Export(file) => {
            let (settings, _) =
                store::read_config(config).map_err(|problem| problem.to_string())?;
            std::fs::write(file, settings.to_toml()).map_err(|error| error.to_string())?;
            Ok(None)
        }
        Command::Import(file) => import(config, file, options.allow_commands).map(Some),
        _ => Ok(None),
    }
}

fn list() -> String {
    let mut lines = vec!["Readings:".to_owned()];
    for reading in Reading::ALL {
        let about = reading.about();
        if about.kind != Kind::Extra {
            lines.push(format!("  {:<18}{}", about.key, about.title));
        }
    }
    lines.push("\nActions:".into());
    for (action, title) in Action::choices() {
        lines.push(format!("  {:<18}{title}", action.to_string()));
    }
    lines.join("\n")
}

fn import(config: &Path, file: &Path, allow_commands: bool) -> Result<String, String> {
    let text = std::fs::read_to_string(file).map_err(|error| error.to_string())?;
    let (new, mut problems) = Config::from_toml(text.trim_start_matches('\u{feff}'));
    let commands = new.commands();
    if !commands.is_empty() && !allow_commands {
        return Err(format!(
            "These settings start programs. Look at them, and add --allow-commands \
             if they are fine:\n  {}",
            commands.join("\n  ")
        ));
    }
    store::save(config, &new).map_err(|error| error.to_string())?;
    widget::notify_saved(config);
    problems.push("The settings are loaded.".into());
    Ok(problems.join("\n"))
}

/// Everything the widget wants, and all other readings this PC could have.
fn needs_for_all(config: &Config) -> Needs {
    let mut needs = Needs::new(config.base.clone());
    // These have to be told what to look at.
    let usable = |reading: &&Reading| {
        reading.kind() != Kind::Extra
            && !reading.goes_online()
            && !matches!(reading, Reading::Sensor | Reading::Script)
    };
    let all = Reading::ALL.iter().filter(usable);
    needs.wanted.extend(all.map(|reading| Slot::from(*reading)));
    needs
}

/// One sample, for which every sensor had time to answer.
fn sample(config: &Path, mut needs: Needs) -> Snapshot {
    const PATIENCE: Duration = Duration::from_secs(8);
    needs.settings.update_interval = 1;
    let (sender, receiver) = std::sync::mpsc::channel();
    let _worker = Worker::start(needs.clone(), Some(config.into()), move |snapshot, _| {
        let _ = sender.send(snapshot);
    });
    let start = Instant::now();
    let mut last = Snapshot::empty(start);
    for snapshot in receiver {
        let mut wanted = needs.wanted.iter();
        let waiting = wanted.any(|slot| matches!(snapshot.value(slot), Err(Missing::Waiting)));
        last = snapshot;
        if !waiting || start.elapsed() > PATIENCE {
            break;
        }
    }
    last
}

/// Prints samples once a second, for checking against other tools.
fn print_readings(config: &Path, count: u32, all: bool) {
    let loaded = store::load(config).0;
    let needs = if all {
        needs_for_all(&loaded)
    } else {
        let mut needs = Needs::new(loaded.base.clone());
        needs
            .wanted
            .extend([Reading::NetDown, Reading::NetUp].map(Slot::from));
        needs
    };
    let units = loaded.base.units();
    let (sender, receiver) = std::sync::mpsc::channel();
    let _worker = Worker::start(needs.clone(), Some(config.into()), move |snapshot, _| {
        let _ = sender.send(snapshot);
    });
    for snapshot in receiver.iter().take(count as usize) {
        let took = snapshot.captured_at.elapsed();
        let time: Stamp = clock::now();
        println!("{time} (took {:.1} ms)", took.as_secs_f64() * 1000.0);
        for slot in &needs.wanted {
            let title = slot.to_string();
            match snapshot.value(slot) {
                Ok(value) => {
                    let mut text = format::value(slot.reading, Some(&value), units);
                    if let Some(memory) = value.amount {
                        let vram = slot.reading == Reading::Vram;
                        text += &format!("  {}", format::capacity(Some(memory), vram));
                    }
                    if !value.text.is_empty() && value.text != text {
                        text += &format!("  ({})", value.text);
                    }
                    println!("  {title:<18}{text}");
                }
                Err(missing) => println!("  {title:<18}--  {}", missing.why()),
            }
        }
        if !snapshot.card.is_empty() {
            println!("  Graphics card: {}", snapshot.card);
        }
        for (name, provider) in [
            ("Processor", snapshot.cpu_temp_provider),
            ("Graphics", snapshot.gpu_temp_provider),
        ] {
            println!("  {name} temperature from: {}", provider.name());
        }
    }
}

/// Waits until another copy of the program has closed.
pub fn wait_for(process: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };
    unsafe {
        // It may be gone already.
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, process) {
            WaitForSingleObject(process, 15_000);
            let _ = CloseHandle(process);
        }
    }
}

/// Starts the widget, perhaps only once another process is gone.
pub fn start(program: &Path, config: &Path, after: Option<u32>) -> std::io::Result<()> {
    let mut command = std::process::Command::new(program);
    if let Some(process) = after {
        command.arg("--after").arg(process.to_string());
    }
    // The usual file needs no option.
    if !instance::is_usual(config) {
        command.arg("--config").arg(config);
    }
    command.spawn().map(|_| ())
}

/// Starts the widget again once this process is gone.
pub fn start_again(program: &Path, config: &Path) -> std::io::Result<()> {
    start(program, config, Some(std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(args: &[&str]) -> Result<Options, String> {
        parse(args.iter().map(OsString::from), "usual.toml".into())
    }

    #[test]
    fn understands_options() {
        let command = |args: &[&str]| read(args).unwrap().command;
        assert_eq!(command(&[]), Command::Widget);
        assert_eq!(command(&["--settings"]), Command::Settings(None));
        assert_eq!(
            command(&["--page", "updates", "--settings"]),
            Command::Settings(Some("updates".into()))
        );
        let readings = |count, all| Command::Readings { count, all };
        assert_eq!(command(&["--readings"]), readings(10, false));
        assert_eq!(command(&["--readings", "3", "--all"]), readings(3, true));
        assert_eq!(command(&["--readings", "--all"]), readings(10, true));
        assert_eq!(
            command(&["--get", "cpuTemp"]),
            Command::Get(Reading::CpuTemp.into())
        );
        assert_eq!(command(&["--do", "details"]), Command::Do(Action::Details));
        assert_eq!(
            command(&["--set", "fontFamily = Segoe UI"]),
            Command::Set("fontFamily".into(), "Segoe UI".into())
        );
        let options = read(&["--config", "a.toml", "--verbose", "--after", "12"]).unwrap();
        assert_eq!(options.config, Path::new("a.toml"));
        assert_eq!((options.verbose, options.after), (true, Some(12)));
    }

    #[test]
    fn explains_mistakes() {
        for (args, words) in [
            (&["--wrong"][..], "unknown option"),
            (&["--config"], "needs a file"),
            (&["--get", "x"], "unknown reading: x"),
            (&["--do", "x"], "unknown action: x"),
            (&["--do"], "needs a value"),
            (&["--set", "width"], "such as width=300"),
        ] {
            let problem = read(args).unwrap_err();
            assert!(problem.contains(words), "{problem}");
        }
    }

    #[test]
    fn lists_what_exists() {
        let list = list();
        for word in ["cpuUse", "ping", "nextView"] {
            assert!(list.contains(word), "{word}");
        }
    }
}
