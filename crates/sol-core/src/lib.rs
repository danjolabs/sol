//! What Sol's host and its tools share: the [`Tool`] contract, the controls
//! their settings are built from, and where data lives.

mod chime;
mod place;
mod revision;
mod tool;
pub mod ui;

use std::path::PathBuf;

pub use chime::chime;
pub use place::{Place, WindowType};
pub use revision::Revision;
pub use tool::{
    Entry, LoadSettings, OwnSettings, Page, PageFactory, Save, Start, State, Tool, ToolView,
    ViewFactory,
};

/// Settings, the scratchpad and tool data: `%APPDATA%\sol` on Windows, else
/// `$XDG_DATA_HOME/sol`, by default `~/.local/share/sol`.
pub fn data_dir() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            // The XDG spec has relative paths ignored.
            .filter(|dir| dir.is_absolute())
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))
    };
    base.unwrap_or_else(|| PathBuf::from(".")).join("sol")
}
