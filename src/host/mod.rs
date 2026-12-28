//! The Sol host: the panel windows, their hotkeys and the `popup` tools in
//! them, summon and dismiss with focus returned to the app underneath; the
//! `normal` tools' own windows; and the main window.
//!
//! - `panel.rs`: a panel window's root view.
//! - `tool_window.rs`: a `normal` tool's window.
//! - `window_slot.rs`: the window of a panel or a `normal` tool.
//! - `main_window/`: the main window and its Settings page.
//! - `files/`: `settings.json` and `state.json`.
//! - `control.rs`, `control_client.rs`: `sol://` URLs and the control pipe.

mod control;
pub mod control_client;
mod files;
mod main_window;
mod panel;
mod tool_window;
mod update;
mod window_slot;

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    rc::Rc,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Entity, Pixels, QuitMode, Size, Task,
    TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, point,
    px, size,
};
use serde_json::{Value, json};
use sol_core::{Place, Revision, Tool, WindowType, data_dir};

use crate::platform::{
    native::{self, NativeHandle},
    startup,
    win::{self, Chord, Hotkey, Tray, TrayAction},
};
pub use control::unregister_scheme;
pub use files::state::{StateFile, WindowState};
use files::{
    setting::{PanelSettings, SettingsFile, ToolSettings},
    state::{PanelState, WindowMode},
};
use panel::PanelRoot;
use tool_window::ToolRoot;
use update::UpdateStatus;
use window_slot::WindowSlot;

/// Whether a window can be hidden and shown again. Wayland has no such thing:
/// there a panel's or tool's window, with its tools' views, exists only while
/// it shows. What a tool must keep is in the tool, not in its view.
const HIDEABLE: bool = cfg!(windows);

/// A panel's size and margin limits, and its default size (logical px).
#[derive(Clone, Copy)]
pub struct Limits {
    pub width: (f32, f32),
    pub default_width: f32,
    /// Center panels only: side panels are as tall as the work area allows.
    pub height: Option<(f32, f32)>,
    pub default_height: f32,
    /// Side panels: from the screen edge. Center panels are centered (0).
    pub margin_x: f32,
    /// Side panels: from the top and bottom. Center panels: from their edge.
    pub margin_y: f32,
}

/// Phone to just past tablet portrait (768), so a web page gets its narrow or
/// tablet layout.
const SIDE_LIMITS: Limits = Limits {
    width: (400., 800.),
    default_width: 400.,
    height: None,
    default_height: 240.,
    margin_x: 32.,
    margin_y: 200.,
};

/// A bar over the app, not a second window.
const CENTER_LIMITS: Limits = Limits {
    width: (480., 720.),
    default_width: 600.,
    height: Some((200., 400.)),
    default_height: 240.,
    margin_x: 0.,
    margin_y: 16.,
};

pub fn limits(place: Place) -> Limits {
    if place.is_side() {
        SIDE_LIMITS
    } else {
        CENTER_LIMITS
    }
}

/// Tried in order when settings name no hotkey: vim's h, j, k, l for
/// left, down, up, right, then fallbacks.
fn default_hotkeys(place: Place) -> &'static [&'static str] {
    match place {
        Place::Left => &["Ctrl+Shift+Alt+H", "Ctrl+Alt+H"],
        Place::Bottom => &["Ctrl+Shift+Alt+J", "Ctrl+Alt+M"],
        Place::Top => &["Ctrl+Shift+Alt+K", "Ctrl+Alt+U"],
        Place::Right => &["Ctrl+Shift+Alt+L", "Ctrl+Alt+J"],
    }
}

#[derive(Clone, Debug)]
pub struct ToolInfo {
    pub id: String,
    pub name: String,
    /// The panel it shows in (`popup`), or where its window first opens (`normal`).
    pub place: Place,
    /// Where it may be placed.
    pub places: Vec<Place>,
    /// As read at start: changing it takes a restart.
    pub window_type: WindowType,
    /// What settings say, which the next start uses.
    pub window_type_setting: WindowType,
    /// Whether its panel or window takes keyboard focus when it shows this tool.
    pub takes_focus: bool,
    pub enabled: bool,
    /// Its view is in its panel or window.
    pub loaded: bool,
    /// Its window, for a `normal` tool.
    pub hwnd: Option<NativeHandle>,
    /// A `normal` tool's window is kept above other windows.
    pub pinned: bool,
    /// The chord from settings, if any.
    pub hotkey_setting: Option<String>,
    /// The chord actually registered.
    pub hotkey: Option<String>,
    /// Why the chord from settings isn't registered.
    pub hotkey_error: Option<String>,
    /// Why the last change of chord was refused (the chord before it stays).
    pub hotkey_rejected: Option<String>,
}

impl ToolInfo {
    /// A built-in tool's entry, on until settings turn it off.
    fn built_in(tool: &Tool) -> Self {
        let entry = &tool.entry;
        Self {
            id: entry.id.into(),
            name: entry.name.into(),
            place: entry.place,
            places: entry.places.to_vec(),
            window_type: entry.window_type,
            window_type_setting: entry.window_type,
            takes_focus: false,
            enabled: true,
            loaded: false,
            hwnd: None,
            pinned: false,
            hotkey_setting: None,
            hotkey: None,
            hotkey_error: None,
            hotkey_rejected: None,
        }
    }
}

/// What a panel was summoned over: an app, or another panel.
#[derive(Clone, Debug)]
pub struct Previous {
    pub hwnd: NativeHandle,
    /// When `hwnd` is another panel: what that one was summoned over, used if
    /// that panel is hidden by the time this one is dismissed.
    pub fallback: Option<Box<Previous>>,
}

/// One panel's settings and live state.
#[derive(Clone, Debug)]
pub struct Panel {
    pub place: Place,
    /// Off: the hotkey is ignored and the panel stays hidden.
    pub enabled: bool,
    /// Side panels: from the edge they're docked to. Center panels are centered, so unused.
    pub margin_x: f32,
    /// Side panels: from the top and bottom of the work area. Center panels: from their edge.
    pub margin_y: f32,
    /// Logical px. Dragged from the panel's inner edge.
    pub width: f32,
    /// Center panels only (side panels are full height).
    pub height: f32,
    pub active: String,
    pub shown: bool,
    pub hwnd: Option<NativeHandle>,
    pub previous: Option<Previous>,
    /// Has been the active window since it was summoned, so losing that closes
    /// it unless `pinned`.
    pub armed: bool,
    /// Stays up when another window takes the focus.
    pub pinned: bool,
    /// Pinned, shown and not focused: see-through, and clickable only on its
    /// focus button.
    pub faded: bool,
    /// Its opacity while faded, out of 255.
    pub faded_alpha: u8,
    /// Shown at `faded_alpha` while its slider is held.
    pub previewing: bool,
    /// The chord from settings, if any (otherwise `default_hotkeys`).
    pub hotkey_setting: Option<String>,
    /// The chord actually registered.
    pub hotkey: Option<String>,
    /// Why no chord is registered; shown in Settings.
    pub hotkey_error: Option<String>,
    /// Why the last change of chord was refused (the chord before it stays).
    pub hotkey_rejected: Option<String>,
}

impl Panel {
    fn new(place: Place) -> Self {
        Self {
            place,
            enabled: true,
            margin_x: 0.,
            margin_y: 0.,
            width: limits(place).default_width,
            height: limits(place).default_height,
            active: String::new(),
            shown: false,
            hwnd: None,
            previous: None,
            armed: false,
            pinned: false,
            faded: false,
            faded_alpha: FADED_ALPHA,
            previewing: false,
            hotkey_setting: None,
            hotkey: None,
            hotkey_error: None,
            hotkey_rejected: None,
        }
    }

    /// Sets the size, within the place's limits (`height` is ignored for side panels).
    pub fn set_size(&mut self, width: f32, height: f32) {
        let limits = limits(self.place);
        self.width = width.round().clamp(limits.width.0, limits.width.1);
        if let Some((min, max)) = limits.height {
            self.height = height.round().clamp(min, max);
        }
    }

    /// Sets the margins, within the place's limits.
    pub fn set_margins(&mut self, margin_x: f32, margin_y: f32) {
        let limits = limits(self.place);
        self.margin_x = margin_x.round().clamp(0., limits.margin_x);
        self.margin_y = margin_y.round().clamp(0., limits.margin_y);
    }

    pub fn apply_dock(&self) {
        if let Some(hwnd) = self.hwnd
            && let Some((area, scale)) = win::work_area(hwnd)
        {
            win::set_rect(hwnd, self.rect(area, scale));
        }
    }

    /// Where the panel goes in a work area (physical px, `scale` = DPI / 96).
    pub fn rect(&self, a: win::Rect, scale: f32) -> win::Rect {
        let px = |v: f32| (v * scale).round() as i32;
        let (aw, ah) = (a.right - a.left, a.bottom - a.top);
        let (mx, my) = (px(self.margin_x), px(self.margin_y));
        match self.place {
            Place::Left | Place::Right => {
                let w = px(self.width).min(aw - mx);
                let h = (ah - 2 * my).max(px(200.));
                let left = if self.place == Place::Left {
                    a.left + mx
                } else {
                    a.right - mx - w
                };
                win::Rect {
                    left,
                    top: a.top + my,
                    right: left + w,
                    bottom: a.top + my + h,
                }
            }
            Place::Top | Place::Bottom => {
                let w = px(self.width).min(aw);
                let h = px(self.height).min(ah - my);
                let top = if self.place == Place::Top {
                    a.top + my
                } else {
                    a.bottom - my - h
                };
                let left = a.left + (aw - w) / 2;
                win::Rect {
                    left,
                    top,
                    right: left + w,
                    bottom: top + h,
                }
            }
        }
    }

