//! Platform-independent logic for barometer: settings, formatting, alerts,
//! graph history, layout and placement. Partly ported from the Taskbar System
//! Info Windhawk mod (GPL-3.0). Nothing in this crate calls Windows.

pub mod action;
pub mod alert;
pub mod clock;
pub mod code;
pub mod color;
pub mod config;
pub mod details;
pub mod explain;
pub mod flow;
pub mod format;
pub mod history;
pub mod hotkey;
pub mod hwinfo;
pub mod item;
pub mod lang;
pub mod layout;
pub mod limits;
pub mod markdown;
pub mod metrics;
pub mod notes;
pub mod openrgb;
pub mod placement;
pub mod png;
pub mod positions;
pub mod programs;
pub mod reading;
pub mod record;
pub mod remote;
pub mod rules;
pub mod runner;
pub mod settings;
pub mod state;
pub mod sync;
pub mod themes;
pub mod version;
pub mod wake;

pub use toml;
