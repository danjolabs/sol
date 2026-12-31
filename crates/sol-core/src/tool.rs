//! What a tool hands the host: a [`Tool`]. The host places its views and
//! doesn't know what is inside.

use std::{rc::Rc, sync::Arc};

use gpui_kit::{AnyView, App, Task, Window};
use serde_json::{Map, Value};

use crate::{Notification, Place, Revision, WindowType};

/// A tool's entry in the tool list. Where and how it shows counts only for a
/// tool with a view.
pub struct Entry {
    pub id: &'static str,
    pub name: &'static str,
    /// The panel it shows in until settings move it.
    pub place: Place,
    /// Where it may be placed; the first is its default.
    pub places: &'static [Place],
    /// How it shows until settings change it.
    pub window_type: WindowType,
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

/// Starts a tool's background work, which ends when the task is dropped.
pub type WhileOn = Box<dyn Fn(&mut App) -> Task<()>>;

/// Makes a notification like the ones a tool sends, to try its settings.
pub type SampleNotification = Rc<dyn Fn() -> Notification>;

/// What Settings needs from a tool that sends notifications.
pub struct Notifies {
    pub sample: SampleNotification,
    /// Whether the tool's own settings let it send any. Settings hides how they
    /// show if not.
    pub enabled: Rc<dyn Fn() -> bool>,
    /// The tool's own rows about them, above how they show.
    pub view: PageFactory,
}

/// Writes a tool's data to disk if it changed.
pub type Save = Box<dyn Fn() -> anyhow::Result<()>>;

/// Takes a tool's own settings as `settings.json` holds them.
pub type LoadSettings = Box<dyn Fn(&Map<String, Value>)>;

/// A tool's own settings, kept in `settings.json` under its id beside Sol's
/// keys for it.
pub struct OwnSettings {
    /// Heads its rows in Settings.
    pub title: &'static str,
    /// Takes what `settings.json` holds, once, as Sol starts.
    pub load: LoadSettings,
    /// What to write.
    pub values: Box<dyn Fn() -> Map<String, Value>>,
    /// JSON schema of each key, by key, for `settings.schema.json`.
    pub schema: Value,
    /// Bumped when a value changes, so Sol writes the file.
    pub changed: Arc<Revision>,
    /// Its rows in Settings, above Sol's.
    pub view: PageFactory,
}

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
    /// Its panel view, made each time it is turned on or moved. None for a tool
    /// that only works in the background.
    pub view: Option<ViewFactory>,
    /// Its page in the main window, if it has one.
    pub page: Option<Page>,
    /// Runs once, as the application starts.
    pub start: Option<Start>,
    /// Runs while the tool is on: started when it is turned on, or as Sol starts
    /// with it on, and dropped when it is turned off.
    pub while_on: Option<WhileOn>,
    /// For a tool that sends notifications.
    pub notifies: Option<Notifies>,
    /// Writes the tool's data to disk if it changed.
    pub save: Option<Save>,
    /// Its part of `state.json`, handed back to it at the next start.
    pub state: Option<State>,
    pub settings: Option<OwnSettings>,
}