    /// The size to ask the compositor for, which stretches a side panel
    /// between the edges it is anchored to when its height is 0.
    pub fn surface_size(&self) -> Size<Pixels> {
        let height = if self.place.is_side() {
            0.
        } else {
            self.height
        };
        size(px(self.width), px(height))
    }

    /// Touching the screen edge it sits on, so it only needs a border on the
    /// sides facing the desktop.
    pub fn flush(&self) -> bool {
        if self.place.is_side() {
            self.margin_x == 0. && self.margin_y == 0.
        } else {
            self.margin_y == 0.
        }
    }

    fn snapshot(&self) -> Value {
        json!({
            "place": self.place.as_str(),
            "enabled": self.enabled,
            "hotkey": self.hotkey,
            "hotkey_error": self.hotkey_error,
            "shown": self.shown,
            "active": self.active,
            "width": self.width,
            "height": self.height,
            "margin_x": self.margin_x,
            "margin_y": self.margin_y,
            "pinned": self.pinned,
            "faded_alpha": self.faded_alpha,
        })
    }
}

#[derive(Clone, Debug)]
pub enum Command {
    Toggle(Place),
    Summon(Place),
    Dismiss(Place),
    SetTool(String, bool),
    /// Moves a tool to another panel (unload, then load in that window).
    SetToolPlace(String, Place),
    Activate(String),
    NextTool(Place, isize),
    SetPanel(Place, bool),
    /// Logical px (`height` is ignored for side panels). Sent when a resize drag ends.
    SetSize {
        place: Place,
        width: f32,
        height: f32,
    },
    /// Logical px: `margin_x` from the side panel's edge, `margin_y` from the top and bottom.
    SetMargins {
        place: Place,
        margin_x: f32,
        margin_y: f32,
    },
    SetHideFromCapture(bool),
    /// Whether signing in to Windows starts Sol.
    SetStartAtSignIn(bool),
    /// Whether a tool's panel or window takes the keyboard from the next time it shows.
    SetToolFocus(String, bool),
    /// Keeps a `normal` tool's window above other windows, or lets it go.
    SetToolPinned(String, bool),
    /// Keeps a panel up when it loses the focus, or lets it close then.
    SetPanelPinned(Place, bool),
    /// Gives a shown panel the focus, and its active tool the keyboard.
    FocusPanel(Place),
    /// A panel's opacity while faded, out of 255 (at least `MIN_FADED_ALPHA`),
    /// shown on the panel until `EndFadePreview`. Sent on every move of its
    /// slider, so `state.json` gets it with the next sync rather than at once.
    SetPanelFadedAlpha(Place, u8),
    /// The slider is let go: a panel that isn't faded is opaque again.
    EndFadePreview(Place),
    /// The window type a tool gets from the next start.
    SetToolWindowType(String, WindowType),
    /// A panel's chord; none: Sol's defaults for its place.
    SetPanelHotkey(Place, Option<String>),
    /// A tool's chord; none: no hotkey.
    SetToolHotkey(String, Option<String>),
    /// Stops the hotkeys while a chord is recorded in Settings, or starts them again.
    PauseHotkeys(bool),
    /// Starts a new Sol once this one has quit.
    Restart,
    /// Looks for a newer release.
    CheckForUpdate,
    /// Downloads and starts the newer release's installer, then quits.
    InstallUpdate,
    /// Opens the folder that holds `settings.json` in Explorer.
    OpenDataFolder,
    /// Shows a tool: its panel with it active, or its window.
    ShowTool(String),
    HideTool(String),
    /// Hides a tool that is showing (in front, for a `normal` tool that takes
    /// focus), else shows it.
    ToggleTool(String),
    /// Opens the main window, or brings it to the front; on a page if given
    /// (`"settings"`, a tool id, …).
    ShowMain(Option<String>),
    Quit,
}

pub struct SolState {
    pub tools: Vec<ToolInfo>,
    pub panels: [Panel; 4],
    pub hide_from_capture: bool,
    /// As Windows had it when last read; not in `settings.json`.
    pub start_at_sign_in: bool,
    pub update: UpdateStatus,
    /// The `normal` tools' windows, by tool id: as `state.json` had them, then
    /// as they are once shown.
    pub windows: BTreeMap<String, WindowState>,
    /// Each tool's own settings, by tool id, as `settings.json` writes them.
    own_settings: BTreeMap<String, serde_json::Map<String, Value>>,
    /// The main window should switch to this page: (request id, page). The id
    /// goes up on every request so the main window can tell a new one from an old one.
    pub page_request: (u64, String),
    pub log: VecDeque<String>,
    commands: VecDeque<Command>,
    /// Bumped on any change a view shows.
    pub revision: Arc<Revision>,
    /// Bumped when a command is queued.
    command_signal: Arc<Revision>,
    /// Bumped when a panel may have to fade or stop fading: it shows, its pin
    /// changes, or it gains or loses the focus.
    pub panel_signal: Arc<Revision>,
}

pub type Shared = Rc<RefCell<SolState>>;

/// Given to the Sol a restart starts: it waits for this one to be gone
/// instead of handing over to it.
pub const RESTART_ARG: &str = "--restarted";

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

impl SolState {
    /// The tools in the order given, with the settings and the last state applied.
    pub fn new(
        tools: &[Tool],
        saved: &StateFile,
        windows: BTreeMap<String, WindowState>,
    ) -> Shared {
        let mut state = Self {
            tools: tools.iter().map(ToolInfo::built_in).collect(),
            panels: Place::ALL.map(Panel::new),
            hide_from_capture: true,
            start_at_sign_in: startup::starts_at_sign_in(),
            update: UpdateStatus::default(),
            windows,
            own_settings: BTreeMap::new(),
            page_request: (0, String::new()),
            log: VecDeque::new(),
            commands: VecDeque::new(),
            revision: Arc::default(),
            command_signal: Arc::default(),
            panel_signal: Arc::default(),
        };
        state.load_settings();
        let schemas: Vec<(&str, &Value)> = tools
            .iter()
            .filter_map(|t| Some((t.entry.id, &t.settings.as_ref()?.schema)))
            .collect();
        if let Err(error) = SettingsFile::write_schema(&data_dir(), &schemas) {
            state.log(format!("settings schema not written: {error}"));
        }
        for tool in tools {
            if let Some(settings) = &tool.settings {
                (settings.load)(
                    state
                        .own_settings
                        .get(tool.entry.id)
                        .unwrap_or(&serde_json::Map::new()),
                );
            }
        }
        for tool in &mut state.tools {
            tool.pinned = state.windows.get(&tool.id).is_some_and(|w| w.pinned);
        }
        for panel in &mut state.panels {
            let Some(saved) = saved.panels.get(&panel.place) else {
                continue;
            };
            if let Some(active) = saved.active.clone() {
                panel.active = active;
            }
            panel.pinned = saved.pinned;
            if let Some(alpha) = saved.faded_alpha {
                panel.faded_alpha = alpha.max(MIN_FADED_ALPHA);
            }
        }
        Rc::new(RefCell::new(state))
    }

    /// Panels, hotkeys and tool places from `settings.json`.
    fn load_settings(&mut self) {
        let saved = match SettingsFile::read(&settings_path()) {
            Ok(Some(saved)) => saved,
            Ok(None) => return,
            Err(error) => {
                self.log(error);
                return;
            }
        };
        for panel in &mut self.panels {
            let v = saved.panels.get(panel.place);
            panel.enabled = v.enabled;
            panel.set_margins(v.margin_x, v.margin_y);
            panel.set_size(
                v.width.unwrap_or(panel.width),
                v.height.unwrap_or(panel.height),
            );
            panel.hotkey_setting = v.hotkey.clone();
        }
        self.hide_from_capture = saved.hide_from_capture;
        for p in &mut self.tools {
            let own = saved.tools.get(&p.id).cloned().unwrap_or_default();
            let place = own
                .place
                .or(saved.tool_places.get(&p.id).copied())
                .or(saved.plugin_places.get(&p.id).copied());
            if let Some(place) = place {
                p.place = place;
            }
            let enabled = own
                .enabled
                .or(saved.tools_enabled.get(&p.id).copied())
                .or(saved.plugins_enabled.get(&p.id).copied());
            if let Some(on) = enabled {
                p.enabled = on;
            }
            if let Some(focus) = own.focus {
                p.takes_focus = focus;
            }
            if let Some(window_type) = own.window_type {
                p.window_type = window_type;
                p.window_type_setting = window_type;
            }
            p.hotkey_setting = own.hotkey;
            self.own_settings.insert(p.id.clone(), own.own);
        }
        self.fix_places();
    }

    fn save_settings(&self) {
        let mut file = SettingsFile::default();
        for p in &self.panels {
            *file.panels.get_mut(p.place) = PanelSettings {
                enabled: p.enabled,
                width: Some(p.width),
                height: Some(p.height),
                margin_x: p.margin_x,
                margin_y: p.margin_y,
                hotkey: p.hotkey_setting.clone(),
            };
        }
        for t in &self.tools {
            file.tools.insert(
                t.id.clone(),
                ToolSettings {
                    enabled: Some(t.enabled),
                    focus: Some(t.takes_focus),
                    window_type: Some(t.window_type_setting),
                    place: Some(t.place),
                    hotkey: t.hotkey_setting.clone(),
                    own: self.own_settings.get(&t.id).cloned().unwrap_or_default(),
                },
            );
        }
        file.hide_from_capture = self.hide_from_capture;
        let path = settings_path();
        if let Err(error) = file.write(&path) {
            eprintln!("sol: could not write {}: {error}", path.display());
        }
    }

