//! What the widget is made of when its content is chosen by hand.

use serde::{Deserialize, Serialize};

use crate::action::Action;
use crate::color::Color;
use crate::reading::{Kind, Reading, Slot, Source};

/// How one reading is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Look {
    #[default]
    Text,
    /// Text, and a history graph after it.
    Graph,
    /// The graph shows the detail too, as a second line.
    Both,
    /// Only the graph.
    GraphOnly,
    /// The graph lies behind the text, so it takes no extra room.
    Behind,
    /// Text, and a thin bar below it.
    Bar,
    /// A ring as high as the widget, with the number inside.
    Ring,
    /// A dial with a needle, like on a real barometer.
    Dial,
}

impl Look {
    pub const ALL: [(Self, &'static str); 8] = [
        (Self::Text, "Numbers"),
        (Self::Graph, "Numbers and a graph"),
        (Self::Both, "One graph with both"),
        (Self::GraphOnly, "Only a graph"),
        (Self::Behind, "Graph behind the numbers"),
        (Self::Bar, "Numbers over a bar"),
        (Self::Ring, "Ring"),
        (Self::Dial, "Dial"),
    ];

    /// Whether it needs the height of both rows.
    pub fn is_tall(self) -> bool {
        matches!(self, Self::Ring | Self::Dial)
    }

    pub fn has_history(self) -> bool {
        matches!(
            self,
            Self::Graph | Self::Both | Self::GraphOnly | Self::Behind
        )
    }
}

/// Which of all values since the start is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stat {
    #[default]
    Now,
    Lowest,
    Average,
    Highest,
}

impl Stat {
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::Now, "Now"),
        (Self::Lowest, "Lowest so far"),
        (Self::Average, "Average"),
        (Self::Highest, "Highest so far"),
    ];
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct Item {
    pub reading: Reading,
    /// Which card, drive, sensor, address, command or action. See [`Source`].
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(skip_serializing_if = "is_default")]
    pub look: Look,
    /// Empty for the usual one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(skip_serializing_if = "is_default")]
    pub hide_label: bool,
    /// A second value after the first. The same reading again means the used
    /// and total amount.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Reading>,
    #[serde(skip_serializing_if = "is_default")]
    pub stat: Stat,
    /// For the graph, bar, ring or dial. Empty for the usual one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub color: String,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl Item {
    pub fn new(reading: Reading, look: Look) -> Self {
        Self {
            reading,
            look,
            ..Self::default()
        }
    }

    pub fn with(self, detail: Reading) -> Self {
        Self {
            detail: Some(detail),
            ..self
        }
    }

    pub fn slot(&self) -> Slot {
        Slot::new(self.reading, &self.source)
    }

    /// The second value, unless it is the amount that comes with the first.
    pub fn detail_slot(&self) -> Option<Slot> {
        let detail = self.detail.filter(|d| *d != self.reading)?;
        // The same card or drive, if both readings can have one.
        let same = detail.about().source == self.reading.about().source;
        Some(Slot::new(detail, if same { &self.source } else { "" }))
    }

    pub fn shows_amount(&self) -> bool {
        self.detail == Some(self.reading) && self.reading.kind() == Kind::Memory
    }

    pub fn label(&self) -> &str {
        if self.label.is_empty() {
            self.reading.about().label
        } else {
            &self.label
        }
    }

    pub fn action(&self) -> Option<Action> {
        (self.reading == Reading::Button).then(|| self.source.parse().unwrap_or_default())
    }

    /// Two rows high.
    pub fn is_tall(&self) -> bool {
        self.look.is_tall() || self.reading.kind() == Kind::Extra
    }

    /// Changes what makes no sense together. Returns whether it is usable.
    pub fn sanitize(&mut self) -> bool {
        self.source = self.source.trim().into();
        if self.reading.about().source == Source::None {
            self.source.clear();
        }
        if !self.color.is_empty() && Color::parse(&self.color).is_none() {
            self.color.clear();
        }
        if self.look.has_history() && !self.reading.has_graph() {
            self.look = Look::Text;
        }
        if self.look != Look::Text && self.reading.kind() == Kind::Extra {
            self.look = Look::Text;
        }
        if self.detail.is_some_and(|d| d.kind() == Kind::Extra) {
            self.detail = None;
        }
        if self.look == Look::Both && self.detail_slot().is_none_or(|d| !d.reading.has_graph()) {
            self.look = Look::Graph;
        }
        true
    }
}

