//! Everything barometer can show, and what a value looks like.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::metrics::Memory;

/// What a number means, which decides how it is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Percent,
    /// Degrees Celsius.
    Temperature,
    /// Megahertz.
    Frequency,
    /// Watts.
    Power,
    /// A percentage, with used and total beside it.
    Memory,
    /// GiB.
    Size,
    /// Bytes per second.
    Rate,
    /// Turns per minute.
    Fan,
    /// Per second.
    Frames,
    /// Milliseconds.
    Delay,
    /// Seconds.
    Duration,
    /// On or off.
    Flag,
    Text,
    /// A number with a unit of its own.
    Other,
    /// Not a reading: a button or the runner.
    Extra,
}

impl Kind {
    const KEYS: [(Self, &'static str); 15] = [
        (Self::Percent, "percent"),
        (Self::Temperature, "celsius"),
        (Self::Frequency, "megahertz"),
        (Self::Power, "watts"),
        (Self::Memory, "memory"),
        (Self::Size, "gibibytes"),
        (Self::Rate, "bytesPerSecond"),
        (Self::Fan, "rpm"),
        (Self::Frames, "framesPerSecond"),
        (Self::Delay, "milliseconds"),
        (Self::Duration, "seconds"),
        (Self::Flag, "flag"),
        (Self::Text, "text"),
        (Self::Other, "other"),
        (Self::Extra, "extra"),
    ];

    /// For other programs, which need to know what a number means.
    pub fn key(self) -> &'static str {
        let found = Self::KEYS.iter().find(|(kind, _)| *kind == self);
        found.map_or("other", |(_, key)| key)
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let found = Self::KEYS.iter().find(|(_, k)| *k == key)?;
        Some(found.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Processor,
    Graphics,
    Memory,
    Disks,
    Network,
    Battery,
    Pc,
    Own,
    Extras,
}

impl Group {
    pub const ALL: [Self; 9] = [
        Self::Processor,
        Self::Graphics,
        Self::Memory,
        Self::Disks,
        Self::Network,
        Self::Battery,
        Self::Pc,
        Self::Own,
        Self::Extras,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Processor => "Processor",
            Self::Graphics => "Graphics card",
            Self::Memory => "Memory",
            Self::Disks => "Disks",
            Self::Network => "Network",
            Self::Battery => "Batteries",
            Self::Pc => "This PC",
            Self::Own => "Your own",
            Self::Extras => "Extras",
        }
    }
}

/// What the `source` of an item chooses, when the reading can use one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    None,
    Card,
    Drive,
    Adapter,
    /// An address on the internet or the home network.
    Host,
    Device,
    /// A sensor of another program.
    Sensor,
    /// A command whose first line of output is shown.
    Command,
    /// What a button does.
    Action,
}

/// The fixed facts about a reading.
#[derive(Clone, Copy, Debug)]
pub struct About {
    pub key: &'static str,
    pub group: Group,
    pub kind: Kind,
    /// What the taskbar shows in front of it.
    pub label: &'static str,
    /// In Segoe Fluent Icons and Segoe MDL2 Assets.
    pub icon: &'static str,
    pub title: &'static str,
    pub source: Source,
}

macro_rules! readings {
    ($($name:ident $key:literal $group:ident $kind:ident $label:literal $icon:literal $title:literal $source:ident;)*) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub enum Reading {
            #[default]
            $($name,)*
        }

        impl Reading {
            pub const ALL: &'static [Self] = &[$(Self::$name,)*];

            pub fn about(self) -> About {
                match self {
                    $(Self::$name => About {
                        key: $key,
                        group: Group::$group,
                        kind: Kind::$kind,
                        label: $label,
                        icon: $icon,
                        title: $title,
                        source: Source::$source,
                    },)*
                }
            }
        }
    };
}

