//! Built-in plugins, as the host sees them. Each hands the host a
//! [`NativePlugin`]: its entry in the plugin list, the JS modules it serves,
//! its view if that is Rust (else gpui-shell loads the script in
//! `plugins/<id>/`), and what to start and save. The host doesn't know what
//! is inside.
//!
//! - `scratchpad.rs`: the scratchpad (a Rust view, and the text store).
//! - `pomodoro.rs`: the pomodoro timer behind the JS pomodoro plugin.

use std::rc::Rc;

use gpui_shell::{
    HostModule,
    gpui::{AnyView, App, FocusHandle, Window},
};

use crate::host::Place;

pub mod pomodoro;
pub mod scratchpad;

/// A built-in plugin's entry in the plugin list.
pub struct Entry {
    pub id: &'static str,
    pub name: &'static str,
    /// The panel it shows in until settings move it.
    pub place: Place,
    /// Where it may be placed. `None`: what `sol.json` next to the JS
    /// plugin's manifest declares, else everywhere.
    pub places: Option<Vec<Place>>,
    /// Whether the panel takes keyboard focus when this plugin is active.
    pub needs_focus: bool,
}

/// A plugin view written in Rust, shown in a panel.
pub trait PluginView {
    fn view(&self) -> AnyView;
    /// What gets the keyboard when the panel does.
    fn focus_handle(&self, cx: &App) -> FocusHandle;
    /// Exchanges edits with the plugin's state. The host calls it before
    /// saving, summoning, dismissing and unloading.
    fn sync(&self, _window: &mut Window, _cx: &mut App) {}
}

/// Runs once, as the application starts.
pub type Start = Box<dyn FnOnce(&mut App)>;

/// Writes a plugin's state to disk if it changed.
pub type Save = Box<dyn Fn() -> anyhow::Result<()>>;

/// Makes a plugin's Rust view in a panel window (each time it is loaded).
pub type ViewFactory = Box<dyn Fn(&mut Window, &mut App) -> Rc<dyn PluginView>>;

/// What a plugin's Rust side gives the host.
pub struct NativePlugin {
    pub entry: Entry,
    /// JS modules for the main window's script and for plugins.
    pub modules: Vec<HostModule>,
    /// Its Rust view. `None`: a JS plugin, loaded from `plugins/<id>/`.
    pub view: Option<ViewFactory>,
    /// Runs once, as the application starts (clocks, watchers, loops). The
    /// host takes it.
    pub start: Option<Start>,
    /// Writes the plugin's state to disk if it changed. Called about every
    /// 400 ms and on dismiss, unload and quit, after the views sync.
    pub save: Option<Save>,
}

/// Every built-in plugin, in list order.
pub fn native() -> Vec<NativePlugin> {
    vec![scratchpad::plugin(), pomodoro::plugin()]
}
