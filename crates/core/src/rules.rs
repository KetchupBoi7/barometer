//! Alerts that do something: when they go off, and when they stay quiet.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::action::Action;
use crate::alert::RELEASE_MARGIN;
use crate::clock;
use crate::format;
use crate::lang::{fill, tr};
use crate::metrics::Snapshot;
use crate::reading::{Kind, Reading, Slot, Value};
use crate::settings::Settings;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum When {
    #[default]
    Above,
    Below,
    On,
    Off,
}

/// The sound that Windows uses for notifications.
pub const USUAL_SOUND: &str = "default";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Rule {
    pub on: bool,
    pub reading: Reading,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    pub when: When,
    /// In the reading's own unit, but in MB/s for speeds and in minutes for
    /// times. Not used for something that is on or off.
    pub value: i32,
    /// How long it has to last.
    pub seconds: i32,
    pub notify: bool,
    /// [`USUAL_SOUND`], a file, or empty for none.
    pub sound: String,
    pub action: Action,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            on: true,
            reading: Reading::CpuTemp,
            source: String::new(),
            when: When::Above,
            value: 95,
            seconds: 30,
            notify: true,
            sound: String::new(),
            action: Action::Nothing,
        }
    }
}

/// The rules that are there from the start. Only those about heat and a lost
/// graphics card are on.
pub fn usual() -> Vec<Rule> {
    let rule = |on, reading, when, value, seconds| Rule {
        on,
        reading,
        when,
        value,
        seconds,
        ..Rule::default()
    };
    vec![
        rule(true, Reading::CpuTemp, When::Above, 95, 30),
        rule(true, Reading::GpuTemp, When::Above, 90, 30),
        rule(true, Reading::CardLost, When::On, 0, 10),
        rule(false, Reading::CpuUse, When::Above, 95, 300),
        rule(false, Reading::Ram, When::Above, 95, 60),
        rule(false, Reading::TopMemoryApp, When::Above, 40, 60),
        rule(false, Reading::DiskSpace, When::Above, 95, 10),
        rule(false, Reading::Battery, When::Below, 15, 10),
        rule(false, Reading::Battery, When::Above, 80, 10),
        rule(false, Reading::Online, When::Off, 0, 15),
    ]
}

impl Rule {
    pub fn slot(&self) -> Slot {
        Slot::new(self.reading, &self.source)
    }

    pub fn sanitize(&mut self) {
        let flag = self.reading.kind() == Kind::Flag;
        if flag && matches!(self.when, When::Above | When::Below) {
            self.when = When::On;
        } else if !flag && matches!(self.when, When::On | When::Off) {
            self.when = When::Above;
        }
        self.seconds = self.seconds.clamp(0, 3600);
        self.value = self.value.clamp(0, 1_000_000);
    }

    /// What a value is compared with.
    fn limit(&self) -> f64 {
        let factor = match self.reading.kind() {
            Kind::Rate => 1024.0 * 1024.0,
            Kind::Duration => 60.0,
            _ => 1.0,
        };
        f64::from(self.value) * factor
    }

    /// Such as `Processor temperature above 95°C for 30 s`.
    pub fn describe(&self, settings: &Settings) -> String {
        let title = tr(self.reading.about().title);
        let limit = || {
            let value = Value::number(self.limit());
            format::value(self.reading, Some(&value), settings.units())
        };
        let what = match self.when {
            When::Above => fill(tr("{} above {}"), &[title, &limit()]),
            When::Below => fill(tr("{} below {}"), &[title, &limit()]),
            When::On => title.into(),
            When::Off => fill(tr("{} is off"), &[title]),
        };
        match self.seconds {
            0 => what,
            s if s % 60 == 0 => fill(tr("{} for {} min"), &[&what, &(s / 60).to_string()]),
            s => fill(tr("{} for {} s"), &[&what, &s.to_string()]),
        }
    }

    /// Whether the value breaks the rule, or still does if it did before.
    fn applies(&self, value: &Value, active: bool) -> bool {
        let limit = self.limit();
        let margin = if !active {
            0.0
        } else if self.reading.top().is_some() {
            RELEASE_MARGIN
        } else {
            limit * 0.05
        };
        // A full battery only matters while it is still being charged, and an
        // empty one while it isn't.
        let charging = value.text == CHARGING;
        match self.when {
            When::Above if self.reading == Reading::Battery && !charging => false,
            When::Below if self.reading == Reading::Battery && charging => false,
            When::Above => value.number >= limit - margin,
            When::Below => value.number <= limit + margin,
            When::On => value.is_on(),
            When::Off => !value.is_on(),
        }
    }
}

/// The text of a battery reading while the battery is being charged.
pub const CHARGING: &str = "charging";

/// What an alert wants to be done.
#[derive(Clone, Debug, PartialEq)]
pub struct Alarm {
    pub title: String,
    pub text: String,
    pub notify: bool,
    pub sound: String,
    pub action: Action,
}