    /// A tool whose saved place it doesn't allow goes to its first allowed one.
    fn fix_places(&mut self) {
        for p in &mut self.tools {
            if !p.places.contains(&p.place) {
                p.place = p.places[0];
            }
        }
    }

    pub fn panel(&self, place: Place) -> &Panel {
        &self.panels[place.index()]
    }

    pub fn panel_mut(&mut self, place: Place) -> &mut Panel {
        &mut self.panels[place.index()]
    }

    pub fn push(&mut self, command: Command) {
        self.commands.push_back(command);
        self.command_signal.bump();
    }

    pub fn log(&mut self, line: impl Into<String>) {
        let line = line.into();
        eprintln!("sol: {line}");
        self.log.push_back(line);
        while self.log.len() > 40 {
            self.log.pop_front();
        }
        self.revision.bump();
    }

    pub fn tool(&self, id: &str) -> Option<&ToolInfo> {
        self.tools.iter().find(|p| p.id == id)
    }

    fn tool_mut(&mut self, id: &str) -> Option<&mut ToolInfo> {
        self.tools.iter_mut().find(|p| p.id == id)
    }

    /// The enabled and loaded `popup` tools in a place's panel, in list order.
    pub fn usable(&self, place: Place) -> impl Iterator<Item = &ToolInfo> {
        self.tools.iter().filter(move |p| {
            p.window_type == WindowType::Popup && p.place == place && p.enabled && p.loaded
        })
    }

    pub fn active_takes_focus(&self, place: Place) -> bool {
        self.tool(&self.panel(place).active)
            .is_some_and(|p| p.takes_focus)
    }

    /// What the control pipe replies with.
    pub fn snapshot(&self) -> Value {
        json!({
            "revision": self.revision.get() as f64,
            "panels": self.panels.iter().map(Panel::snapshot).collect::<Vec<_>>(),
            "hide_from_capture": self.hide_from_capture,
            "start_at_sign_in": self.start_at_sign_in,
            "page_request": { "id": self.page_request.0 as f64, "page": self.page_request.1 },
            "tools": self.tools.iter().map(|p| json!({
                "id": p.id,
                "name": p.name,
                "place": p.place.as_str(),
                "places": p.places.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
                "window_type": p.window_type.as_str(),
                "window_type_after_restart": p.window_type_setting.as_str(),
                "takes_focus": p.takes_focus,
                "enabled": p.enabled,
                "loaded": p.loaded,
                "hotkey": p.hotkey,
                "hotkey_error": p.hotkey_error,
                "window_shown": p.hwnd.map(win::is_visible),
                "pinned": p.pinned,
            })).collect::<Vec<_>>(),
        })
    }
}

/// One panel window.
pub struct PanelHost {
    window: WindowSlot,
    pub root: Entity<PanelRoot>,
    hotkey: Arc<Hotkey>,
}

/// A `normal` tool's window.
pub struct ToolWindow {
    id: String,
    window: WindowSlot,
    root: Entity<ToolRoot>,
    hwnd: Option<NativeHandle>,
    /// Until it is first shown, `state.json`'s window state for it stands.
    shown_once: Cell<bool>,
}

/// Everything the main-thread loops need.
pub struct Host {
    pub state: Shared,
    /// The tools (their `start` already taken).
    tools: Rc<Vec<Tool>>,
    /// What `state.json` holds, so it is written only when that changes.
    saved_state: RefCell<String>,
    pub panels: [PanelHost; 4],
    tool_windows: Vec<ToolWindow>,
    /// Every tool's hotkey slot, in the order of `SolState::tools`.
    tool_hotkeys: Vec<(String, Arc<Hotkey>)>,
    /// The main window, while it is open (shared with the task opening it).
    main: Rc<RefCell<MainWindow>>,
}

/// Where the main window is. Windows open on a later turn of the loop, so
/// there is a moment when it is asked for but not there yet.
#[derive(Clone, Copy)]
enum MainWindow {
    Closed,
    Opening,
    Open(AnyWindowHandle),
}

fn main_window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1200.), px(800.)),
            cx,
        ))),
        // The system title bar is hidden on Windows and macOS; `MainView` draws
        // its own (drag strip + caption buttons).
        titlebar: Some(TitlebarOptions {
            title: Some("Sol".into()),
            appears_transparent: cfg!(any(windows, target_os = "macos")),
            traffic_light_position: cfg!(target_os = "macos").then(|| point(px(12.), px(12.))),
        }),
        window_min_size: Some(size(px(640.), px(420.))),
        app_id: Some("danjolabs-sol".into()),
        ..Default::default()
    }
}

fn panel_options(cx: &App) -> WindowOptions {
    // Placed for real (`Panel::apply_dock`) right after the window exists.
    let bounds = Bounds::centered(None, size(px(SIDE_LIMITS.default_width), px(720.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        kind: WindowType::Popup.into(),
        focus: false,
        show: false,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Opaque,
        ..Default::default()
    }
}

/// A panel's window where it opens already shown: docked by the compositor,
/// over the other windows and clear of bars.
fn shown_panel_options(panel: &Panel, cx: &App) -> WindowOptions {
    let bounds = Bounds::new(point(px(0.), px(0.)), panel.surface_size());
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        kind: docked_kind(panel),
        focus: true,
        show: true,
        ..panel_options(cx)
    }
}

#[cfg(target_os = "linux")]
fn docked_kind(panel: &Panel) -> WindowKind {
    use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};

    let (x, y) = (px(panel.margin_x), px(panel.margin_y));
    let none = px(0.);
    // Margins: top, right, bottom, left.
    let (anchor, margin) = match panel.place {
        Place::Left => (Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT, (y, none, y, x)),
        Place::Right => (
            Anchor::TOP | Anchor::BOTTOM | Anchor::RIGHT,
            (y, x, y, none),
        ),
        Place::Top => (Anchor::TOP, (y, none, none, none)),
        Place::Bottom => (Anchor::BOTTOM, (none, none, y, none)),
    };
    WindowKind::LayerShell(LayerShellOptions {
        // Compositor rules (no screen sharing, blur) name the panels by it.
        namespace: "sol-panel".into(),
        layer: Layer::Top,
        anchor,
        margin: Some(margin),
        keyboard_interactivity: KeyboardInteractivity::OnDemand,
        ..Default::default()
    })
}

#[cfg(not(target_os = "linux"))]
fn docked_kind(_: &Panel) -> WindowKind {
    WindowType::Popup.into()
}

/// Starts the tools, opens the main window, the hidden panel windows and the
/// `normal` tools' hidden windows, then loads the enabled tools, registers the
/// hotkeys, serves the control pipe and starts the loops. `startup_command`
/// is a `sol://` URL Sol was launched with.
pub fn start(state: Shared, mut tools: Vec<Tool>, startup_command: Option<String>, cx: &mut App) {
    for tool in &mut tools {
        if let Some(start) = tool.start.take() {
            start(cx);
        }
    }
    // First: Windows applies the launcher's show command (e.g. "start
    // minimized") to a process's first window, and that must not be a panel.
    // (Windows open in the order they are asked for.)
    let tools = Rc::new(tools);
    let opening_main = open_main_window(&state, &tools, cx);
    if !HIDEABLE {
        // Closing the main window leaves no window at all when no panel shows.
        cx.set_quit_mode(QuitMode::Explicit);
    }
    let opening_panels = Place::ALL.map(|place| open_panel(&state, place, cx));
    let normal: Vec<String> = state
        .borrow()
        .tools
        .iter()
        .filter(|t| t.window_type == WindowType::Normal)
        .map(|t| t.id.clone())
        .collect();
    let opening_tools: Vec<_> = normal
        .into_iter()
        .map(|id| open_tool_window(&state, id, cx))
        .collect();

    cx.spawn(async move |cx| {
        let main = opening_main.await;
        let mut panels = Vec::with_capacity(Place::ALL.len());
        for opening in opening_panels {
            panels.push(opening.await);
        }
        let panels: [PanelHost; 4] = panels
            .try_into()
            .unwrap_or_else(|_| unreachable!("one panel per place"));
        let mut tool_windows = Vec::new();
        for opening in opening_tools {
            tool_windows.extend(opening.await);
        }
        cx.update(|cx| {
            finish_start(
                state,
                tools,
                main,
                panels,
                tool_windows,
                startup_command,
                cx,
            )
        });
    })
    .detach();
}

/// Opens a `normal` tool's (hidden) window. Closing it only hides it, so the
/// tool keeps its state (a web page, an undo history) for the next show.
fn open_tool_window(state: &Shared, id: String, cx: &mut App) -> Task<Option<ToolWindow>> {
    let (title, bounds, display_id) = {
        let s = state.borrow();
        let tool = s.tool(&id).expect("a tool's window");
        let (bounds, display_id) =
            tool_window::placement(s.windows.get(&id), s.panel(tool.place), cx);
        (tool.name.clone(), bounds, display_id)
    };
    let root = cx.new(|cx| ToolRoot::new(state.clone(), id.clone(), title.clone().into(), cx));
    if !HIDEABLE {
        return Task::ready(Some(ToolWindow {
            id,
            window: WindowSlot::default(),
            root,
            hwnd: None,
            shown_once: Cell::new(false),
        }));
    }
    let view = root.clone();
    let (closing_state, closing_id) = (state.clone(), id.clone());
    let opening = cx.open_window(
        tool_window::options(&title, bounds, display_id),
        move |window, cx| {
            window.on_window_should_close(cx, move |_, _| {
                closing_state
                    .borrow_mut()
                    .push(Command::HideTool(closing_id.clone()));
                false
            });
            view
        },
    );
    let state = state.clone();
    cx.spawn(async move |cx| {
        let window: AnyWindowHandle = match opening.await {
            Ok(window) => window.into(),
            Err(error) => {
                state
                    .borrow_mut()
                    .log(format!("{id} window not opened: {error:#}"));
                return None;
            }
        };
        cx.update(|cx| {
            let hwnd = window
                .update(cx, |_, window, _| native::native_handle(window))
                .ok()
                .flatten();
            let mut s = state.borrow_mut();
            if let Some(hwnd) = hwnd
                && s.hide_from_capture
                && !native::set_hidden_from_capture(hwnd, true)
            {
                s.log(format!("{id} window not hidden from capture"));
            }
            if let Some(tool) = s.tool_mut(&id) {
                tool.hwnd = hwnd;
                if let Some(hwnd) = hwnd
                    && tool.pinned
                {
                    win::set_topmost(hwnd, true);
                }
            }
            Some(ToolWindow {
                id,
                window: WindowSlot::new(window),
                root,
                hwnd,
                shown_once: Cell::new(false),
            })
        })
    })
}

