//! The Sol host: three panel windows, their hotkeys, plugin loading, and
//! summon / dismiss with focus returned to the app underneath.
//!
//! Places (PRD H3): a full-height **left sidebar** that never hides — dismissing
//! collapses it to a narrow strip of plugin icons — and two **center bars**,
//! top and bottom, that show and hide.
//!
//! - `panel.rs`: a panel window's root view (header, strip, resize handles).
//! - `scratchpad.rs`: the Rust scratchpad plugin.
//! - `module.rs`: the `sol` JS module for plugins.
//! - `control.rs`, `control_client.rs`: `sol://` URLs and the control pipe.
//! - this file: state, settings, the command queue, summon / dismiss.

mod control;
pub mod control_client;
mod module;
mod panel;
mod scratchpad;

use std::{
    cell::RefCell,
    collections::VecDeque,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use gpui_shell::{
    ShellRoot, ShellRuntime,
    gpui::{
        AnyView, AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Entity, WindowBackgroundAppearance,
        WindowBounds, WindowKind, WindowOptions, px, size,
    },
    plugin::PluginManager,
};
use serde_json::{Value, json};

use crate::{
    native::{self, NativeHandle},
    pomodoro,
    revision::Revision,
    win::{self, Chord, Hotkey},
};
pub use control::unregister_scheme;
use panel::PanelRoot;
use scratchpad::Scratchpad;

/// Default sizes, logical px.
pub const SIDE_WIDTH: f32 = 380.;
pub const STRIP_WIDTH: f32 = 40.;
pub const CENTER_WIDTH: f32 = 420.;
pub const CENTER_HEIGHT: f32 = 220.;
pub const MIN_WIDTH: f32 = 240.;
pub const MAX_WIDTH: f32 = 1600.;
pub const MIN_HEIGHT: f32 = 120.;
pub const MAX_HEIGHT: f32 = 1000.;
pub const MAX_MARGIN: f32 = 400.;

/// The Rust scratchpad's plugin id.
pub const SCRATCHPAD: &str = "scratchpad";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Left,
    Top,
    Bottom,
}

impl Place {
    pub const ALL: [Place; 3] = [Place::Left, Place::Top, Place::Bottom];

    pub fn index(self) -> usize {
        self as usize
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Place::Left => "left",
            Place::Top => "top",
            Place::Bottom => "bottom",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Place::Left => "left sidebar",
            Place::Top => "center top",
            Place::Bottom => "center bottom",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "left" => Some(Place::Left),
            "top" => Some(Place::Top),
            "bottom" => Some(Place::Bottom),
            _ => None,
        }
    }
    /// The left sidebar: full height, sized by width only, collapses to a strip.
    pub fn is_side(self) -> bool {
        self == Place::Left
    }
    /// Tried in order when settings name no hotkey. `Ctrl+Alt+Space` and
    /// `Ctrl+Alt+K` were taken on the owner's machine during the spike.
    fn default_hotkeys(self) -> &'static [&'static str] {
        match self {
            Place::Left => &["Ctrl+Alt+H", "Ctrl+Alt+Y"],
            Place::Top => &["Ctrl+Alt+U", "Ctrl+Alt+K"],
            Place::Bottom => &["Ctrl+Alt+M", "Ctrl+Alt+N"],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Rust,
    Js,
}

#[derive(Clone, Debug)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    /// Shown in the collapsed strip. One or two characters.
    pub icon: String,
    pub source: Source,
    /// The panel it shows in.
    pub place: Place,
    /// Where it may be placed: `sol.json` next to a JS plugin's manifest, or
    /// built in for Rust plugins. Everywhere when undeclared.
    pub places: Vec<Place>,
    /// Whether the panel takes keyboard focus when this plugin is active.
    pub needs_focus: bool,
    pub enabled: bool,
    pub loaded: bool,
    pub error: Option<String>,
}

