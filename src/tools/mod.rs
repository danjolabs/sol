//! Sol's tools, as the host sees them. Each hands the host a [`Tool`]: its
//! entry in the tool list, its panel view, its page in the main window, and
//! what to start and save. The host doesn't know what is inside. A tool is on
//! or off in Settings; off takes its view out of its panel.
//!
//! - `scratchpad.rs`: the scratchpad (editor, and the text store).
//! - `pomodoro.rs`: the pomodoro (timer and view).
//! - `browser.rs`: the overlay browser (a web page in a panel).

use std::rc::Rc;

use gpui_kit::{AnyView, App, Window};

use crate::host::Place;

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
    /// Whether the panel takes keyboard focus when this tool is active.
    pub needs_focus: bool,
}

/// A tool's view in a panel.
pub trait ToolView {
    fn view(&self) -> AnyView;
    /// Gives it the keyboard (the panel took it).
    fn focus(&self, window: &mut Window, cx: &mut App);
    /// Hands over edits not yet passed on to the tool's state. The host calls
    /// it before saving, summoning, dismissing and unloading.
    fn sync(&self, _cx: &mut App) {}
    /// Whether it is its panel's active tool. Only the active one is drawn;
    /// a view with a native child window (the browser) hides it here.
    fn set_shown(&self, _shown: bool, _cx: &mut App) {}
}

/// Runs once, as the application starts.
pub type Start = Box<dyn FnOnce(&mut App)>;

/// Writes a tool's state to disk if it changed.
pub type Save = Box<dyn Fn() -> anyhow::Result<()>>;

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
    /// Runs once, as the application starts (clocks, watchers, loops). The
    /// host takes it.
    pub start: Option<Start>,
    /// Writes the tool's state to disk if it changed. Called about every
    /// 400 ms and on dismiss, unload and quit, after the views sync.
    pub save: Option<Save>,
}

/// Every tool, in list order.
pub fn all() -> Vec<Tool> {
    vec![scratchpad::tool(), pomodoro::tool(), browser::tool()]
}