/// Opens a (hidden) panel window and docks it.
fn open_panel(state: &Shared, place: Place, cx: &mut App) -> Task<PanelHost> {
    let root = cx.new(|cx| PanelRoot::new(state.clone(), place, cx));
    if !HIDEABLE {
        return Task::ready(PanelHost {
            window: WindowSlot::default(),
            root,
            hotkey: Arc::new(Hotkey::default()),
        });
    }
    let view = root.clone();
    let opening = cx.open_window(panel_options(cx), move |window, cx| {
        view.update(cx, |_, cx| {
            cx.observe_window_activation(window, PanelRoot::activation_changed)
                .detach()
        });
        view
    });
    let state = state.clone();
    cx.spawn(async move |cx| {
        let window: AnyWindowHandle = opening.await.expect("open Sol panel window").into();
        cx.update(|cx| {
            let hwnd = window
                .update(cx, |_, window, _| native::native_handle(window))
                .ok()
                .flatten();
            let mut s = state.borrow_mut();
            if let Some(hwnd) = hwnd {
                native::make_borderless(hwnd);
                if s.hide_from_capture && !native::set_hidden_from_capture(hwnd, true) {
                    s.log(format!("{} not hidden from capture", place.label()));
                }
            }
            let panel = s.panel_mut(place);
            panel.hwnd = hwnd;
            panel.apply_dock();
            PanelHost {
                window: WindowSlot::new(window),
                root,
                hotkey: Arc::new(Hotkey::default()),
            }
        })
    })
}

/// The rest of [`start`], once the windows are open.
#[allow(clippy::too_many_arguments)]
fn finish_start(
    state: Shared,
    tools: Rc<Vec<Tool>>,
    main: Option<AnyWindowHandle>,
    panels: [PanelHost; 4],
    tool_windows: Vec<ToolWindow>,
    startup_command: Option<String>,
    cx: &mut App,
) {
    let tray = Arc::new(Tray::default());
    // A slot for every tool, so one can be given a chord while Sol runs.
    let tool_hotkeys: Vec<(String, Arc<Hotkey>)> = state
        .borrow()
        .tools
        .iter()
        .map(|t| (t.id.clone(), Arc::new(Hotkey::default())))
        .collect();
    register_hotkeys(&state, &panels, &tool_hotkeys, tray.clone());

    let host = Rc::new(Host {
        state: state.clone(),
        tools,
        saved_state: RefCell::default(),
        panels,
        tool_windows,
        tool_hotkeys,
        main: Rc::new(RefCell::new(
            main.map_or(MainWindow::Closed, MainWindow::Open),
        )),
    });
    host.load_enabled(cx);

    for place in Place::ALL {
        spawn_hotkey_loop(
            host.clone(),
            host.panel(place).hotkey.clone(),
            Command::Toggle(place),
            cx,
        );
    }
    for (id, hotkey) in &host.tool_hotkeys {
        spawn_hotkey_loop(
            host.clone(),
            hotkey.clone(),
            Command::ToggleTool(id.clone()),
            cx,
        );
    }
    spawn_command_loop(host.clone(), cx);
    spawn_settings_loops(host.clone(), cx);
    spawn_tray_loop(host.clone(), tray, cx);
    spawn_sync(host.clone(), cx);
    spawn_fade_loop(host.clone(), cx);
    spawn_update_checks(host.clone(), cx);

    match control::serve() {
        Ok(inbox) => {
            control::spawn_loop(host.clone(), inbox, cx);
            let registered = control::register_scheme();
            let mut s = state.borrow_mut();
            match registered {
                Ok(what) => s.log(what),
                Err(error) => s.log(format!(
                    "{}:// not registered: {error}",
                    control_client::SCHEME
                )),
            }
        }
        Err(error) => state
            .borrow_mut()
            .log(format!("control pipe not served: {error}")),
    }
    if let Some(command) = startup_command {
        let reply = control::execute(&host, &command, cx);
        state.borrow_mut().log(format!(
            "startup command `{}`: ok={}",
            reply["command"], reply["ok"]
        ));
    }
}

/// Registers each place's chord (the one from settings, else the defaults in
/// order), then each tool's chord from settings. (On the win thread, which
/// also starts the tray icon.)
fn register_hotkeys(
    state: &Shared,
    panels: &[PanelHost; 4],
    tools: &[(String, Arc<Hotkey>)],
    tray: Arc<Tray>,
) {
    let parse = |setting: &str| match Chord::parse(setting) {
        Ok(chord) => (vec![chord], None),
        Err(error) => (vec![], Some(error)),
    };
    let mut parse_errors: Vec<Option<String>> = Vec::new();
    let mut slots: Vec<(Vec<Chord>, Arc<Hotkey>)> = Vec::new();
    {
        let s = state.borrow();
        for place in Place::ALL {
            let (candidates, error) = match &s.panel(place).hotkey_setting {
                Some(setting) => parse(setting),
                None => (
                    default_hotkeys(place)
                        .iter()
                        .filter_map(|c| Chord::parse(c).ok())
                        .collect(),
                    None,
                ),
            };
            slots.push((candidates, panels[place.index()].hotkey.clone()));
            parse_errors.push(error);
        }
        for (id, hotkey) in tools {
            let (candidates, error) = parse(
                s.tool(id)
                    .and_then(|t| t.hotkey_setting.as_deref())
                    .unwrap_or_default(),
            );
            slots.push((candidates, hotkey.clone()));
            parse_errors.push(error);
        }
    }
    let results = win::spawn_win_thread(slots, tray);
    let mut result = |slot: usize| match parse_errors[slot].take() {
        Some(error) => Err(error),
        None => results
            .get(slot)
            .cloned()
            .unwrap_or_else(|| Err("not registered".into())),
    };
    let mut s = state.borrow_mut();
    for (n, (id, _)) in tools.iter().enumerate() {
        let result = result(Place::ALL.len() + n);
        let Some(tool) = s.tool_mut(id) else { continue };
        let line = match result {
            Ok(chord) => {
                tool.hotkey = Some(chord.label.clone());
                format!("{id} hotkey: {}", chord.label)
            }
            Err(_) if tool.hotkey_setting.is_none() => continue,
            Err(error) => {
                tool.hotkey_error = Some(error.clone());
                format!("{id} hotkey not registered: {error}")
            }
        };
        s.log(line);
    }
    for place in Place::ALL {
        let result = result(place.index());
        let panel = s.panel_mut(place);
        match result {
            Ok(chord) => {
                panel.hotkey = Some(chord.label.clone());
                panel.hotkey_error = None;
                s.log(format!("{} hotkey: {}", place.as_str(), chord.label));
            }
            Err(error) => {
                panel.hotkey = None;
                panel.hotkey_error = Some(error.clone());
                s.log(format!("{} hotkey not registered: {error}", place.as_str()));
            }
        }
    }
}

/// Opens the main window and brings it to the front. The task ends once it is open.
fn open_main_window(
    state: &Shared,
    tools: &Rc<Vec<Tool>>,
    cx: &mut App,
) -> Task<Option<AnyWindowHandle>> {
    let state = state.clone();
    let tools = tools.clone();
    let opening = cx.open_window(main_window_options(cx), move |window, cx| {
        cx.new(|cx| main_window::MainView::new(state, &tools, window, cx))
    });
    cx.spawn(async move |cx| {
        let window: AnyWindowHandle = match opening.await {
            Ok(window) => window.into(),
            Err(error) => {
                eprintln!("sol: could not open the main window: {error:#}");
                return None;
            }
        };
        cx.update(|cx| {
            let _ = window.update(cx, |_, window, _| window.activate_window());
            cx.activate(true);
        });
        Some(window)
    })
}

impl Host {
    pub fn panel(&self, place: Place) -> &PanelHost {
        &self.panels[place.index()]
    }

    /// Flushes every panel view's pending edits, then has each tool write what
    /// changed to disk.
    fn sync_tools(&self, cx: &mut App) {
        for panel in &self.panels {
            let views: Vec<_> = panel.root.read(cx).views.values().cloned().collect();
            for view in views {
                view.sync(cx);
            }
        }
        for tw in &self.tool_windows {
            if let Some(view) = tw.root.read(cx).view.clone() {
                view.sync(cx);
            }
        }
        for tool in self.tools.iter() {
            if let Some(save) = &tool.save
                && let Err(error) = save()
            {
                self.state
                    .borrow_mut()
                    .log(format!("{} not saved: {error:#}", tool.entry.id));
            }
        }
        self.save_state(cx);
    }

