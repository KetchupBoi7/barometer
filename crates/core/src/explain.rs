//! Why a reading is missing, and what helps.

use crate::lang::{fill, tr};

/// A reason that a reading can't be shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    /// It was asked for a moment ago.
    Waiting,
    /// Windows keeps the processor's temperature to itself on this PC.
    NoCpuTemperature,
    /// Another program has to provide it, and isn't running.
    NeedsProgram(&'static str),
    /// The program runs, but shares nothing.
    SharesNothing(&'static str),
    /// No sensor has this name.
    NoSensor(String),
    /// The chosen graphics card isn't there.
    NoCard(String),
    /// The card sleeps. Asking it would wake it up.
    CardAsleep,
    /// The driver doesn't tell.
    NotReported,
    /// This PC doesn't have one.
    NoHardware(&'static str),
    /// Windows keeps it from apps until the user allows it.
    NotAllowed(&'static str),
    /// Something has to be entered first.
    NotSet(&'static str),
    TurnedOff,
    /// Nothing is wrong, there just is nothing to show, as this says.
    Idle(&'static str),
    /// What went wrong, in the words of whoever said it.
    Failed(String),
}

impl Missing {
    pub fn why(&self) -> String {
        match self {
            Self::Waiting => tr("Reading it now.").into(),
            Self::NoCpuTemperature => {
                tr("Windows doesn't tell apps the processor's temperature on this PC.").into()
            }
            Self::NeedsProgram(name) => fill(tr("{} isn't running."), &[name]),
            Self::SharesNothing(name) => fill(tr("{} is running but shares no readings."), &[name]),
            Self::NoSensor(name) => fill(tr("No running program has a sensor called {}."), &[name]),
            Self::NoCard(name) if name.is_empty() => tr("No graphics card was found.").into(),
            Self::NoCard(name) => fill(tr("{} isn't there. Windows doesn't list it."), &[name]),
            Self::CardAsleep => tr("The graphics card is asleep to save power.").into(),
            Self::NotReported => tr("The driver doesn't report it.").into(),
            Self::NoHardware(what) => fill(tr("This PC has no {}."), &[tr(what)]),
            Self::NotAllowed(what) => {
                fill(tr("Windows doesn't allow apps to use {}."), &[tr(what)])
            }
            Self::NotSet(what) => fill(tr("Enter {} first."), &[tr(what)]),
            Self::TurnedOff => tr("It is turned off in the settings.").into(),
            Self::Idle(why) => tr(why).into(),
            Self::Failed(why) => why.clone(),
        }
    }

    /// What the user can do about it, if anything.
    pub fn fix(&self) -> Option<&'static str> {
        Some(tr(match self {
            Self::NoCpuTemperature => {
                "Start HWiNFO (with Shared Memory Support), LibreHardwareMonitor (with its web server), Core Temp, AIDA64 (with shared memory) or MSI Afterburner. barometer finds it there by itself."
            }
            Self::NeedsProgram("HWiNFO") | Self::SharesNothing("HWiNFO") => {
                "Start HWiNFO and turn on Shared Memory Support in its settings."
            }
            Self::NeedsProgram("LibreHardwareMonitor")
            | Self::SharesNothing("LibreHardwareMonitor") => {
                "Start LibreHardwareMonitor and choose Options, Remote Web Server, Run."
            }
            Self::NeedsProgram("AIDA64") | Self::SharesNothing("AIDA64") => {
                "Start AIDA64 and turn on shared memory under Preferences, External Applications."
            }
            Self::NeedsProgram("RivaTuner Statistics Server")
            | Self::SharesNothing("RivaTuner Statistics Server") => {
                "Install MSI Afterburner and leave its RivaTuner Statistics Server running during the game."
            }
            Self::NeedsProgram(_) => "Start that program and leave it running.",
            Self::SharesNothing(_) | Self::NoSensor(_) => {
                "Check the name on the Sensors page, or choose the sensor from the list there."
            }
            Self::NoCard(_) => {
                "Restart the PC, or look for the card in Device Manager. Some laptops switch it off in their power saving modes."
            }
            Self::CardAsleep => "It shows readings again as soon as an app uses the card.",
            Self::NotReported => "HWiNFO may know it: then choose its sensor on the Sensors page.",
            Self::NotAllowed("the location") => {
                "Open Windows Settings, Privacy & security, Location, and let desktop apps use it."
            }
            Self::TurnedOff => "Turn it on where you chose that.",
            _ => return None,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_why_and_what_helps() {
        let missing = Missing::NoCpuTemperature;
        assert!(missing.why().contains("temperature"));
        assert!(missing.fix().unwrap().contains("HWiNFO"));
        let card = Missing::NoCard("NVIDIA GeForce".into());
        assert!(card.why().starts_with("NVIDIA GeForce isn't there"));
        assert_eq!(
            Missing::NoHardware("battery").why(),
            "This PC has no battery."
        );
        assert!(Missing::NoHardware("battery").fix().is_none());
    }
}