/// A set of items that scrolling can switch to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct View {
    pub name: String,
    pub items: Vec<Item>,
}

/// The same readings as the usual layout, as a start for changes.
pub fn usual() -> Vec<Item> {
    use Reading::{CpuTemp, CpuUse, GpuTemp, GpuUse, Ram, Vram};
    vec![
        Item::new(CpuUse, Look::Graph).with(CpuTemp),
        Item::new(GpuUse, Look::Graph).with(GpuTemp),
        Item::new(Ram, Look::Bar).with(Ram),
        Item::new(Vram, Look::Bar).with(Vram),
    ]
}

/// What scrolling shows after the widget's own content, unless the user made
/// views of their own.
pub fn ready_made_views() -> Vec<View> {
    use Reading as R;
    let view = |name: &str, items: Vec<Item>| View {
        name: name.into(),
        items,
    };
    vec![
        view(
            "Processor",
            vec![
                Item::new(R::CpuUse, Look::Graph).with(R::CpuTemp),
                Item::new(R::CpuCores, Look::GraphOnly),
                Item::new(R::CpuSpeed, Look::Text),
                Item::new(R::CpuPower, Look::Text),
            ],
        ),
        view(
            "Graphics card",
            vec![
                Item::new(R::GpuUse, Look::Graph).with(R::GpuTemp),
                Item::new(R::Vram, Look::Bar).with(R::Vram),
                Item::new(R::GpuSpeed, Look::Text),
                Item::new(R::GpuPower, Look::Text),
            ],
        ),
        view(
            "Memory and disks",
            vec![
                Item::new(R::Ram, Look::Bar).with(R::Ram),
                Item::new(R::DiskSpace, Look::Bar).with(R::DiskSpace),
                Item::new(R::DiskRead, Look::Graph),
                Item::new(R::DiskWrite, Look::Graph),
            ],
        ),
        view(
            "Network",
            vec![
                Item::new(R::NetDown, Look::Graph),
                Item::new(R::NetUp, Look::Graph),
                Item::new(R::Wifi, Look::Text),
                Item::new(R::DataUsed, Look::Text),
            ],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_only_what_differs() {
        let item = Item::new(Reading::CpuUse, Look::Graph).with(Reading::CpuTemp);
        let text = toml::to_string(&item).unwrap();
        assert_eq!(
            text,
            "reading = \"cpuUse\"\nlook = \"graph\"\ndetail = \"cpuTemp\"\n"
        );
        assert_eq!(toml::from_str::<Item>(&text).unwrap(), item);
        assert!(toml::from_str::<Item>("reading = \"cpuUse\"\ncolour = 1").is_err());
    }

    #[test]
    fn details_belong_to_the_same_card() {
        let item = Item {
            source: "Intel".into(),
            ..Item::new(Reading::GpuUse, Look::Text).with(Reading::GpuTemp)
        };
        assert_eq!(item.detail_slot().unwrap().to_string(), "gpuTemp:Intel");
        let other = Item {
            source: "Intel".into(),
            ..Item::new(Reading::GpuUse, Look::Text).with(Reading::DiskTemp)
        };
        assert_eq!(other.detail_slot().unwrap().to_string(), "diskTemp");
        let memory = Item::new(Reading::Ram, Look::Bar).with(Reading::Ram);
        assert!(memory.shows_amount() && memory.detail_slot().is_none());
    }

    #[test]
    fn impossible_combinations_are_simplified() {
        let look = |reading, look, detail| {
            let mut item = Item::new(reading, look);
            item.detail = detail;
            item.sanitize();
            item.look
        };
        assert_eq!(look(Reading::Song, Look::Graph, None), Look::Text);
        assert_eq!(look(Reading::Button, Look::Ring, None), Look::Text);
        assert_eq!(look(Reading::CpuUse, Look::Both, None), Look::Graph);
        let both = look(Reading::CpuUse, Look::Both, Some(Reading::GpuUse));
        assert_eq!(both, Look::Both);
    }

    #[test]
    fn ready_made_items_need_no_changes() {
        let views = ready_made_views();
        for item in views.iter().flat_map(|v| &v.items).chain(&usual()) {
            let mut same = item.clone();
            assert!(same.sanitize());
            assert_eq!(same, *item);
        }
    }
}