    /// Writes `state.json` if what it holds changed.
    fn save_state(&self, cx: &mut App) {
        for tw in &self.tool_windows {
            if tw.shown_once.get()
                && let Some(bounds) = tw.window.update(cx, |window, _| window.window_bounds())
            {
                self.state
                    .borrow_mut()
                    .windows
                    .insert(tw.id.clone(), tool_window::window_state(bounds));
            }
        }
        {
            let mut s = self.state.borrow_mut();
            let pins: Vec<(String, bool)> =
                s.tools.iter().map(|t| (t.id.clone(), t.pinned)).collect();
            for (id, pinned) in pins {
                if let Some(window) = s.windows.get_mut(&id) {
                    window.pinned = pinned;
                }
            }
        }
        let mut file = StateFile::default();
        let s = self.state.borrow();
        for p in &s.panels {
            let faded_alpha = (p.faded_alpha != FADED_ALPHA).then_some(p.faded_alpha);
            if !p.active.is_empty() || p.pinned || faded_alpha.is_some() {
                file.panels.insert(
                    p.place,
                    PanelState {
                        active: (!p.active.is_empty()).then(|| p.active.clone()),
                        pinned: p.pinned,
                        faded_alpha,
                    },
                );
            }
        }
        for tool in self.tools.iter() {
            let id = tool.entry.id;
            file.insert_tool(
                id,
                tool.state.as_ref().map(|state| state()),
                s.windows.get(id),
            );
        }
        drop(s);
        let text = file.to_text();
        if *self.saved_state.borrow() == text {
            return;
        }
        match StateFile::write_text(&text) {
            Ok(()) => *self.saved_state.borrow_mut() = text,
            Err(error) => self
                .state
                .borrow_mut()
                .log(format!("state not saved: {error}")),
        }
    }

    /// Opens the main window, or brings it to the front (restoring it if minimized).
    fn show_main(&self, cx: &mut App) {
        let existing = match *self.main.borrow() {
            MainWindow::Open(window) => Some(window),
            // It comes to the front when it opens.
            MainWindow::Opening => return,
            MainWindow::Closed => None,
        };
        let hwnd = existing.and_then(|w| {
            w.update(cx, |_, window, _| {
                if !cfg!(windows) {
                    window.activate_window();
                }
                native::native_handle(window)
            })
            .ok()
        });
        match hwnd {
            Some(hwnd) => {
                if let Some(hwnd) = hwnd {
                    win::restore(hwnd);
                    win::bring_to_front(hwnd);
                }
            }
            // Closed (or never opened): open a new one.
            None => {
                *self.main.borrow_mut() = MainWindow::Opening;
                let opening = open_main_window(&self.state, &self.tools, cx);
                let main = self.main.clone();
                cx.spawn(async move |_| {
                    let window = opening.await;
                    *main.borrow_mut() = window.map_or(MainWindow::Closed, MainWindow::Open);
                })
                .detach();
            }
        }
    }

    /// Re-renders a panel and forces a frame: a panel shown without focus
    /// otherwise waits for its next invalidation.
    fn redraw(&self, place: Place, cx: &mut App) {
        let panel = self.panel(place);
        panel.root.update(cx, |_, cx| cx.notify());
        panel.window.update(cx, |window, _| window.refresh());
    }

    fn load_enabled(&self, cx: &mut App) {
        let enabled: Vec<String> = self
            .state
            .borrow()
            .tools
            .iter()
            .filter(|p| p.enabled)
            .map(|p| p.id.clone())
            .collect();
        for id in enabled {
            self.load(&id, cx);
        }
        self.sync_roots(cx);
    }

    /// Puts a tool's view in its panel, or leaves it to the panel's window
    /// when that opens.
    fn load(&self, id: &str, cx: &mut App) {
        let Some(info) = self.state.borrow().tool(id).cloned() else {
            return;
        };
        let Some(tool) = self.tools.iter().find(|p| p.entry.id == id) else {
            return;
        };
        if info.loaded {
            return;
        }
        let into = match info.window_type {
            WindowType::Popup => {
                let panel = self.panel(info.place);
                let root = panel.root.clone();
                panel.window.update(cx, |window, cx| {
                    let view = (tool.view)(window, cx);
                    root.update(cx, |root, cx| {
                        root.views.insert(id.to_string(), view);
                        cx.notify();
                    });
                });
                format!("the {}", info.place.label())
            }
            WindowType::Normal => {
                let Some(tw) = self.tool_window(id) else {
                    self.state.borrow_mut().log(format!("{id} has no window"));
                    return;
                };
                let root = tw.root.clone();
                tw.window.update(cx, |window, cx| {
                    let view = (tool.view)(window, cx);
                    root.update(cx, |root, cx| {
                        root.view = Some(view);
                        cx.notify();
                    });
                });
                "its own window".to_string()
            }
        };
        let mut s = self.state.borrow_mut();
        s.tool_mut(id).unwrap().loaded = true;
        s.log(format!("{id} in {into}"));
    }

    /// Takes a tool's view out of its panel, after saving what it changed.
    fn unload(&self, id: &str, cx: &mut App) {
        let Some(info) = self.state.borrow().tool(id).cloned() else {
            return;
        };
        if !info.loaded {
            return;
        }
        self.sync_tools(cx);
        match info.window_type {
            WindowType::Popup => self.panel(info.place).root.update(cx, |root, cx| {
                root.views.remove(id);
                cx.notify();
            }),
            WindowType::Normal => {
                if let Some(hwnd) = info.hwnd {
                    win::hide(hwnd);
                }
                self.close_tool_window(id, cx);
                if let Some(tw) = self.tool_window(id) {
                    tw.root.update(cx, |root, cx| {
                        root.view = None;
                        cx.notify();
                    });
                }
            }
        }
        let mut s = self.state.borrow_mut();
        s.tool_mut(id).unwrap().loaded = false;
        s.log(format!("{id} off"));
    }

    /// Keeps each panel's active tool pointing at something usable in that
    /// panel, and redraws every panel.
    fn sync_roots(&self, cx: &mut App) {
        {
            let mut s = self.state.borrow_mut();
            for place in Place::ALL {
                let active_ok = s.usable(place).any(|p| p.id == s.panel(place).active);
                if !active_ok {
                    let first = s
                        .usable(place)
                        .next()
                        .map(|p| p.id.clone())
                        .unwrap_or_default();
                    s.panel_mut(place).active = first;
                }
            }
            s.revision.bump();
        }
        for (place, panel) in Place::ALL.into_iter().zip(&self.panels) {
            let active = self.state.borrow().panel(place).active.clone();
            let views: Vec<_> = panel
                .root
                .read(cx)
                .views
                .iter()
                .map(|(id, v)| (*id == active, v.clone()))
                .collect();
            for (shown, view) in views {
                view.set_shown(shown, cx);
            }
            panel.root.update(cx, |_, cx| cx.notify());
        }
        for tw in &self.tool_windows {
            if let Some(view) = tw.root.read(cx).view.clone() {
                view.set_shown(true, cx);
            }
        }
    }