readings! {
    CpuUse "cpuUse" Processor Percent "CPU" "\u{E950}" "Processor use" None;
    CpuTemp "cpuTemp" Processor Temperature "CPU" "\u{E9CA}" "Processor temperature" None;
    CpuSpeed "cpuSpeed" Processor Frequency "CPU" "\u{EC4A}" "Processor speed" None;
    CpuPower "cpuPower" Processor Power "CPU" "\u{E945}" "Processor power use" None;
    CpuCores "cpuCores" Processor Percent "CPU" "\u{E950}" "Each processor core" None;
    CpuSlowed "cpuSlowed" Processor Flag "SLOW" "\u{E7BA}" "Processor held back by heat or power" None;
    GpuUse "gpuUse" Graphics Percent "GPU" "\u{E7F4}" "Graphics card use" Card;
    GpuTemp "gpuTemp" Graphics Temperature "GPU" "\u{E9CA}" "Graphics card temperature" Card;
    GpuHotSpot "gpuHotSpot" Graphics Temperature "HOT" "\u{E9CA}" "Hottest spot on the graphics card" None;
    GpuSpeed "gpuSpeed" Graphics Frequency "GPU" "\u{EC4A}" "Graphics card speed" Card;
    GpuPower "gpuPower" Graphics Power "GPU" "\u{E945}" "Graphics card power use" Card;
    GpuFan "gpuFan" Graphics Fan "FAN" "\u{E9F5}" "Graphics card fan" Card;
    GpuEncode "gpuEncode" Graphics Percent "ENC" "\u{E8B2}" "Video encoding" Card;
    GpuDecode "gpuDecode" Graphics Percent "DEC" "\u{E8B2}" "Video decoding" Card;
    Vram "vram" Graphics Memory "VRAM" "\u{E964}" "Graphics memory" Card;
    NpuUse "npuUse" Graphics Percent "NPU" "\u{EA80}" "AI chip (NPU) use" None;
    CardLost "cardLost" Graphics Flag "GPU" "\u{E7BA}" "A graphics card went missing" None;
    Ram "ram" Memory Memory "RAM" "\u{E964}" "Memory use" None;
    RamFree "ramFree" Memory Size "FREE" "\u{E964}" "Free memory" None;
    PageFile "pageFile" Memory Percent "PAGE" "\u{E7C3}" "Page file use" None;
    DiskUse "diskUse" Disks Percent "DISK" "\u{EDA2}" "Disk activity" Drive;
    DiskRead "diskRead" Disks Rate "READ" "\u{E896}" "Disk reading speed" Drive;
    DiskWrite "diskWrite" Disks Rate "WRITE" "\u{E898}" "Disk writing speed" Drive;
    DiskSpace "diskSpace" Disks Memory "DISK" "\u{EDA2}" "Disk space used" Drive;
    DiskFree "diskFree" Disks Size "FREE" "\u{EDA2}" "Free disk space" Drive;
    DiskTemp "diskTemp" Disks Temperature "SSD" "\u{E9CA}" "SSD temperature" Drive;
    NetDown "netDown" Network Rate "\u{2193}" "\u{E74B}" "Download speed" Adapter;
    NetUp "netUp" Network Rate "\u{2191}" "\u{E74A}" "Upload speed" Adapter;
    Wifi "wifi" Network Percent "WIFI" "\u{E701}" "Wi-Fi strength" None;
    Vpn "vpn" Network Flag "VPN" "\u{E705}" "VPN" None;
    Online "online" Network Flag "NET" "\u{E774}" "Internet connection" None;
    DataUsed "dataUsed" Network Size "DATA" "\u{E9D2}" "Data used this month" None;
    Ping "ping" Network Delay "PING" "\u{E916}" "Ping" Host;
    Battery "battery" Battery Percent "BAT" "\u{E83F}" "Battery charge" None;
    BatteryTime "batteryTime" Battery Duration "LEFT" "\u{E823}" "Battery time left" None;
    BatteryPower "batteryPower" Battery Power "BAT" "\u{E945}" "Battery power" None;
    BatteryHealth "batteryHealth" Battery Percent "HEALTH" "\u{EB51}" "Battery health" None;
    DeviceBattery "deviceBattery" Battery Percent "MOUSE" "\u{E962}" "Mouse, headset or controller battery" Device;
    Fps "fps" Pc Frames "FPS" "\u{E7FC}" "Frames per second" None;
    Fan "fan" Pc Fan "FAN" "\u{E9F5}" "Fan speed" Sensor;
    Uptime "uptime" Pc Duration "UP" "\u{E916}" "Time since the last restart" None;
    RestartNeeded "restartNeeded" Pc Flag "RESTART" "\u{E72C}" "Restart needed" None;
    Microphone "microphone" Pc Flag "MIC" "\u{E720}" "Microphone in use" None;
    Camera "camera" Pc Flag "CAM" "\u{E722}" "Camera in use" None;
    Volume "volume" Pc Percent "VOL" "\u{E767}" "Volume" None;
    Song "song" Pc Text "\u{266A}" "\u{E8D6}" "Current song" None;
    PowerMode "powerMode" Pc Text "MODE" "\u{EC48}" "Power mode" None;
    TopApp "topApp" Pc Percent "APP" "\u{E74C}" "App using the processor most" None;
    TopMemoryApp "topMemoryApp" Pc Percent "APP" "\u{E74C}" "App using the most memory" None;
    Sensor "sensor" Own Other "" "\u{E95E}" "Any sensor of another program" Sensor;
    Script "script" Own Text "" "\u{E756}" "Text from your own script" Command;
    OtherPc "otherPc" Own Other "PC 2" "\u{E977}" "A reading of another PC" Host;
    Button "button" Extras Extra "" "\u{E7E8}" "Button" Action;
    Runner "runner" Extras Extra "" "\u{E9D9}" "Cat that runs faster with processor use" None;
}