/// What else is going on.
#[derive(Clone, Copy, Debug)]
pub struct Situation {
    pub now: Instant,
    /// Since midnight, local time.
    pub minute: i32,
    pub in_game: bool,
}

#[derive(Default)]
struct State {
    rule: Rule,
    since: Option<Instant>,
    active: bool,
    told: bool,
}

#[derive(Default)]
pub struct Engine {
    states: Vec<State>,
    snoozed_until: Option<Instant>,
}

impl Engine {
    /// No notifications or sounds for this long. Zero ends an earlier snooze.
    pub fn snooze(&mut self, now: Instant, minutes: i32) {
        let time = Duration::from_secs(minutes.max(0) as u64 * 60);
        self.snoozed_until = (minutes > 0).then(|| now + time);
    }

    pub fn snoozed(&self, now: Instant) -> bool {
        self.snoozed_until.is_some_and(|until| now < until)
    }

    /// Whether anything is wrong at the moment, told or not.
    pub fn any_active(&self) -> bool {
        self.states.iter().any(|state| state.active)
    }

    pub fn check(
        &mut self,
        settings: &Settings,
        snapshot: &Snapshot,
        situation: Situation,
    ) -> Vec<Alarm> {
        let rules = settings.rules.iter().filter(|rule| rule.on);
        let rules: Vec<&Rule> = rules.filter(|_| settings.alerts).collect();
        // A changed rule starts again; the others keep what they know.
        let mut old = std::mem::take(&mut self.states);
        self.states = rules
            .iter()
            .map(|rule| {
                let known = old.iter().position(|state| state.rule == **rule);
                known.map_or_else(
                    || State {
                        rule: (*rule).clone(),
                        ..State::default()
                    },
                    |index| old.swap_remove(index),
                )
            })
            .collect();

        let quiet = self.snoozed(situation.now)
            || (settings.quiet_in_games && situation.in_game)
            || clock::within(situation.minute, &settings.quiet_from, &settings.quiet_to);
        let mut alarms = Vec::new();
        for state in &mut self.states {
            let value = snapshot.value(&state.rule.slot());
            let Ok(value) = value else {
                // One missing sample says nothing. If it stays away, the
                // reading can't be too high either.
                state.since = None;
                continue;
            };
            if !state.rule.applies(&value, state.active) {
                state.since = None;
                state.active = false;
                state.told = false;
                continue;
            }
            let since = *state.since.get_or_insert(situation.now);
            let lasted = situation.now.saturating_duration_since(since);
            if !state.active && lasted < Duration::from_secs(state.rule.seconds as u64) {
                continue;
            }
            let first = !std::mem::replace(&mut state.active, true);
            let tell = !quiet && !state.told;
            state.told |= tell;
            let rule = &state.rule;
            let action = if first {
                rule.action.clone()
            } else {
                Action::Nothing
            };
            let speaks = tell && (rule.notify || !rule.sound.is_empty());
            if speaks || action != Action::Nothing {
                alarms.push(Alarm {
                    title: title(rule, &value, settings),
                    text: text(rule, &value, snapshot, settings),
                    notify: tell && rule.notify,
                    sound: if tell {
                        rule.sound.clone()
                    } else {
                        String::new()
                    },
                    action,
                });
            }
        }
        alarms
    }
}

fn title(rule: &Rule, value: &Value, settings: &Settings) -> String {
    let title = tr(rule.reading.about().title);
    match rule.when {
        When::On => title.into(),
        When::Off => fill(tr("{} is off"), &[title]),
        _ => {
            let value = format::value(rule.reading, Some(value), settings.units());
            format!("{title}: {value}")
        }
    }
}

