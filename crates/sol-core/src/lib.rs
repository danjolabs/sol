//! What Sol's host and its tools share: the [`Tool`] contract, the controls
//! their settings are built from, and where data lives.

mod chime;
mod notify;
mod place;
mod revision;
mod tool;
pub mod ui;

use std::path::PathBuf;

pub use chime::chime;
pub use notify::{Notification, notify, set_notifier};
pub use place::{Place, WindowType};
pub use revision::Revision;
pub use tool::{
    Entry, LoadSettings, OwnSettings, Page, PageFactory, Save, Start, State, Tool, ToolView,
    ViewFactory, WhileOn,
};

/// `%APPDATA%\sol` (settings, the scratchpad, tool data), or a development
/// build's own folder.
pub fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(sol_identity::DATA_FOLDER)
}