/// `sol.json` next to a JS plugin's `gpui-shell.json` (whose schema rejects
/// unknown fields, so Sol's own metadata can't go in it).
fn declared(id: &str) -> Value {
    std::fs::read_to_string(plugins_dir().join(id).join("sol.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

fn declared_places(meta: &Value) -> Option<Vec<Place>> {
    let places: Vec<Place> =
        meta["places"].as_array()?.iter().filter_map(|p| p.as_str().and_then(Place::parse)).collect();
    (!places.is_empty()).then_some(places)
}

fn default_icon(name: &str) -> String {
    name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into())
}

/// What a panel was summoned over: an app, or another panel.
#[derive(Clone, Debug)]
pub struct Previous {
    pub hwnd: NativeHandle,
    /// Whether the panel took the foreground from it (false for no-focus plugins).
    pub took_focus: bool,
    /// When `hwnd` is another panel: what that one was summoned over, used if
    /// that panel is hidden by the time this one is dismissed.
    pub fallback: Option<Box<Previous>>,
}

/// One panel's settings and live state.
#[derive(Clone, Debug)]
pub struct Panel {
    pub place: Place,
    /// Off: the hotkey is ignored and the panel (and the strip) stay hidden.
    pub enabled: bool,
    /// Sidebar: from the left edge. Center bars are centered, so unused.
    pub margin_x: f32,
    /// Sidebar: from the top and bottom of the work area. Center bars: from their edge.
    pub margin_y: f32,
    /// Logical px. Dragged from the panel's inner edge; for the sidebar, the expanded width.
    pub width: f32,
    /// Center bars only (the sidebar is full height).
    pub height: f32,
    pub active: String,
    /// Center bars: visible. Sidebar: expanded (collapsed = the strip).
    pub shown: bool,
    /// The sidebar's strip, hidden while a fullscreen app is in front.
    pub strip_hidden: bool,
    pub hwnd: Option<NativeHandle>,
    pub previous: Option<Previous>,
    /// The chord from settings, if any (otherwise `Place::default_hotkeys`).
    pub hotkey_setting: Option<String>,
    /// The chord actually registered.
    pub hotkey: Option<String>,
    /// Why no chord is registered; shown in the panel and the strip.
    pub hotkey_error: Option<String>,
}

impl Panel {
    fn new(place: Place) -> Self {
        Self {
            place,
            enabled: true,
            margin_x: 0.,
            margin_y: 0.,
            width: if place.is_side() { SIDE_WIDTH } else { CENTER_WIDTH },
            height: CENTER_HEIGHT,
            active: String::new(),
            shown: false,
            strip_hidden: false,
            hwnd: None,
            previous: None,
            hotkey_setting: None,
            hotkey: None,
            hotkey_error: None,
        }
    }

    /// The left sidebar while collapsed.
    pub fn is_strip(&self) -> bool {
        self.place.is_side() && !self.shown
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
            Place::Left => {
                let width = if self.shown { self.width } else { STRIP_WIDTH };
                let w = px(width).min(aw - mx);
                let h = (ah - 2 * my).max(px(MIN_HEIGHT));
                let left = a.left + mx;
                win::Rect { left, top: a.top + my, right: left + w, bottom: a.top + my + h }
            }
            Place::Top | Place::Bottom => {
                let w = px(self.width).min(aw);
                let h = px(self.height).min(ah - my);
                let top = if self.place == Place::Top { a.top + my } else { a.bottom - my - h };
                let left = a.left + (aw - w) / 2;
                win::Rect { left, top, right: left + w, bottom: top + h }
            }
        }
    }

    /// Touching the screen edge it sits on, so it only needs a border on the
    /// sides facing the desktop.
    pub fn flush(&self) -> bool {
        if self.place.is_side() { self.margin_x == 0. && self.margin_y == 0. } else { self.margin_y == 0. }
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
        })
    }
}

#[derive(Clone, Debug)]
pub enum Command {
    Toggle(Place),
    Summon(Place),
    Dismiss(Place),
    SetPlugin(String, bool),
    /// Moves a plugin to another panel (unload, then load in that window).
    SetPluginPlace(String, Place),
    Activate(String),
    NextPlugin(Place, isize),
    SetPanel(Place, bool),
    /// Logical px (`height` is ignored for the sidebar). Sent when a resize drag ends.
    SetSize {
        place: Place,
        width: f32,
        height: f32,
    },
    Quit,
}

