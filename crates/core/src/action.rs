//! What a click, a button, a hotkey, an alert or a command can do.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Written as one word, or `run:` and a command line.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Action {
    #[default]
    Nothing,
    /// Bigger graphs and the apps that use the most.
    Details,
    Menu,
    Settings,
    NextView,
    PreviousView,
    /// Hides the widget, or shows it again.
    Toggle,
    Move,
    TaskManager,
    /// To the next of Windows' power modes.
    PowerMode,
    Efficiency,
    Balanced,
    Performance,
    MuteMicrophone,
    MuteSound,
    PlayPause,
    /// No alerts for a while.
    Snooze,
    ResetRecords,
    /// The PC doesn't fall asleep by itself, or does again.
    Awake,
    /// Until somebody touches the mouse or the keyboard.
    BlackScreens,
    Run(String),
}

const NAMES: [(&str, Action, &str); 20] = [
    ("nothing", Action::Nothing, "Do nothing"),
    ("details", Action::Details, "Show details"),
    ("menu", Action::Menu, "Open the menu"),
    ("settings", Action::Settings, "Open the settings"),
    ("nextView", Action::NextView, "Next view"),
    ("previousView", Action::PreviousView, "Previous view"),
    ("toggle", Action::Toggle, "Hide or show the widget"),
    ("move", Action::Move, "Move the widget"),
    ("taskManager", Action::TaskManager, "Open Task Manager"),
    ("powerMode", Action::PowerMode, "Next power mode"),
    (
        "efficiency",
        Action::Efficiency,
        "Power mode: best efficiency",
    ),
    ("balanced", Action::Balanced, "Power mode: balanced"),
    (
        "performance",
        Action::Performance,
        "Power mode: best performance",
    ),
    (
        "muteMicrophone",
        Action::MuteMicrophone,
        "Mute the microphone",
    ),
    ("muteSound", Action::MuteSound, "Mute the sound"),
    ("playPause", Action::PlayPause, "Play or pause music"),
    ("snooze", Action::Snooze, "Snooze alerts"),
    (
        "resetRecords",
        Action::ResetRecords,
        "Start highs and lows again",
    ),
    ("awake", Action::Awake, "Keep the PC awake, or stop that"),
    (
        "blackScreens",
        Action::BlackScreens,
        "Turn the screens black",
    ),
];

impl Action {
    /// Everything but running a program, which needs to know which one.
    pub fn choices() -> impl Iterator<Item = (Self, &'static str)> {
        NAMES
            .iter()
            .map(|(_, action, title)| (action.clone(), *title))
    }

    pub fn title(&self) -> String {
        match self {
            Self::Run(command) => format!("{} {command}", crate::lang::tr("Run")),
            _ => NAMES
                .iter()
                .find(|(_, action, _)| action == self)
                .map_or(String::new(), |(_, _, title)| crate::lang::tr(title).into()),
        }
    }

    /// For a button, in Segoe Fluent Icons.
    pub fn icon(&self) -> &'static str {
        match self {
            Self::Nothing => "\u{E712}",
            Self::Details => "\u{E9D9}",
            Self::Menu => "\u{E712}",
            Self::Settings => "\u{E713}",
            Self::NextView => "\u{E76C}",
            Self::PreviousView => "\u{E76B}",
            Self::Toggle => "\u{ED1A}",
            Self::Move => "\u{E8AB}",
            Self::TaskManager => "\u{E9D9}",
            Self::PowerMode | Self::Performance => "\u{EC48}",
            Self::Efficiency => "\u{E8BE}",
            Self::Balanced => "\u{E9E9}",
            Self::MuteMicrophone => "\u{E720}",
            Self::MuteSound => "\u{E767}",
            Self::PlayPause => "\u{E768}",
            Self::Snooze => "\u{E823}",
            Self::ResetRecords => "\u{E777}",
            Self::Awake => "\u{EC32}",
            Self::BlackScreens => "\u{E708}",
            Self::Run(_) => "\u{E756}",
        }
    }
}

/// Splits a command line into the program and everything after it. A program
/// with spaces in its path has quotation marks around it.
pub fn split_command(command: &str) -> (&str, &str) {
    let command = command.trim();
    let split = match command.strip_prefix('"') {
        Some(rest) => rest.split_once('"'),
        None => command.split_once(char::is_whitespace),
    };
    let (program, rest) = split.unwrap_or((command.trim_matches('"'), ""));
    (program, rest.trim())
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Run(command) => write!(f, "run:{command}"),
            _ => {
                let name = NAMES.iter().find(|(_, action, _)| action == self);
                f.write_str(name.map_or("nothing", |(name, ..)| name))
            }
        }
    }
}

impl FromStr for Action {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if let Some(command) = text.strip_prefix("run:") {
            return Ok(Self::Run(command.trim().into()));
        }
        NAMES
            .iter()
            .find(|(name, ..)| name.eq_ignore_ascii_case(text))
            .map(|(_, action, _)| action.clone())
            .ok_or_else(|| format!("'{text}' is not an action"))
    }
}

impl TryFrom<String> for Action {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<Action> for String {
    fn from(action: Action) -> Self {
        action.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_commands() {
        assert_eq!(split_command("notepad"), ("notepad", ""));
        assert_eq!(split_command(" notepad a b "), ("notepad", "a b"));
        assert_eq!(
            split_command(r#""C:\Program Files\a.exe"  /x "b c""#),
            (r"C:\Program Files\a.exe", r#"/x "b c""#)
        );
        assert_eq!(split_command("\"open"), ("open", ""));
        assert_eq!(split_command(""), ("", ""));
    }

    #[test]
    fn every_action_is_written_and_read() {
        for (action, title) in Action::choices() {
            assert_eq!(action.to_string().parse(), Ok(action.clone()));
            assert_eq!(action.title(), title);
        }
        let run = Action::Run("notepad.exe a.txt".into());
        assert_eq!(run.to_string(), "run:notepad.exe a.txt");
        assert_eq!(run.to_string().parse(), Ok(run));
        assert_eq!("TaskManager".parse(), Ok(Action::TaskManager));
        assert!("explode".parse::<Action>().is_err());
    }
}
