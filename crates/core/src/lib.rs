//! Platform-independent logic for barometer: settings, formatting, alerts,
//! graph history, layout and placement. Ported from the Taskbar System Info
//! Windhawk mod (GPL-3.0). Nothing in this crate calls Windows.

pub mod alert;
pub mod color;
pub mod format;
pub mod history;
pub mod hotkey;
pub mod hwinfo;
pub mod layout;
pub mod limits;
pub mod metrics;
pub mod placement;
pub mod positions;
pub mod settings;
pub mod state;
pub mod version;