impl Reading {
    pub fn key(self) -> &'static str {
        self.about().key
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|r| r.key() == key)
    }

    pub fn kind(self) -> Kind {
        self.about().kind
    }

    /// Whether more of it is worse, so that colours may warn about it.
    pub fn is_load(self) -> bool {
        matches!(
            self.kind(),
            Kind::Percent | Kind::Temperature | Kind::Memory
        ) && !matches!(
            self,
            Self::Wifi | Self::Battery | Self::BatteryHealth | Self::DeviceBattery | Self::Volume
        )
    }

    /// Whether a graph of it means something.
    pub fn has_graph(self) -> bool {
        !matches!(self.kind(), Kind::Flag | Kind::Text | Kind::Extra)
            && !matches!(
                self,
                Self::Uptime | Self::DataUsed | Self::BatteryHealth | Self::BatteryTime
            )
    }

    /// Whether reading it sends something over a network.
    pub fn goes_online(self) -> bool {
        matches!(self, Self::Ping | Self::OtherPc)
    }

    /// The full height of a graph or a dial, or `None` to follow the values.
    pub fn top(self) -> Option<f64> {
        match self.kind() {
            Kind::Percent | Kind::Temperature | Kind::Memory => Some(100.0),
            _ => None,
        }
    }
}

/// A reading, and which card, drive or sensor it is taken from.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Slot {
    pub reading: Reading,
    /// Empty for the usual one.
    pub source: String,
}

impl Slot {
    pub fn new(reading: Reading, source: &str) -> Self {
        // Without a use for it, a leftover source would only double the work.
        let source = match reading.about().source {
            Source::None => "",
            _ => source.trim(),
        };
        Self {
            reading,
            source: source.into(),
        }
    }
}

impl From<Reading> for Slot {
    fn from(reading: Reading) -> Self {
        Self::new(reading, "")
    }
}

/// Written as `gpuTemp` or `gpuTemp:Intel`, for commands and links.
impl fmt::Display for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.reading.key())?;
        if self.source.is_empty() {
            Ok(())
        } else {
            write!(f, ":{}", self.source)
        }
    }
}

impl std::str::FromStr for Slot {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let (key, source) = text.split_once(':').unwrap_or((text, ""));
        Reading::from_key(key.trim())
            .map(|reading| Self::new(reading, source))
            .ok_or(())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Value {
    pub number: f64,
    /// For [`Kind::Memory`].
    pub amount: Option<Memory>,
    /// The text itself, or the name of what the number belongs to.
    pub text: String,
    /// One number for each core.
    pub parts: Vec<f32>,
    /// When it isn't the reading's own kind, as for a sensor in volts.
    pub kind: Option<Kind>,
    /// For [`Kind::Other`].
    pub unit: String,
}

impl Value {
    pub fn number(number: f64) -> Self {
        Self {
            number,
            ..Self::default()
        }
    }

    pub fn flag(on: bool) -> Self {
        Self::number(f64::from(u8::from(on)))
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    pub fn named(self, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..self
        }
    }

    pub fn of(self, kind: Kind) -> Self {
        Self {
            kind: Some(kind),
            ..self
        }
    }

    pub fn is_on(&self) -> bool {
        self.number >= 0.5
    }
}

impl From<Memory> for Value {
    fn from(memory: Memory) -> Self {
        Self {
            number: memory.percent,
            amount: Some(memory),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_match_the_settings_file() {
        for (index, reading) in Reading::ALL.iter().enumerate() {
            let key = reading.key();
            let found = Reading::ALL.iter().position(|r| r.key() == key);
            assert_eq!(found, Some(index), "{key}");
            let written = toml::Value::try_from(reading).unwrap();
            assert_eq!(written.as_str(), Some(key));
            assert_eq!(Reading::from_key(key), Some(*reading));
        }
    }

    #[test]
    fn every_reading_can_be_recognized() {
        for reading in Reading::ALL {
            let about = reading.about();
            assert_eq!(about.icon.chars().count(), 1, "{}", about.key);
            assert!(!about.title.is_empty());
            // A graph needs numbers that go up and down.
            assert!(!reading.has_graph() || about.kind != Kind::Text);
        }
    }

    #[test]
    fn kinds_have_names() {
        for reading in Reading::ALL {
            let kind = reading.kind();
            assert_eq!(Kind::from_key(kind.key()), Some(kind));
        }
        assert_eq!(Kind::from_key("degrees"), None);
    }

    #[test]
    fn slots_are_written_and_read() {
        for text in ["cpuUse", "gpuTemp:Intel UHD", "ping:192.168.1.1"] {
            assert_eq!(text.parse::<Slot>().unwrap().to_string(), text);
        }
        assert!("nothing".parse::<Slot>().is_err());
        // The processor has only one source.
        assert_eq!(Slot::new(Reading::CpuUse, "x"), Reading::CpuUse.into());
    }
}
