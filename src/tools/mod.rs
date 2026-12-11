//! Sol's tools. Each hands the host a [`Tool`]; the host places its views and
//! doesn't know what is inside.

use std::rc::Rc;

use std::collections::BTreeMap;

use gpui_kit::{AnyView, App, Window};
use serde_json::Value;

use crate::host::{Kind, Place};

pub mod browser;
pub mod pomodoro;
pub mod scratchpad;

/// A tool's entry in the tool list.
pub struct Entry {
    pub id: &'static str,
    pub name: &'static str,
    /// The panel it shows in until settings move it.
    pub place: Place,
    /// Where it may be placed; the first is its default.
    pub places: &'static [Place],
    /// How it shows until settings change it.
    pub kind: Kind,
    /// Whether its panel or window takes keyboard focus when it shows this tool.
    pub needs_focus: bool,
}

/// A tool's view in a panel.
pub trait ToolView {
    fn view(&self) -> AnyView;
    /// Gives it the keyboard (the panel took it).
    fn focus(&self, window: &mut Window, cx: &mut App);
    /// Hands over edits not yet passed on to the tool's state.
    fn sync(&self, _cx: &mut App) {}
    /// Whether it is its panel's active tool. Only the active one is drawn;
    /// a view with a native child window (the browser) hides it here.
    fn set_shown(&self, _shown: bool, _cx: &mut App) {}
}

/// Runs once, as the application starts.
pub type Start = Box<dyn FnOnce(&mut App)>;

/// Writes a tool's data to disk if it changed.
pub type Save = Box<dyn Fn() -> anyhow::Result<()>>;

/// A tool's part of `state.json`.
pub type State = Box<dyn Fn() -> Value>;

/// Makes a tool's view in a panel window.
pub type ViewFactory = Box<dyn Fn(&mut Window, &mut App) -> Rc<dyn ToolView>>;

/// Makes a tool's page in a main window.
pub type PageFactory = Box<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// A tool's page in the main window.
pub struct Page {
    /// Its entry in the main window's page list.
    pub label: &'static str,
    /// Makes the page, each time the main window opens.
    pub make: PageFactory,
}

/// What a tool gives the host.
pub struct Tool {
    pub entry: Entry,
    /// Its panel view, made each time it is turned on or moved.
    pub view: ViewFactory,
    /// Its page in the main window, if it has one.
    pub page: Option<Page>,
    /// Runs once, as the application starts.
    pub start: Option<Start>,
    /// Writes the tool's data to disk if it changed.
    pub save: Option<Save>,
    /// Its part of `state.json`, handed back to it at the next start.
    pub state: Option<State>,
}

/// Every tool, in list order, each with its part of the last `state.json`.
pub fn all(saved: &BTreeMap<String, Value>) -> Vec<Tool> {
    vec![scratchpad::tool(), pomodoro::tool(), browser::tool(saved.get("browser"))]
}