pub struct SolState {
    pub plugins: Vec<PluginInfo>,
    pub panels: [Panel; 3],
    pub log: VecDeque<String>,
    commands: VecDeque<Command>,
    /// Bumped on any change a view shows.
    pub revision: Arc<Revision>,
    /// Bumped when a command is queued.
    command_signal: Arc<Revision>,
}

pub type Shared = Rc<RefCell<SolState>>;

/// `%APPDATA%\sol` (settings, the scratchpad, plugin data).
pub fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("sol")
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

/// `plugins/` next to the exe when packaged, else the crate's (development).
fn plugins_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("plugins")))
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("plugins"))
}

impl SolState {
    pub fn new() -> Shared {
        let pomodoro = declared("pomodoro");
        let mut state = Self {
            plugins: vec![
                PluginInfo {
                    id: SCRATCHPAD.into(),
                    name: "Scratchpad".into(),
                    icon: "S".into(),
                    source: Source::Rust,
                    place: Place::Left,
                    // A note wants the full height.
                    places: vec![Place::Left],
                    needs_focus: true,
                    enabled: true,
                    loaded: false,
                    error: None,
                },
                PluginInfo {
                    id: "pomodoro".into(),
                    name: "Pomodoro".into(),
                    icon: pomodoro["icon"].as_str().map_or_else(|| "P".into(), str::to_string),
                    source: Source::Js,
                    place: Place::Top,
                    places: declared_places(&pomodoro).unwrap_or_else(|| Place::ALL.to_vec()),
                    needs_focus: false,
                    enabled: true,
                    loaded: false,
                    error: None,
                },
            ],
            panels: Place::ALL.map(Panel::new),
            log: VecDeque::new(),
            commands: VecDeque::new(),
            revision: Arc::default(),
            command_signal: Arc::default(),
        };
        state.load_settings();
        Rc::new(RefCell::new(state))
    }