    fn handle(&self, command: Command, cx: &mut App) {
        match command {
            Command::Toggle(place) => {
                if self.refocuses(place) {
                    self.handle(Command::FocusPanel(place), cx);
                } else if self.state.borrow().panel(place).shown {
                    self.dismiss(place, cx);
                } else {
                    self.summon(place, cx);
                }
            }
            Command::Summon(place) => self.summon(place, cx),
            Command::Dismiss(place) => self.dismiss(place, cx),
            Command::SetTool(id, on) => {
                if let Some(p) = self.state.borrow_mut().tool_mut(&id) {
                    p.enabled = on;
                }
                if !on {
                    // Its panel may be up showing it.
                    let place = self.state.borrow().tool(&id).map(|p| p.place);
                    if let Some(place) = place
                        && self.state.borrow().panel(place).active == id
                    {
                        self.dismiss(place, cx);
                    }
                }
                if on {
                    self.load(&id, cx);
                } else {
                    self.unload(&id, cx);
                }
                self.sync_roots(cx);
                self.state.borrow().save_settings();
            }
            Command::SetToolPlace(id, place) => self.move_tool(&id, place, cx),
            Command::Activate(id) => {
                let place = self
                    .state
                    .borrow()
                    .tool(&id)
                    .filter(|p| p.window_type == WindowType::Popup && p.enabled && p.loaded)
                    .map(|p| p.place);
                if let Some(place) = place {
                    self.state.borrow_mut().panel_mut(place).active = id;
                    self.sync_roots(cx);
                    if self.state.borrow().panel(place).shown {
                        self.focus_active(place, cx);
                    }
                }
            }
            Command::NextTool(place, step) => {
                let next = {
                    let s = self.state.borrow();
                    let ids: Vec<&String> = s.usable(place).map(|p| &p.id).collect();
                    let at = ids
                        .iter()
                        .position(|id| **id == s.panel(place).active)
                        .unwrap_or(0) as isize;
                    let n = ids.len() as isize;
                    (n > 0).then(|| ids[(at + step).rem_euclid(n) as usize].clone())
                };
                if let Some(id) = next {
                    self.handle(Command::Activate(id), cx);
                }
            }
            Command::SetPanel(place, on) => {
                if !on {
                    self.dismiss(place, cx);
                }
                let mut s = self.state.borrow_mut();
                s.panel_mut(place).enabled = on;
                s.save_settings();
                s.log(format!(
                    "{} {}",
                    place.label(),
                    if on { "on" } else { "off" }
                ));
            }
            Command::SetSize {
                place,
                width,
                height,
            } => {
                let mut s = self.state.borrow_mut();
                let panel = s.panel_mut(place);
                panel.set_size(width, height);
                panel.apply_dock();
                let size = panel.surface_size();
                s.revision.bump();
                s.save_settings();
                drop(s);
                if !HIDEABLE {
                    let window = &self.panel(place).window;
                    window.update(cx, |window, _| window.resize(size));
                }
            }
            Command::SetMargins {
                place,
                margin_x,
                margin_y,
            } => {
                let mut s = self.state.borrow_mut();
                let panel = s.panel_mut(place);
                panel.set_margins(margin_x, margin_y);
                panel.apply_dock();
                s.revision.bump();
                s.save_settings();
                drop(s);
                // The border depends on whether the panel is flush with the edges.
                self.panel(place).root.update(cx, |_, cx| cx.notify());
            }
            Command::SetToolPinned(id, on) => {
                let hwnd = {
                    let mut s = self.state.borrow_mut();
                    let Some(tool) = s.tool_mut(&id) else { return };
                    tool.pinned = on;
                    let hwnd = tool.hwnd;
                    s.revision.bump();
                    hwnd
                };
                if let Some(hwnd) = hwnd {
                    win::set_topmost(hwnd, on);
                }
                if let Some(tw) = self.tool_window(&id) {
                    tw.root.update(cx, |_, cx| cx.notify());
                }
                self.save_state(cx);
            }
            Command::SetPanelPinned(place, on) => {
                {
                    let mut s = self.state.borrow_mut();
                    s.panel_mut(place).pinned = on;
                    s.revision.bump();
                    s.panel_signal.bump();
                }
                self.panel(place).root.update(cx, |_, cx| cx.notify());
                self.save_state(cx);
            }
            Command::SetPanelFadedAlpha(place, alpha) => {
                let alpha = alpha.max(MIN_FADED_ALPHA);
                let hwnd = {
                    let mut s = self.state.borrow_mut();
                    let p = s.panel_mut(place);
                    p.faded_alpha = alpha;
                    p.previewing = true;
                    let hwnd = p.hwnd;
                    s.revision.bump();
                    hwnd
                };
                if let Some(hwnd) = hwnd {
                    win::set_alpha(hwnd, Some(alpha));
                }
                self.panel(place).root.update(cx, |_, cx| cx.notify());
            }
            Command::EndFadePreview(place) => {
                let opaque = {
                    let mut s = self.state.borrow_mut();
                    let p = s.panel_mut(place);
                    let was = std::mem::take(&mut p.previewing);
                    (was && !p.faded).then_some(p.hwnd).flatten()
                };
                if let Some(hwnd) = opaque {
                    win::set_alpha(hwnd, None);
                }
            }
            Command::FocusPanel(place) => {
                let Some(hwnd) = self.state.borrow().panel(place).hwnd else {
                    return;
                };
                win::bring_to_front(hwnd);
                let panel = self.panel(place);
                let root = panel.root.clone();
                panel.window.update(cx, |window, cx| {
                    root.update(cx, |root, cx| root.focus_active(window, cx));
                });
            }
            Command::SetToolFocus(id, on) => {
                let mut s = self.state.borrow_mut();
                let Some(tool) = s.tool_mut(&id) else { return };
                tool.takes_focus = on;
                s.save_settings();
                s.revision.bump();
            }
            Command::SetStartAtSignIn(on) => {
                let result = startup::set_starts_at_sign_in(on);
                let mut s = self.state.borrow_mut();
                if let Err(error) = result {
                    s.log(format!("start at sign-in not changed: {error}"));
                }
                s.start_at_sign_in = startup::starts_at_sign_in();
                s.revision.bump();
            }
            Command::SetHideFromCapture(on) => {
                let mut s = self.state.borrow_mut();
                if !cfg!(windows) {
                    s.log("hiding from screen capture is up to the compositor's rules here");
                    return;
                }
                s.hide_from_capture = on;
                let windows = s
                    .panels
                    .iter()
                    .filter_map(|p| Some((p.place.label().to_string(), p.hwnd?)));
                let tool_windows = s
                    .tools
                    .iter()
                    .filter_map(|t| Some((format!("{} window", t.id), t.hwnd?)));
                let failed: Vec<String> = windows
                    .chain(tool_windows)
                    .filter(|&(_, hwnd)| !native::set_hidden_from_capture(hwnd, on))
                    .map(|(name, _)| name)
                    .collect();
                let line = if failed.is_empty() {
                    format!(
                        "Sol's windows {} screen capture",
                        if on { "hidden from" } else { "shown in" }
                    )
                } else {
                    format!("capture setting not applied to: {}", failed.join(", "))
                };
                s.log(line);
                s.save_settings();
            }
            Command::ShowTool(id) => self.show_tool(&id, cx),
            Command::HideTool(id) => self.hide_tool(&id, cx),
            Command::ToggleTool(id) => self.toggle_tool(&id, cx),
            Command::ShowMain(page) => {
                {
                    let mut s = self.state.borrow_mut();
                    s.page_request = (s.page_request.0 + 1, page.unwrap_or_default());
                    // Task Manager can change it while Sol runs.
                    s.start_at_sign_in = startup::starts_at_sign_in();
                    s.revision.bump();
                }
                self.show_main(cx);
            }
            Command::SetPanelHotkey(place, setting) => {
                let candidates = match &setting {
                    Some(chord) => Chord::parse(chord).map(|c| vec![c]),
                    None => Ok(default_hotkeys(place)
                        .iter()
                        .filter_map(|c| Chord::parse(c).ok())
                        .collect()),
                };
                let result =
                    candidates.and_then(|candidates| win::rebind(place.index(), candidates));
                let mut s = self.state.borrow_mut();
                let panel = s.panel_mut(place);
                match result {
                    Ok(chord) => {
                        panel.hotkey = chord.map(|c| c.label);
                        panel.hotkey_error = None;
                        panel.hotkey_rejected = None;
                        panel.hotkey_setting = setting;
                    }
                    Err(error) => panel.hotkey_rejected = Some(error),
                }
                s.save_settings();
                s.revision.bump();
            }
            Command::SetToolHotkey(id, setting) => {
                let Some(slot) = self.tool_hotkeys.iter().position(|(tool, _)| *tool == id) else {
                    return;
                };
                let candidates = match &setting {
                    Some(chord) => Chord::parse(chord).map(|c| vec![c]),
                    None => Ok(Vec::new()),
                };
                let result = candidates
                    .and_then(|candidates| win::rebind(Place::ALL.len() + slot, candidates));
                let mut s = self.state.borrow_mut();
                let Some(tool) = s.tool_mut(&id) else { return };
                match result {
                    Ok(chord) => {
                        tool.hotkey = chord.map(|c| c.label);
                        tool.hotkey_error = None;
                        tool.hotkey_rejected = None;
                        tool.hotkey_setting = setting;
                    }
                    Err(error) => tool.hotkey_rejected = Some(error),
                }
                s.save_settings();
                s.revision.bump();
            }
            Command::PauseHotkeys(paused) => win::pause_hotkeys(paused),
            Command::SetToolWindowType(id, window_type) => {
                let mut s = self.state.borrow_mut();
                let Some(tool) = s.tool_mut(&id) else { return };
                tool.window_type_setting = window_type;
                s.save_settings();
                s.revision.bump();
            }
            Command::OpenDataFolder => {
                if let Err(error) = win::open_folder(&data_dir()) {
                    self.state
                        .borrow_mut()
                        .log(format!("{} not opened: {error}", data_dir().display()));
                }
            }
            Command::Restart => {
                let exe = std::env::current_exe()
                    .and_then(|exe| std::process::Command::new(exe).arg(RESTART_ARG).spawn());
                if let Err(error) = exe {
                    self.state
                        .borrow_mut()
                        .log(format!("not restarted: {error}"));
                    return;
                }
                self.handle(Command::Quit, cx);
            }
            Command::CheckForUpdate => self.check_for_update(cx),
            Command::InstallUpdate => self.install_update(cx),
            Command::Quit => {
                self.sync_tools(cx);
                win::remove_tray();
                cx.quit();
            }
        }
    }

    fn check_for_update(&self, cx: &mut App) {
        {
            let mut s = self.state.borrow_mut();
            if matches!(
                s.update,
                UpdateStatus::Checking | UpdateStatus::Installing(_)
            ) {
                return;
            }
            s.update = UpdateStatus::Checking;
            s.revision.bump();
        }
        let state = self.state.clone();
        cx.spawn(async move |cx: &mut AsyncApp| {
            let checked = cx
                .background_executor()
                .spawn(async { update::check() })
                .await;
            let mut s = state.borrow_mut();
            s.update = match checked {
                Ok(Some(release)) => UpdateStatus::Available(release),
                Ok(None) => UpdateStatus::UpToDate,
                Err(error) => {
                    s.log(format!("update check failed: {error}"));
                    UpdateStatus::Failed(error)
                }
            };
            win::set_tray_update(match &s.update {
                UpdateStatus::Available(release) => Some(release.version.clone()),
                _ => None,
            });
            s.revision.bump();
        })
        .detach();
    }

    fn install_update(&self, cx: &mut App) {
        let release = {
            let mut s = self.state.borrow_mut();
            let UpdateStatus::Available(release) = &s.update else {
                return;
            };
            let release = release.clone();
            s.update = UpdateStatus::Installing(release.version.clone());
            s.revision.bump();
            release
        };
        let state = self.state.clone();
        cx.spawn(async move |cx: &mut AsyncApp| {
            let installed = cx
                .background_executor()
                .spawn({
                    let release = release.clone();
                    async move { update::install(&release) }
                })
                .await;
            let mut s = state.borrow_mut();
            match installed {
                // The installer replaces this exe, which it can't while Sol runs.
                Ok(()) => s.push(Command::Quit),
                Err(error) => {
                    s.log(format!("update to {} failed: {error}", release.version));
                    s.update = UpdateStatus::Failed(error);
                    win::set_tray_update(None);
                    s.revision.bump();
                }
            }
        })
        .detach();
    }