fn text(rule: &Rule, value: &Value, snapshot: &Snapshot, settings: &Settings) -> String {
    let mut lines = Vec::new();
    if !value.text.is_empty() && value.text != CHARGING {
        lines.push(value.text.clone());
    }
    if matches!(rule.when, When::Above | When::Below) {
        lines.push(fill(tr("Alert: {}."), &[&rule.describe(settings)]));
    }
    // Who is behind it, if that is known.
    let busiest = match rule.reading {
        Reading::CpuTemp | Reading::CpuUse => Some(Reading::TopApp),
        Reading::Ram => Some(Reading::TopMemoryApp),
        _ => None,
    };
    if let Some(app) = busiest.and_then(|r| snapshot.value(&r.into()).ok()) {
        lines.push(fill(tr("Using the most: {}."), &[&app.text]));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Test {
        settings: Settings,
        engine: Engine,
        start: Instant,
    }

    impl Test {
        fn new(rule: Rule) -> Self {
            Self {
                settings: Settings {
                    rules: vec![rule],
                    ..Settings::default()
                },
                engine: Engine::default(),
                start: Instant::now(),
            }
        }

        fn at(&mut self, second: u64, value: Value) -> Vec<Alarm> {
            self.with(second, value, 720, false)
        }

        fn with(&mut self, second: u64, value: Value, minute: i32, in_game: bool) -> Vec<Alarm> {
            let now = self.start + Duration::from_secs(second);
            let mut snapshot = Snapshot::empty(now);
            let slot = self.settings.rules[0].slot();
            snapshot.more.insert(slot, Ok(value));
            let situation = Situation {
                now,
                minute,
                in_game,
            };
            self.engine.check(&self.settings, &snapshot, situation)
        }
    }

    fn hot() -> Rule {
        Rule {
            seconds: 10,
            ..Rule::default()
        }
    }

    #[test]
    fn waits_and_then_tells_once() {
        let mut test = Test::new(hot());
        assert!(test.at(0, Value::number(97.0)).is_empty());
        assert!(test.at(9, Value::number(97.0)).is_empty());
        let alarms = test.at(10, Value::number(97.0));
        assert_eq!(alarms.len(), 1);
        assert_eq!(alarms[0].title, "Processor temperature: 97°C");
        assert_eq!(
            alarms[0].text,
            "Alert: Processor temperature above 95°C for 10 s."
        );
        assert!(test.at(11, Value::number(99.0)).is_empty());
        // Just below the limit isn't over yet, and doesn't start it again.
        assert!(test.at(20, Value::number(93.0)).is_empty());
        assert!(test.at(40, Value::number(97.0)).is_empty());
        assert!(test.at(50, Value::number(60.0)).is_empty());
        assert!(test.at(60, Value::number(97.0)).is_empty());
        assert_eq!(test.at(70, Value::number(97.0)).len(), 1);
    }

    #[test]
    fn a_short_peak_is_no_alert() {
        let mut test = Test::new(hot());
        test.at(0, Value::number(97.0));
        test.at(5, Value::number(80.0));
        assert!(test.at(12, Value::number(97.0)).is_empty());
    }

    #[test]
    fn stays_quiet_when_asked_to_but_still_acts() {
        let rule = Rule {
            seconds: 0,
            action: Action::Efficiency,
            ..Rule::default()
        };
        let mut test = Test::new(rule);
        test.settings.quiet_from = "22:00".into();
        test.settings.quiet_to = "7:00".into();
        let alarms = test.with(0, Value::number(97.0), 23 * 60, false);
        assert_eq!(alarms.len(), 1);
        assert!(!alarms[0].notify && alarms[0].action == Action::Efficiency);
        // In the morning it is still hot, and that is worth telling.
        let alarms = test.with(10, Value::number(97.0), 8 * 60, false);
        assert!(alarms[0].notify && alarms[0].action == Action::Nothing);

        let mut test = Test::new(Rule {
            seconds: 0,
            ..Rule::default()
        });
        assert!(test.with(0, Value::number(97.0), 720, true).is_empty());
        test.settings.quiet_in_games = false;
        assert_eq!(test.with(1, Value::number(97.0), 720, true).len(), 1);
    }

    #[test]
    fn snoozing_ends_by_itself() {
        let mut test = Test::new(Rule {
            seconds: 0,
            ..Rule::default()
        });
        test.engine.snooze(test.start, 1);
        assert!(test.at(59, Value::number(97.0)).is_empty());
        assert_eq!(test.at(60, Value::number(97.0)).len(), 1);
    }

    #[test]
    fn a_full_battery_matters_only_while_charging() {
        let mut test = Test::new(Rule {
            reading: Reading::Battery,
            value: 80,
            seconds: 0,
            ..Rule::default()
        });
        assert!(test.at(0, Value::number(90.0)).is_empty());
        let charging = Value::number(90.0).named(CHARGING);
        let alarms = test.at(1, charging);
        assert_eq!(alarms[0].title, "Battery charge: 90%");
    }

    #[test]
    fn a_lost_card_is_named() {
        let mut test = Test::new(Rule {
            reading: Reading::CardLost,
            when: When::On,
            seconds: 0,
            ..Rule::default()
        });
        assert!(test.at(0, Value::flag(false)).is_empty());
        let alarms = test.at(1, Value::flag(true).named("NVIDIA GeForce"));
        assert_eq!(alarms[0].title, "A graphics card went missing");
        assert_eq!(alarms[0].text, "NVIDIA GeForce");
    }

    #[test]
    fn rules_only_ask_what_a_reading_can_answer() {
        let mut rule = Rule {
            reading: Reading::Vpn,
            ..Rule::default()
        };
        rule.sanitize();
        assert_eq!(rule.when, When::On);
        for mut rule in usual() {
            let same = rule.clone();
            rule.sanitize();
            assert_eq!(rule, same);
        }
        let minutes = Rule {
            seconds: 300,
            ..Rule::default()
        };
        assert_eq!(
            minutes.describe(&Settings::default()),
            "Processor temperature above 95°C for 5 min"
        );
    }
}
