//! What Sol's host and its tools share: the [`Tool`] contract, the controls
//! their settings are built from, and where data lives.

mod notify;
mod place;
mod revision;
mod sound;
mod tool;
pub mod ui;

use std::path::PathBuf;

pub use notify::{Notification, notify, set_notifier};
pub use place::{Place, WindowType};
pub use revision::Revision;
pub use sound::Sound;
pub use tool::{
    Entry, LoadSettings, Notifies, OwnSettings, Page, PageFactory, SampleNotification, Save, Start,
    State, Tool, ToolView, ViewFactory, WhileOn,
};

/// `%APPDATA%\sol` (settings, the scratchpad, tool data), or a development
/// build's own folder.
pub fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(sol_identity::DATA_FOLDER)
}