    /// Moves a tool to another panel: unloads it from its window and loads
    /// it in the new one. Refused (logged) for a place the tool doesn't allow.
    fn move_tool(&self, id: &str, place: Place, cx: &mut App) {
        let Some(info) = self.state.borrow().tool(id).cloned() else {
            return;
        };
        if info.place == place {
            return;
        }
        if !info.places.contains(&place) {
            self.state
                .borrow_mut()
                .log(format!("{id} can't be placed in the {}", place.label()));
            return;
        }
        if info.window_type == WindowType::Normal {
            let mut s = self.state.borrow_mut();
            s.tool_mut(id).unwrap().place = place;
            s.save_settings();
            s.revision.bump();
            return;
        }
        self.unload(id, cx);
        {
            let mut s = self.state.borrow_mut();
            s.tool_mut(id).unwrap().place = place;
            s.save_settings();
        }
        if info.enabled {
            self.load(id, cx);
        }
        self.sync_roots(cx);
        for p in Place::ALL {
            if self.state.borrow().panel(p).shown {
                self.focus_active(p, cx);
            }
        }
    }

    fn tool_window(&self, id: &str) -> Option<&ToolWindow> {
        self.tool_windows.iter().find(|tw| tw.id == id)
    }

    fn show_tool(&self, id: &str, cx: &mut App) {
        let Some(info) = self.state.borrow().tool(id).cloned() else {
            return;
        };
        if !(info.enabled && info.loaded) {
            self.state.borrow_mut().log(format!("{id} is off"));
            return;
        }
        match info.window_type {
            WindowType::Popup => {
                self.handle(Command::Activate(id.to_string()), cx);
                self.summon(info.place, cx);
            }
            WindowType::Normal => self.show_tool_window(id, info.takes_focus, cx),
        }
    }

    fn hide_tool(&self, id: &str, cx: &mut App) {
        let Some(info) = self.state.borrow().tool(id).cloned() else {
            return;
        };
        match info.window_type {
            WindowType::Popup => {
                let showing = {
                    let s = self.state.borrow();
                    let panel = s.panel(info.place);
                    panel.shown && panel.active == id
                };
                if showing {
                    self.dismiss(info.place, cx);
                }
            }
            WindowType::Normal => {
                if let Some(hwnd) = info.hwnd {
                    win::hide(hwnd);
                }
                self.sync_tools(cx);
                self.close_tool_window(id, cx);
                self.state.borrow().revision.bump();
            }
        }
    }

    /// A pinned panel that lost the focus comes back to it on its hotkey,
    /// instead of hiding, when its active tool takes the keyboard.
    fn refocuses(&self, place: Place) -> bool {
        let s = self.state.borrow();
        let p = s.panel(place);
        p.shown && p.pinned && p.hwnd != win::foreground() && s.active_takes_focus(place)
    }

    fn toggle_tool(&self, id: &str, cx: &mut App) {
        let Some(info) = self.state.borrow().tool(id).cloned() else {
            return;
        };
        let showing = match info.window_type {
            WindowType::Popup => {
                let refocuses = self.refocuses(info.place);
                let s = self.state.borrow();
                let panel = s.panel(info.place);
                if panel.shown && panel.active == id && refocuses {
                    drop(s);
                    self.handle(Command::FocusPanel(info.place), cx);
                    return;
                }
                panel.shown && panel.active == id
            }
            // A window that took focus and lost it comes back to the front instead.
            WindowType::Normal if !HIDEABLE => self.tool_window(id).is_some_and(|tw| {
                let active = tw.window.update(cx, |window, _| window.is_window_active());
                active.is_some_and(|active| active || !info.takes_focus)
            }),
            WindowType::Normal => info.hwnd.is_some_and(|hwnd| {
                win::is_visible(hwnd)
                    && !win::is_minimized(hwnd)
                    && (!info.takes_focus || win::foreground() == Some(hwnd))
            }),
        };
        if showing {
            self.hide_tool(id, cx);
        } else {
            self.show_tool(id, cx);
        }
    }

    /// Shows a `normal` tool's window, the first time as it was when Sol last
    /// saved it (maximized, fullscreen).
    fn show_tool_window(&self, id: &str, activate: bool, cx: &mut App) {
        let Some(tw) = self.tool_window(id) else {
            return;
        };
        if !HIDEABLE {
            self.open_shown_tool_window(tw, cx);
            return;
        }
        let Some(hwnd) = tw.hwnd else { return };
        let first = !tw.shown_once.replace(true);
        let mode = if first {
            self.state.borrow().windows.get(id).map(|w| w.mode)
        } else {
            None
        };
        win::show_window(hwnd, activate, mode == Some(WindowMode::Maximized));
        let root = tw.root.clone();
        tw.window.update(cx, |window, cx| {
            if mode == Some(WindowMode::Fullscreen) {
                window.toggle_fullscreen();
            }
            if activate {
                root.update(cx, |root, cx| root.focus_tool(window, cx));
            }
            // Shown without focus, it would wait for its next invalidation to paint.
            window.refresh();
        });
        self.state.borrow().revision.bump();
    }

    /// Shows a panel over the current app.
    fn summon(&self, place: Place, cx: &mut App) {
        let (hwnd, others, takes_focus) = {
            let s = self.state.borrow();
            let p = s.panel(place);
            if p.shown {
                return;
            }
            if !p.enabled {
                drop(s);
                self.state
                    .borrow_mut()
                    .log(format!("{} is off", place.label()));
                return;
            }
            let hwnd = p.hwnd;
            if s.usable(place).next().is_none() {
                drop(s);
                self.state
                    .borrow_mut()
                    .log(format!("no tool in the {}", place.label()));
                return;
            }
            let others: Vec<Panel> = s
                .panels
                .iter()
                .filter(|o| o.place != place && o.shown)
                .cloned()
                .collect();
            (hwnd, others, s.active_takes_focus(place))
        };
        self.sync_tools(cx);
        if !HIDEABLE {
            self.open_shown_panel(place, cx);
            return;
        }
        let Some(hwnd) = hwnd else { return };
        let previous = match win::foreground() {
            Some(fg) if fg == hwnd => None,
            Some(fg) => {
                // Summoned over another panel: remember what *it* was summoned
                // over, in case it is gone when this one is dismissed.
                let fallback = others
                    .into_iter()
                    .find(|o| o.hwnd == Some(fg))
                    .and_then(|o| o.previous)
                    .map(Box::new);
                Some(Previous { hwnd: fg, fallback })
            }
            None => None,
        };
        {
            let mut s = self.state.borrow_mut();
            let p = s.panel_mut(place);
            p.shown = true;
            p.previous = previous;
            p.armed = false;
            p.apply_dock();
            s.revision.bump();
            s.panel_signal.bump();
        }
        win::show(hwnd, takes_focus);
        self.focus_active(place, cx);
        self.redraw(place, cx);
    }

    /// Fades the panels that are pinned, shown and not focused, and brings back
    /// the others; returns whether any is faded.
    fn update_fades(&self, cx: &mut App) -> bool {
        let foreground = win::foreground();
        let mut any = false;
        for place in Place::ALL {
            let (hwnd, fade, faded, alpha) = {
                let s = self.state.borrow();
                let p = s.panel(place);
                let Some(hwnd) = p.hwnd else { continue };
                (
                    hwnd,
                    p.shown && p.pinned && foreground != Some(hwnd),
                    p.faded,
                    p.faded_alpha,
                )
            };
            if fade != faded {
                win::set_alpha(hwnd, fade.then_some(alpha));
                self.state.borrow_mut().panel_mut(place).faded = fade;
            }
            if fade {
                any = true;
                let button = self.panel(place).root.read(cx).focus_button.get();
                win::set_click_through(hwnd, !pointer_over(hwnd, button));
            }
        }
        any
    }

    /// Gives a panel's active tool the keyboard (what its view names), if it takes it.
    pub fn focus_active(&self, place: Place, cx: &mut App) {
        if !self.state.borrow().active_takes_focus(place) {
            return;
        }
        let panel = self.panel(place);
        let root = panel.root.clone();
        panel.window.update(cx, |window, cx| {
            root.update(cx, |root, cx| root.focus_active(window, cx));
        });
    }

    /// Opens a panel's window, with its tools' views, where windows can't be
    /// hidden.
    fn open_shown_panel(&self, place: Place, cx: &mut App) {
        let options = {
            let mut s = self.state.borrow_mut();
            let p = s.panel_mut(place);
            p.shown = true;
            p.armed = false;
            let options = shown_panel_options(p, cx);
            s.revision.bump();
            s.panel_signal.bump();
            options
        };
        let panel = self.panel(place);
        let (state, tools, root) = (self.state.clone(), self.tools.clone(), panel.root.clone());
        let opening = panel.window.open(options, cx, move |window, cx| {
            let (ids, active, takes_focus) = {
                let s = state.borrow();
                let ids: Vec<String> = s.usable(place).map(|t| t.id.clone()).collect();
                (
                    ids,
                    s.panel(place).active.clone(),
                    s.active_takes_focus(place),
                )
            };
            let views: Vec<_> = tools
                .iter()
                .filter(|tool| ids.iter().any(|id| id == tool.entry.id))
                .map(|tool| (tool.entry.id.to_string(), (tool.view)(window, cx)))
                .collect();
            for (id, view) in &views {
                view.set_shown(*id == active, cx);
            }
            root.update(cx, |root, cx| {
                root.views.extend(views);
                cx.observe_window_activation(window, PanelRoot::activation_changed)
                    .detach();
                if takes_focus {
                    root.focus_active(window, cx);
                }
            });
            // The compositor may close it too, when its screen goes away.
            let closed = state.clone();
            window.on_window_should_close(cx, move |_, _| {
                closed.borrow_mut().push(Command::Dismiss(place));
                false
            });
            root
        });
        let state = self.state.clone();
        cx.spawn(async move |_| {
            if let Err(error) = opening.await {
                let mut s = state.borrow_mut();
                s.panel_mut(place).shown = false;
                s.log(format!("{} not opened: {error:#}", place.label()));
                s.revision.bump();
            }
        })
        .detach();
    }

