//! Sol's tools, as the host sees them. Each hands the host a [`Tool`]: its
//! entry in the tool list, its panel view, the JS modules the main window's
//! pages use, and what to start and save. The host doesn't know what is
//! inside. A tool is on or off in Settings; off takes its view out of its
//! panel.
//!
//! - `scratchpad.rs`: the scratchpad (editor, and the text store).
//! - `pomodoro.rs`: the pomodoro (timer and view).

use std::rc::Rc;

use gpui_shell::{
    HostModule,
    gpui::{AnyView, App, FocusHandle, Window},
};

use crate::host::Place;

pub mod pomodoro;
pub mod scratchpad;

/// A built-in tool's entry in the tool list.
pub struct Entry {
    pub id: &'static str,
    pub name: &'static str,
    /// The panel it shows in until settings move it.
    pub place: Place,
    /// Where it may be placed; the first is its default.
    pub places: &'static [Place],
    /// Whether the panel takes keyboard focus when this tool is active.
    pub needs_focus: bool,
}

/// A tool's view in a panel.
pub trait ToolView {
    fn view(&self) -> AnyView;
    /// What gets the keyboard when the panel does.
    fn focus_handle(&self, cx: &App) -> FocusHandle;
    /// Exchanges edits with the tool's state. The host calls it before
    /// saving, summoning, dismissing and unloading.
    fn sync(&self, _window: &mut Window, _cx: &mut App) {}
}

/// Runs once, as the application starts.
pub type Start = Box<dyn FnOnce(&mut App)>;

/// Writes a tool's state to disk if it changed.
pub type Save = Box<dyn Fn() -> anyhow::Result<()>>;

/// Makes a tool's view in a panel window.
pub type ViewFactory = Box<dyn Fn(&mut Window, &mut App) -> Rc<dyn ToolView>>;

/// What a tool's Rust side gives the host.
pub struct Tool {
    pub entry: Entry,
    /// JS modules for the main window's script and for tools.
    pub modules: Vec<HostModule>,
    /// Its panel view, made each time it is turned on or moved.
    pub view: ViewFactory,
    /// Runs once, as the application starts (clocks, watchers, loops). The
    /// host takes it.
    pub start: Option<Start>,
    /// Writes the tool's state to disk if it changed. Called about every
    /// 400 ms and on dismiss, unload and quit, after the views sync.
    pub save: Option<Save>,
}

/// Every built-in tool, in list order.
pub fn all() -> Vec<Tool> {
    vec![scratchpad::tool(), pomodoro::tool()]
}