    /// Panels, hotkeys and plugin places from `%APPDATA%\sol\settings.json` (PRD H9).
    fn load_settings(&mut self) {
        let Some(saved) =
            std::fs::read_to_string(settings_path()).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok())
        else {
            return;
        };
        for panel in &mut self.panels {
            let v = &saved["panels"][panel.place.as_str()];
            panel.enabled = v["enabled"].as_bool().unwrap_or(true);
            panel.margin_x = (v["margin_x"].as_f64().unwrap_or(0.) as f32).clamp(0., MAX_MARGIN);
            panel.margin_y = (v["margin_y"].as_f64().unwrap_or(0.) as f32).clamp(0., MAX_MARGIN);
            if let Some(w) = v["width"].as_f64() {
                panel.width = (w as f32).clamp(MIN_WIDTH, MAX_WIDTH);
            }
            if let Some(h) = v["height"].as_f64() {
                panel.height = (h as f32).clamp(MIN_HEIGHT, MAX_HEIGHT);
            }
            panel.hotkey_setting = v["hotkey"].as_str().map(str::to_string);
            if let Some(active) = v["active"].as_str() {
                panel.active = active.into();
            }
        }
        for p in &mut self.plugins {
            if let Some(place) = saved["plugin_places"][&p.id].as_str().and_then(Place::parse) {
                p.place = place;
            }
            if let Some(on) = saved["plugins_enabled"][&p.id].as_bool() {
                p.enabled = on;
            }
        }
    }

    fn save_settings(&self) {
        let panels: serde_json::Map<String, Value> = self
            .panels
            .iter()
            .map(|p| {
                let mut v = json!({
                    "enabled": p.enabled,
                    "margin_x": p.margin_x,
                    "margin_y": p.margin_y,
                    "width": p.width,
                    "height": p.height,
                    "active": p.active,
                });
                if let Some(hotkey) = &p.hotkey_setting {
                    v["hotkey"] = json!(hotkey);
                }
                (p.place.as_str().to_string(), v)
            })
            .collect();
        let places: serde_json::Map<String, Value> =
            self.plugins.iter().map(|p| (p.id.clone(), json!(p.place.as_str()))).collect();
        let enabled: serde_json::Map<String, Value> =
            self.plugins.iter().map(|p| (p.id.clone(), json!(p.enabled))).collect();
        let value = json!({ "panels": panels, "plugin_places": places, "plugins_enabled": enabled });
        let path = settings_path();
        let _ = std::fs::create_dir_all(data_dir());
        if let Err(error) = std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()) {
            eprintln!("sol: could not write {}: {error}", path.display());
        }
    }

    /// A plugin whose saved place it no longer allows goes to its first allowed one.
    fn fix_places(&mut self) {
        for p in &mut self.plugins {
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

    pub fn plugin(&self, id: &str) -> Option<&PluginInfo> {
        self.plugins.iter().find(|p| p.id == id)
    }

    fn plugin_mut(&mut self, id: &str) -> Option<&mut PluginInfo> {
        self.plugins.iter_mut().find(|p| p.id == id)
    }

    /// Enabled and loaded plugins in a place, in list order.
    pub fn usable(&self, place: Place) -> impl Iterator<Item = &PluginInfo> {
        self.plugins.iter().filter(move |p| p.place == place && p.enabled && p.loaded)
    }

    pub fn active_needs_focus(&self, place: Place) -> bool {
        self.plugin(&self.panel(place).active).is_none_or(|p| p.needs_focus)
    }

    /// What the control pipe and `sol.state()` return.
    pub fn snapshot(&self) -> Value {
        json!({
            "revision": self.revision.get() as f64,
            "panels": self.panels.iter().map(Panel::snapshot).collect::<Vec<_>>(),
            "plugins": self.plugins.iter().map(|p| json!({
                "id": p.id,
                "name": p.name,
                "source": if p.source == Source::Rust { "rust" } else { "js" },
                "place": p.place.as_str(),
                "places": p.places.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
                "needs_focus": p.needs_focus,
                "enabled": p.enabled,
                "loaded": p.loaded,
                "error": p.error,
            })).collect::<Vec<_>>(),
        })
    }
}

/// One panel window.
pub struct PanelHost {
    pub window: AnyWindowHandle,
    pub root: Entity<PanelRoot>,
    hotkey: Arc<Hotkey>,
}

/// Everything the main-thread loops need.
pub struct Host {
    pub state: Shared,
    runtime: Rc<ShellRuntime>,
    manager: RefCell<PluginManager>,
    pub panels: [PanelHost; 3],
}

fn panel_options(cx: &App) -> WindowOptions {
    // Placed for real (`Panel::apply_dock`) right after the window exists.
    let bounds = Bounds::centered(None, size(px(SIDE_WIDTH), px(720.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        kind: WindowKind::PopUp,
        focus: false,
        show: false,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Opaque,
        ..Default::default()
    }
}

/// Opens the (hidden) panel windows, shows the sidebar's strip, loads the
/// enabled plugins, registers the hotkeys, serves the control pipe and starts
/// the loops. `startup_command` is a `sol://` URL Sol was launched with.
pub fn start(
    state: Shared,
    runtime: Rc<ShellRuntime>,
    timer: &pomodoro::Shared,
    startup_command: Option<String>,
    cx: &mut App,
) {
    let manager = PluginManager::new(vec![plugins_dir()])
        .with_data_home(data_dir().join("plugin-data"))
        .with_host_module(pomodoro::module(timer))
        .and_then(|m| m.with_host_module(module::sol_module(&state)))
        .expect("plugin host modules");

    let panels = Place::ALL.map(|place| {
        let root_state = state.clone();
        let mut root_slot = None;
        let window: AnyWindowHandle = cx
            .open_window(panel_options(cx), |window, cx| {
                let root = cx.new(|cx| PanelRoot::new(root_state, place, cx));
                root_slot = Some(root.clone());
                cx.new(|cx| ShellRoot::new(root.into(), window, cx))
            })
            .expect("open Sol panel window")
            .into();
        let hwnd = window.update(cx, |_, window, _| native::native_handle(window)).ok().flatten();
        if let Some(hwnd) = hwnd {
            native::make_borderless(hwnd);
        }
        let mut s = state.borrow_mut();
        let panel = s.panel_mut(place);
        panel.hwnd = hwnd;
        panel.apply_dock();
        PanelHost { window, root: root_slot.expect("panel root"), hotkey: Arc::new(Hotkey::default()) }
    });

    register_hotkeys(&state, &panels);

    let host = Rc::new(Host { state: state.clone(), runtime, manager: RefCell::new(manager), panels });
    host.discover_and_load(cx);
    host.show_strip(cx);

    for place in Place::ALL {
        spawn_hotkey_loop(host.clone(), place, cx);
    }
    spawn_command_loop(host.clone(), cx);
    spawn_fullscreen_watch(host.clone(), cx);
    spawn_autosave(host.clone(), cx);

    match control::serve() {
        Ok(inbox) => {
            control::spawn_loop(host.clone(), inbox, cx);
            let registered = control::register_scheme();
            let mut s = state.borrow_mut();
            match registered {
                Ok(what) => s.log(what),
                Err(error) => s.log(format!("{}:// not registered: {error}", control_client::SCHEME)),
            }
        }
        Err(error) => state.borrow_mut().log(format!("control pipe not served: {error}")),
    }
    if let Some(command) = startup_command {
        let reply = control::execute(&host, &command, cx);
        state.borrow_mut().log(format!("startup command `{}`: ok={}", reply["command"], reply["ok"]));
    }
}

/// Registers each place's chord: the one from settings, else the defaults in order.
fn register_hotkeys(state: &Shared, panels: &[PanelHost; 3]) {
    let mut parse_errors: Vec<Option<String>> = vec![None; 3];
    let slots: Vec<(Vec<Chord>, Arc<Hotkey>)> = Place::ALL
        .iter()
        .map(|&place| {
            let s = state.borrow();
            let candidates = match &s.panel(place).hotkey_setting {
                Some(setting) => match Chord::parse(setting) {
                    Ok(chord) => vec![chord],
                    Err(error) => {
                        parse_errors[place.index()] = Some(error);
                        vec![]
                    }
                },
                None => place.default_hotkeys().iter().filter_map(|c| Chord::parse(c).ok()).collect(),
            };
            (candidates, panels[place.index()].hotkey.clone())
        })
        .collect();
    let results = win::spawn_hotkeys(slots);
    let mut s = state.borrow_mut();
    for place in Place::ALL {
        let result = match parse_errors[place.index()].take() {
            Some(error) => Err(error),
            None => results.get(place.index()).cloned().unwrap_or_else(|| Err("not registered".into())),
        };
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

impl Host {
    pub fn panel(&self, place: Place) -> &PanelHost {
        &self.panels[place.index()]
    }

    fn scratchpad(&self, cx: &App) -> Option<(AnyWindowHandle, Entity<Scratchpad>)> {
        let place = self.state.borrow().plugin(SCRATCHPAD)?.place;
        let panel = self.panel(place);
        panel.root.read(cx).scratchpad.clone().map(|pad| (panel.window, pad))
    }

    fn save_scratchpad(&self, cx: &mut App) {
        if let Some((_, pad)) = self.scratchpad(cx)
            && let Err(error) = pad.update(cx, |pad, cx| pad.save_if_changed(cx))
        {
            self.state.borrow_mut().log(format!("scratchpad not saved: {error}"));
        }
    }

    /// Shows the sidebar's strip (collapsed), without taking focus.
    fn show_strip(&self, cx: &mut App) {
        let (hwnd, enabled) = {
            let s = self.state.borrow();
            let p = s.panel(Place::Left);
            (p.hwnd, p.enabled)
        };
        let Some(hwnd) = hwnd else { return };
        if !enabled {
            win::hide(hwnd);
            return;
        }
        self.state.borrow().panel(Place::Left).apply_dock();
        win::show(hwnd, false);
        self.redraw(Place::Left, cx);
    }

    /// Re-renders a panel and forces a frame: a panel shown without focus
    /// otherwise waits for its next invalidation (seconds, in the spike).
    fn redraw(&self, place: Place, cx: &mut App) {
        let panel = self.panel(place);
        panel.root.update(cx, |_, cx| cx.notify());
        let _ = panel.window.update(cx, |_, window, _| window.refresh());
    }

    fn discover_and_load(&self, cx: &mut App) {
        for result in self.manager.borrow_mut().discover() {
            match result {
                Ok(manifest) => {
                    let known = self.state.borrow().plugin(manifest.id()).is_some();
                    if !known {
                        let meta = declared(manifest.id());
                        let places = declared_places(&meta).unwrap_or_else(|| Place::ALL.to_vec());
                        let mut s = self.state.borrow_mut();
                        s.plugins.push(PluginInfo {
                            id: manifest.id().into(),
                            name: manifest.name().into(),
                            icon: meta["icon"].as_str().map_or_else(|| default_icon(manifest.name()), str::to_string),
                            source: Source::Js,
                            place: places[0],
                            places,
                            needs_focus: true,
                            // Found in the folder but not built in: off until turned on.
                            enabled: false,
                            loaded: false,
                            error: None,
                        });
                    }
                }
                Err(error) => self.state.borrow_mut().log(format!("plugin manifest: {error}")),
            }
        }
        {
            let mut s = self.state.borrow_mut();
            // Settings may have turned on a discovered plugin; read them again for those.
            s.load_settings();
            s.fix_places();
        }
        let enabled: Vec<String> =
            self.state.borrow().plugins.iter().filter(|p| p.enabled).map(|p| p.id.clone()).collect();
        for id in enabled {
            self.load(&id, cx);
        }
        self.sync_roots(cx);
    }

    /// Loads one plugin into its panel's window.
    fn load(&self, id: &str, cx: &mut App) {
        let Some(info) = self.state.borrow().plugin(id).cloned() else {
            return;
        };
        if info.loaded {
            return;
        }
        let panel = self.panel(info.place);
        let root = panel.root.clone();
        let result: anyhow::Result<AnyView> = panel
            .window
            .update(cx, |_, window, cx| match info.source {
                Source::Rust => {
                    let view = cx.new(|cx| Scratchpad::new(data_dir().join("scratchpad.md"), window, cx));
                    root.update(cx, |root, _| root.scratchpad = Some(view.clone()));
                    Ok(view.into())
                }
                Source::Js => {
                    let mut manager = self.manager.borrow_mut();
                    manager.load(&self.runtime, id, |_| true, window, cx)?;
                    Ok(manager.plugin(id).expect("just loaded").view().clone().into())
                }
            })
            .and_then(|r| r);
        let mut s = self.state.borrow_mut();
        match result {
            Ok(view) => {
                panel.root.update(cx, |root, cx| {
                    root.views.insert(id.to_string(), view);
                    cx.notify();
                });
                let p = s.plugin_mut(id).unwrap();
                p.loaded = true;
                p.error = None;
                s.log(format!("loaded {id} in the {}", info.place.label()));
            }
            Err(error) => {
                s.plugin_mut(id).unwrap().error = Some(format!("{error:#}"));
                s.log(format!("could not load {id}: {error:#}"));
            }
        }
    }

    fn unload(&self, id: &str, cx: &mut App) {
        let Some(info) = self.state.borrow().plugin(id).cloned() else {
            return;
        };
        if !info.loaded {
            return;
        }
        if info.source == Source::Rust {
            self.save_scratchpad(cx);
        } else {
            self.manager.borrow_mut().unload(id);
        }
        self.panel(info.place).root.update(cx, |root, cx| {
            root.views.remove(id);
            if info.source == Source::Rust {
                root.scratchpad = None;
            }
            cx.notify();
        });
        let mut s = self.state.borrow_mut();
        s.plugin_mut(id).unwrap().loaded = false;
        s.log(format!("unloaded {id}"));
    }

    /// Keeps each panel's active plugin pointing at something usable in that
    /// panel, and redraws every panel.
    fn sync_roots(&self, cx: &mut App) {
        {
            let mut s = self.state.borrow_mut();
            for place in Place::ALL {
                let active_ok = s.usable(place).any(|p| p.id == s.panel(place).active);
                if !active_ok {
                    let first = s.usable(place).next().map(|p| p.id.clone()).unwrap_or_default();
                    s.panel_mut(place).active = first;
                }
            }
            s.revision.bump();
        }
        for panel in &self.panels {
            panel.root.update(cx, |_, cx| cx.notify());
        }
    }

    fn handle(&self, command: Command, cx: &mut App) {
        match command {
            Command::Toggle(place) => {
                if self.state.borrow().panel(place).shown {
                    self.dismiss(place, cx);
                } else {
                    self.summon(place, cx);
                }
            }
            Command::Summon(place) => self.summon(place, cx),
            Command::Dismiss(place) => self.dismiss(place, cx),
            Command::SetPlugin(id, on) => {
                if let Some(p) = self.state.borrow_mut().plugin_mut(&id) {
                    p.enabled = on;
                }
                if on {
                    self.load(&id, cx);
                } else {
                    self.unload(&id, cx);
                }
                self.sync_roots(cx);
                self.state.borrow().save_settings();
            }
            Command::SetPluginPlace(id, place) => self.move_plugin(&id, place, cx),
            Command::Activate(id) => {
                let place = self.state.borrow().plugin(&id).filter(|p| p.enabled && p.loaded).map(|p| p.place);
                if let Some(place) = place {
                    self.state.borrow_mut().panel_mut(place).active = id;
                    self.sync_roots(cx);
                    self.state.borrow().save_settings();
                    if self.state.borrow().panel(place).shown {
                        self.focus_active(place, cx);
                    }
                }
            }
            Command::NextPlugin(place, step) => {
                let next = {
                    let s = self.state.borrow();
                    let ids: Vec<&String> = s.usable(place).map(|p| &p.id).collect();
                    let at = ids.iter().position(|id| **id == s.panel(place).active).unwrap_or(0) as isize;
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
                {
                    let mut s = self.state.borrow_mut();
                    s.panel_mut(place).enabled = on;
                    s.save_settings();
                    s.log(format!("{} {}", place.label(), if on { "on" } else { "off" }));
                }
                if place == Place::Left {
                    self.show_strip(cx);
                }
            }
            Command::SetSize { place, width, height } => {
                let mut s = self.state.borrow_mut();
                let panel = s.panel_mut(place);
                panel.width = width.clamp(MIN_WIDTH, MAX_WIDTH);
                panel.height = height.clamp(MIN_HEIGHT, MAX_HEIGHT);
                panel.apply_dock();
                s.save_settings();
            }
            Command::Quit => {
                self.save_scratchpad(cx);
                cx.quit();
            }
        }
    }

    /// Moves a plugin to another panel: unloads it from its window and loads
    /// it in the new one. Refused (logged) for a place the plugin doesn't allow.
    fn move_plugin(&self, id: &str, place: Place, cx: &mut App) {
        let Some(info) = self.state.borrow().plugin(id).cloned() else {
            return;
        };
        if info.place == place {
            return;
        }
        if !info.places.contains(&place) {
            self.state.borrow_mut().log(format!("{id} can't be placed in the {}", place.label()));
            return;
        }
        self.unload(id, cx);
        {
            let mut s = self.state.borrow_mut();
            s.plugin_mut(id).unwrap().place = place;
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

    /// Shows a center bar, or expands the sidebar, over the current app.
    fn summon(&self, place: Place, cx: &mut App) {
        let (hwnd, others, needs_focus) = {
            let s = self.state.borrow();
            let p = s.panel(place);
            if p.shown {
                return;
            }
            if !p.enabled {
                drop(s);
                self.state.borrow_mut().log(format!("{} is off", place.label()));
                return;
            }
            let Some(hwnd) = p.hwnd else { return };
            let others: Vec<Panel> = s.panels.iter().filter(|o| o.place != place && o.shown).cloned().collect();
            (hwnd, others, s.active_needs_focus(place))
        };
        let previous = match win::foreground() {
            // The strip itself was clicked (and so activated): go back to the
            // app that was in front before that.
            Some(fg) if fg == hwnd => {
                win::last_external().map(|h| Previous { hwnd: h, took_focus: needs_focus, fallback: None })
            }
            Some(fg) => {
                // Summoned over another panel: remember what *it* was summoned
                // over, in case it is gone when this one is dismissed.
                let fallback = others.into_iter().find(|o| o.hwnd == Some(fg)).and_then(|o| o.previous).map(Box::new);
                Some(Previous { hwnd: fg, took_focus: needs_focus, fallback })
            }
            None => None,
        };
        {
            let mut s = self.state.borrow_mut();
            let p = s.panel_mut(place);
            p.shown = true;
            p.strip_hidden = false;
            p.previous = previous;
            // The sidebar grows from the strip to its full width.
            p.apply_dock();
            s.revision.bump();
        }
        win::show(hwnd, needs_focus);
        self.focus_active(place, cx);
        self.redraw(place, cx);
    }

    /// Gives a panel's active plugin the keyboard: the Rust scratchpad focuses
    /// its editor; a JS plugin gets GPUI's next tab stop, since gpui-shell
    /// gives scripts no way to focus a `Textarea` themselves.
    pub fn focus_active(&self, place: Place, cx: &mut App) {
        if !self.state.borrow().active_needs_focus(place) {
            return;
        }
        let panel = self.panel(place);
        let root = panel.root.clone();
        let _ = panel.window.update(cx, |_, window, cx| {
            root.update(cx, |root, cx| root.focus_active(window, cx));
        });
    }

    /// Hides a center bar, or collapses the sidebar to its strip. If the panel
    /// has the keyboard, gives it back to what it was summoned over (another
    /// panel if that is still up, else the app) *before* hiding, so Windows
    /// never picks some other window to activate in between.
    fn dismiss(&self, place: Place, cx: &mut App) {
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
        if let Some(p) = target.filter(|p| had_focus && p.took_focus && win::is_window(p.hwnd) && !win::is_minimized(p.hwnd)) {
            win::bring_to_front(p.hwnd);
        }
        {
            let mut s = self.state.borrow_mut();
            let p = s.panel_mut(place);
            p.shown = false;
            if place.is_side() {
                p.apply_dock();
            }
            s.revision.bump();
        }
        if place.is_side() {
            self.redraw(place, cx);
        } else {
            win::hide(hwnd);
        }
        self.save_scratchpad(cx);
    }
}

fn spawn_hotkey_loop(host: Rc<Host>, place: Place, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let hotkey = host.panel(place).hotkey.clone();
        let mut seen = hotkey.signal.get();
        loop {
            seen = hotkey.signal.changed(seen).await;
            let presses = hotkey.pending.swap(0, Ordering::AcqRel);
            for _ in 0..presses {
                cx.update(|cx| host.handle(Command::Toggle(place), cx));
            }
        }
    })
    .detach();
}

/// Runs queued commands on the main thread (plugins and views queue them,
/// since a host function must not re-enter the JS engine).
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

/// Hides the strip while a fullscreen app (game, video, presentation) is in front (PRD §8).
fn spawn_fullscreen_watch(host: Rc<Host>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(Duration::from_millis(750)).await;
            let mut s = host.state.borrow_mut();
            let p = s.panel_mut(Place::Left);
            let Some(hwnd) = p.hwnd else { return };
            if !p.enabled || p.shown {
                continue;
            }
            let busy = native::foreground_is_fullscreen(hwnd);
            if busy != p.strip_hidden {
                p.strip_hidden = busy;
                drop(s);
                if busy {
                    win::hide(hwnd);
                } else {
                    win::show(hwnd, false);
                    cx.update(|cx| host.redraw(Place::Left, cx));
                }
            }
        }
    })
    .detach();
}

/// Writes the scratchpad to disk when it changed (PRD goal 4: on disk within ~a second).
fn spawn_autosave(host: Rc<Host>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(Duration::from_millis(1000)).await;
            cx.update(|cx| host.save_scratchpad(cx));
        }
    })
    .detach();
}