    /// Opens a `normal` tool's window, with its view, where windows can't be
    /// hidden; or brings the one that is open to the front.
    fn open_shown_tool_window(&self, tw: &ToolWindow, cx: &mut App) {
        let raised = tw.window.update(cx, |window, _| window.activate_window());
        if raised.is_some() {
            return;
        }
        tw.shown_once.set(true);
        let id = tw.id.clone();
        let options = {
            let s = self.state.borrow();
            let Some(tool) = s.tool(&id) else { return };
            let saved = s.windows.get(&id);
            let (bounds, display_id) = tool_window::placement(saved, s.panel(tool.place), cx);
            WindowOptions {
                window_bounds: Some(match saved.map(|w| w.mode) {
                    Some(WindowMode::Maximized) => WindowBounds::Maximized(bounds),
                    Some(WindowMode::Fullscreen) => WindowBounds::Fullscreen(bounds),
                    Some(WindowMode::Windowed) | None => WindowBounds::Windowed(bounds),
                }),
                focus: true,
                show: true,
                ..tool_window::options(&tool.name, bounds, display_id)
            }
        };
        let (state, tools, root) = (self.state.clone(), self.tools.clone(), tw.root.clone());
        let tool_id = id.clone();
        let opening = tw.window.open(options, cx, move |window, cx| {
            let view = tools
                .iter()
                .find(|tool| tool.entry.id == tool_id)
                .map(|tool| (tool.view)(window, cx));
            root.update(cx, |root, cx| {
                root.view = view;
                root.focus_tool(window, cx);
            });
            window.on_window_should_close(cx, move |_, _| {
                state.borrow_mut().push(Command::HideTool(tool_id.clone()));
                false
            });
            root
        });
        let state = self.state.clone();
        cx.spawn(async move |_| {
            let result = opening.await;
            let mut s = state.borrow_mut();
            if let Err(error) = result {
                s.log(format!("{id} window not opened: {error:#}"));
            }
            s.revision.bump();
        })
        .detach();
    }

    /// Closes a `normal` tool's window where it can't be hidden.
    fn close_tool_window(&self, id: &str, cx: &mut App) {
        if HIDEABLE {
            return;
        }
        if let Some(tw) = self.tool_window(id) {
            tw.window.close(cx);
            tw.root.update(cx, |root, _| root.view = None);
        }
    }

    /// Closes a panel's window where it can't be hidden. The compositor picks
    /// what gets the keyboard next.
    fn close_shown_panel(&self, place: Place, cx: &mut App) {
        {
            let mut s = self.state.borrow_mut();
            let p = s.panel_mut(place);
            if !p.shown {
                return;
            }
            p.shown = false;
            p.armed = false;
            s.revision.bump();
        }
        // Edits first: they are lost with the views.
        self.sync_tools(cx);
        let panel = self.panel(place);
        panel.window.close(cx);
        panel.root.update(cx, |root, _| root.views.clear());
    }

    /// Hides a panel. If it has the keyboard, gives it back to what it was summoned over (another
    /// panel if that is still up, else the app) *before* hiding, so Windows
    /// never picks some other window to activate in between.
    fn dismiss(&self, place: Place, cx: &mut App) {
        if !HIDEABLE {
            self.close_shown_panel(place, cx);
            return;
        }
        let (hwnd, previous) = {
            let mut s = self.state.borrow_mut();
            let p = s.panel_mut(place);
            if !p.shown {
                return;
            }
            let Some(hwnd) = p.hwnd else { return };
            (hwnd, p.previous.take())
        };
        let had_focus = win::foreground() == Some(hwnd);
        let target = {
            let s = self.state.borrow();
            let hidden_panel = |h| s.panels.iter().any(|o| o.hwnd == Some(h) && !o.shown);
            let mut target = previous;
            while let Some(p) = target.take() {
                if hidden_panel(p.hwnd) {
                    target = p.fallback.map(|b| *b);
                } else {
                    target = Some(p);
                    break;
                }
            }
            target
        };
        let can_take = |p: &Previous| {
            win::is_window(p.hwnd) && win::is_visible(p.hwnd) && !win::is_minimized(p.hwnd)
        };
        if let Some(p) = target.filter(|p| had_focus && can_take(p)) {
            win::bring_to_front(p.hwnd);
        }
        {
            let mut s = self.state.borrow_mut();
            let p = s.panel_mut(place);
            p.shown = false;
            p.armed = false;
            s.revision.bump();
        }
        win::hide(hwnd);
        self.sync_tools(cx);
    }
}

fn spawn_hotkey_loop(host: Rc<Host>, hotkey: Arc<Hotkey>, command: Command, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut seen = hotkey.signal.get();
        loop {
            seen = hotkey.signal.changed(seen).await;
            let presses = hotkey.pending.swap(0, Ordering::AcqRel);
            for _ in 0..presses {
                cx.update(|cx| host.handle(command.clone(), cx));
            }
        }
    })
    .detach();
}

/// Writes `settings.json` when a tool's own settings change.
fn spawn_settings_loops(host: Rc<Host>, cx: &mut App) {
    for (index, tool) in host.tools.iter().enumerate() {
        let Some(settings) = &tool.settings else {
            continue;
        };
        let changed = settings.changed.clone();
        let host = host.clone();
        cx.spawn(async move |_| {
            let mut seen = changed.get();
            loop {
                seen = changed.changed(seen).await;
                let tool = &host.tools[index];
                let Some(settings) = &tool.settings else {
                    break;
                };
                let mut s = host.state.borrow_mut();
                s.own_settings
                    .insert(tool.entry.id.to_string(), (settings.values)());
                s.save_settings();
            }
        })
        .detach();
    }
}

/// Runs what was picked from the tray icon.
fn spawn_tray_loop(host: Rc<Host>, tray: Arc<Tray>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut seen = tray.signal.get();
        loop {
            seen = tray.signal.changed(seen).await;
            let actions: Vec<TrayAction> = tray.actions.lock().unwrap().drain(..).collect();
            for action in actions {
                let command = match action {
                    TrayAction::Open => Command::ShowMain(None),
                    TrayAction::Settings => Command::ShowMain(Some("settings".into())),
                    TrayAction::Update => Command::InstallUpdate,
                    TrayAction::Quit => Command::Quit,
                };
                cx.update(|cx| host.handle(command, cx));
            }
        }
    })
    .detach();
}

/// A faded panel's opacity until its slider moves, out of 255 (50%).
const FADED_ALPHA: u8 = 128;
/// The least a faded panel's opacity goes down to (20%), so that it never
/// disappears with only its focus button to bring it back.
pub const MIN_FADED_ALPHA: u8 = 51;

/// Whether the pointer is over `bounds`, logical px in `hwnd`'s client area,
/// which for a borderless panel is the whole window.
fn pointer_over(hwnd: NativeHandle, bounds: Option<Bounds<gpui_kit::Pixels>>) -> bool {
    let (Some(bounds), Some((x, y)), Some(r), Some((_, scale))) = (
        bounds,
        win::cursor_pos(),
        win::rect(hwnd),
        win::work_area(hwnd),
    ) else {
        return false;
    };
    let at = point(
        px((x - r.left) as f32 / scale),
        px((y - r.top) as f32 / scale),
    );
    bounds.contains(&at)
}

/// Runs queued commands on the main thread (views queue them while they
/// render or handle a click, when the host can't be updated).
fn spawn_command_loop(host: Rc<Host>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let signal = host.state.borrow().command_signal.clone();
        let mut seen = 0;
        loop {
            loop {
                let next = host.state.borrow_mut().commands.pop_front();
                let Some(command) = next else { break };
                cx.update(|cx| host.handle(command, cx));
            }
            seen = signal.changed(seen).await;
        }
    })
    .detach();
}

/// While a panel is faded, follows the pointer so that only the panel's focus
/// button takes clicks: Windows hit-tests a window as a whole, so the window
/// is click-through except while the pointer is over the button.
fn spawn_fade_loop(host: Rc<Host>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let signal = host.state.borrow().panel_signal.clone();
        let mut seen = signal.get();
        loop {
            if cx.update(|cx| host.update_fades(cx)) {
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
            } else {
                seen = signal.changed(seen).await;
            }
        }
    })
    .detach();
}

/// Release builds look for a newer release soon after starting, then every
/// few hours; debug builds only when asked, since they are rarely behind one,
/// and never off Windows, which releases have no installer for.
fn spawn_update_checks(host: Rc<Host>, cx: &mut App) {
    if cfg!(debug_assertions) || !cfg!(windows) {
        return;
    }
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut wait = Duration::from_secs(30);
        loop {
            cx.background_executor().timer(wait).await;
            wait = Duration::from_secs(6 * 60 * 60);
            let found = matches!(
                host.state.borrow().update,
                UpdateStatus::Available(_) | UpdateStatus::Installing(_)
            );
            if !found {
                cx.update(|cx| host.handle(Command::CheckForUpdate, cx));
            }
        }
    })
    .detach();
}

/// Flushes tool views' edits and has tools write what changed to disk.
fn spawn_sync(host: Rc<Host>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            cx.update(|cx| host.sync_tools(cx));
        }
    })
    .detach();
}
