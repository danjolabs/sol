//! The Sol host: four panel windows, their hotkeys, the tools in them, and
//! summon / dismiss with focus returned to the app underneath.
//!
//! Places (PRD H3): full-height **left and right sidebars** and two **center
//! bars**, top and bottom, each summoned and dismissed by its own hotkey. Plus a normal
//! **main window** (`ui/main/`, JS) with Settings and a page per tool;
//! closing it leaves Sol running, and `sol` / `sol://app/show` reopens it.
//!
//! - `panel.rs`: a panel window's root view (header, resize handles).
//! - `module.rs`: the `sol` JS module for the main window.
//! - `control.rs`, `control_client.rs`: `sol://` URLs and the control pipe.
//! - this file: state, settings, the command queue, summon / dismiss.

mod control;
pub mod control_client;
mod module;
mod panel;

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
        AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Entity, TitlebarOptions,
        Task, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, point, px, size,
    },
};
use serde_json::{Value, json};

use crate::{
    native::{self, NativeHandle},
    tools::Tool,
    revision::Revision,
    win::{self, Chord, Hotkey, Tray, TrayAction},
};
pub use control::unregister_scheme;
use panel::PanelRoot;

/// Default sizes, logical px.
pub const SIDE_WIDTH: f32 = 380.;
pub const CENTER_WIDTH: f32 = 420.;
pub const CENTER_HEIGHT: f32 = 220.;
pub const MIN_WIDTH: f32 = 240.;
pub const MAX_WIDTH: f32 = 1600.;
pub const MIN_HEIGHT: f32 = 120.;
pub const MAX_HEIGHT: f32 = 1000.;
pub const MAX_MARGIN: f32 = 400.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Left,
    Right,
    Top,
    Bottom,
}

impl Place {
    pub const ALL: [Place; 4] = [Place::Left, Place::Right, Place::Top, Place::Bottom];

    pub fn index(self) -> usize {
        self as usize
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Place::Left => "left",
            Place::Right => "right",
            Place::Top => "top",
            Place::Bottom => "bottom",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Place::Left => "left sidebar",
            Place::Right => "right sidebar",
            Place::Top => "center top",
            Place::Bottom => "center bottom",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "left" => Some(Place::Left),
            "right" => Some(Place::Right),
            "top" => Some(Place::Top),
            "bottom" => Some(Place::Bottom),
            _ => None,
        }
    }
    /// A sidebar: full height, sized by width only.
    pub fn is_side(self) -> bool {
        matches!(self, Place::Left | Place::Right)
    }
    /// Tried in order when settings name no hotkey. `Ctrl+Alt+Space` and
    /// `Ctrl+Alt+K` were taken on the owner's machine during the spike.
    fn default_hotkeys(self) -> &'static [&'static str] {
        match self {
            Place::Left => &["Ctrl+Alt+H", "Ctrl+Alt+Y"],
            Place::Right => &["Ctrl+Alt+J", "Ctrl+Alt+Space"],
            Place::Top => &["Ctrl+Alt+U", "Ctrl+Alt+K"],
            Place::Bottom => &["Ctrl+Alt+M", "Ctrl+Alt+N"],
        }
    }
}

#[derive(Clone, Debug)]
pub struct ToolInfo {
    pub id: String,
    pub name: String,
    /// The panel it shows in.
    pub place: Place,
    /// Where it may be placed.
    pub places: Vec<Place>,
    /// Whether the panel takes keyboard focus when this tool is active.
    pub needs_focus: bool,
    pub enabled: bool,
    /// Its view is in its panel.
    pub loaded: bool,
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
            needs_focus: entry.needs_focus,
            enabled: true,
            loaded: false,
        }
    }
}

/// What a panel was summoned over: an app, or another panel.
#[derive(Clone, Debug)]
pub struct Previous {
    pub hwnd: NativeHandle,
    /// Whether the panel took the foreground from it (false for no-focus tools).
    pub took_focus: bool,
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
    /// Sidebars: from the edge they're docked to. Center bars are centered, so unused.
    pub margin_x: f32,
    /// Sidebars: from the top and bottom of the work area. Center bars: from their edge.
    pub margin_y: f32,
    /// Logical px. Dragged from the panel's inner edge.
    pub width: f32,
    /// Center bars only (sidebars are full height).
    pub height: f32,
    pub active: String,
    pub shown: bool,
    pub hwnd: Option<NativeHandle>,
    pub previous: Option<Previous>,
    /// The chord from settings, if any (otherwise `Place::default_hotkeys`).
    pub hotkey_setting: Option<String>,
    /// The chord actually registered.
    pub hotkey: Option<String>,
    /// Why no chord is registered; shown in the panel header and Settings.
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
            hwnd: None,
            previous: None,
            hotkey_setting: None,
            hotkey: None,
            hotkey_error: None,
        }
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
                let h = (ah - 2 * my).max(px(MIN_HEIGHT));
                let left = if self.place == Place::Left { a.left + mx } else { a.right - mx - w };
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
            "margin_x": self.margin_x,
            "margin_y": self.margin_y,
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
    /// Logical px (`height` is ignored for sidebars). Sent when a resize drag ends.
    SetSize {
        place: Place,
        width: f32,
        height: f32,
    },
    /// Logical px: `margin_x` from the sidebar's edge, `margin_y` from the top and bottom.
    SetMargins {
        place: Place,
        margin_x: f32,
        margin_y: f32,
    },
    /// Opens the main window, or brings it to the front; on a page if given
    /// (`"settings"`, a tool id, …).
    ShowMain(Option<String>),
    Quit,
}

pub struct SolState {
    pub tools: Vec<ToolInfo>,
    pub panels: [Panel; 4],
    /// The main window should switch to this page: (request id, page). The id
    /// goes up on every request so the script can tell a new one from an old one.
    pub page_request: (u64, String),
    pub log: VecDeque<String>,
    commands: VecDeque<Command>,
    /// Bumped on any change a view shows.
    pub revision: Arc<Revision>,
    /// Bumped when a command is queued.
    command_signal: Arc<Revision>,
}

pub type Shared = Rc<RefCell<SolState>>;

/// `%APPDATA%\sol` (settings, the scratchpad, tool data).
pub fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("sol")
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

/// `<name>/` next to the exe when packaged, else the crate's (development).
fn resource_dir(name: &str) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(name))
}

/// The main window's script app.
fn main_ui_dir() -> PathBuf {
    resource_dir("ui").join("main")
}

impl SolState {
    /// The built-in tools come first, in the order given.
    pub fn new(tools: &[Tool]) -> Shared {
        let mut state = Self {
            tools: tools.iter().map(ToolInfo::built_in).collect(),
            panels: Place::ALL.map(Panel::new),
            page_request: (0, String::new()),
            log: VecDeque::new(),
            commands: VecDeque::new(),
            revision: Arc::default(),
            command_signal: Arc::default(),
        };
        state.load_settings();
        Rc::new(RefCell::new(state))
    }

    /// Panels, hotkeys and tool places from `%APPDATA%\sol\settings.json` (PRD H9).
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
        // Settings saved before tools were renamed from plugins use the old keys.
        let either = |key: &str, old: &str, id: &str| {
            let v = &saved[key][id];
            if v.is_null() { saved[old][id].clone() } else { v.clone() }
        };
        for p in &mut self.tools {
            if let Some(place) = either("tool_places", "plugin_places", &p.id).as_str().and_then(Place::parse) {
                p.place = place;
            }
            if let Some(on) = either("tools_enabled", "plugins_enabled", &p.id).as_bool() {
                p.enabled = on;
            }
        }
        self.fix_places();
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
            self.tools.iter().map(|p| (p.id.clone(), json!(p.place.as_str()))).collect();
        let enabled: serde_json::Map<String, Value> =
            self.tools.iter().map(|p| (p.id.clone(), json!(p.enabled))).collect();
        let value = json!({ "panels": panels, "tool_places": places, "tools_enabled": enabled });
        let path = settings_path();
        let _ = std::fs::create_dir_all(data_dir());
        if let Err(error) = std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()) {
            eprintln!("sol: could not write {}: {error}", path.display());
        }
    }

    /// A tool whose saved place it no longer allows goes to its first allowed one.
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

    /// Enabled and loaded tools in a place, in list order.
    pub fn usable(&self, place: Place) -> impl Iterator<Item = &ToolInfo> {
        self.tools.iter().filter(move |p| p.place == place && p.enabled && p.loaded)
    }

    pub fn active_needs_focus(&self, place: Place) -> bool {
        self.tool(&self.panel(place).active).is_none_or(|p| p.needs_focus)
    }

    /// What the control pipe and `sol.state()` return.
    pub fn snapshot(&self) -> Value {
        json!({
            "revision": self.revision.get() as f64,
            "panels": self.panels.iter().map(Panel::snapshot).collect::<Vec<_>>(),
            "page_request": { "id": self.page_request.0 as f64, "page": self.page_request.1 },
            "tools": self.tools.iter().map(|p| json!({
                "id": p.id,
                "name": p.name,
                "place": p.place.as_str(),
                "places": p.places.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
                "needs_focus": p.needs_focus,
                "enabled": p.enabled,
                "loaded": p.loaded,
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
    /// The built-in tools' Rust sides (their `start` already taken).
    tools: Vec<Tool>,
    pub panels: [PanelHost; 4],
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
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(960.), px(640.)), cx))),
        // The system title bar is hidden on Windows and macOS; the script draws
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

/// The JS modules the main window's script imports (registered process-wide,
/// before the runtime exists).
pub fn export_modules(state: &Shared, tools: &[Tool]) {
    gpui_shell::export_module(module::sol_module(state)).expect("register sol module");
    for module in tools.iter().flat_map(|p| &p.modules) {
        gpui_shell::export_module(module.clone()).expect("register tool module");
    }
}

/// Starts the built-in tools' Rust sides, opens the main window and the
/// (hidden) panel windows, loads the enabled tools, registers the hotkeys, serves the control pipe and starts the
/// loops. `startup_command` is a `sol://` URL Sol was launched with.
///
/// Windows open on a later turn of the loop, so everything after them waits
/// in a task.
pub fn start(
    state: Shared,
    runtime: Rc<ShellRuntime>,
    mut tools: Vec<Tool>,
    startup_command: Option<String>,
    cx: &mut App,
) {
    for tool in &mut tools {
        if let Some(start) = tool.start.take() {
            start(cx);
        }
    }
    // First: Windows applies the launcher's show command (e.g. "start
    // minimized") to a process's first window, and that must not be a panel.
    // (Windows open in the order they are asked for.)
    let opening_main = open_main_window(&runtime, cx);
    let opening_panels = Place::ALL.map(|place| open_panel(&state, place, cx));

    cx.spawn(async move |cx| {
        let main = opening_main.await;
        let mut panels = Vec::with_capacity(Place::ALL.len());
        for opening in opening_panels {
            panels.push(opening.await);
        }
        let panels: [PanelHost; 4] = panels.try_into().unwrap_or_else(|_| unreachable!("one panel per place"));
        cx.update(|cx| finish_start(state, runtime, tools, main, panels, startup_command, cx));
    })
    .detach();
}

/// Opens a (hidden) panel window and docks it.
fn open_panel(state: &Shared, place: Place, cx: &mut App) -> Task<PanelHost> {
    let root = cx.new(|cx| PanelRoot::new(state.clone(), place, cx));
    let view = root.clone();
    let opening =
        cx.open_window(panel_options(cx), move |window, cx| cx.new(|cx| ShellRoot::new(view.into(), window, cx)));
    let state = state.clone();
    cx.spawn(async move |cx| {
        let window: AnyWindowHandle = opening.await.expect("open Sol panel window").into();
        cx.update(|cx| {
            let hwnd = window.update(cx, |_, window, _| native::native_handle(window)).ok().flatten();
            if let Some(hwnd) = hwnd {
                native::make_borderless(hwnd);
            }
            let mut s = state.borrow_mut();
            let panel = s.panel_mut(place);
            panel.hwnd = hwnd;
            panel.apply_dock();
            PanelHost { window, root, hotkey: Arc::new(Hotkey::default()) }
        })
    })
}

/// The rest of [`start`], once the windows are open.
#[allow(clippy::too_many_arguments)]
fn finish_start(
    state: Shared,
    runtime: Rc<ShellRuntime>,
    tools: Vec<Tool>,
    main: Option<AnyWindowHandle>,
    panels: [PanelHost; 4],
    startup_command: Option<String>,
    cx: &mut App,
) {
    let tray = Arc::new(Tray::default());
    register_hotkeys(&state, &panels, tray.clone());

    let host = Rc::new(Host {
        state: state.clone(),
        runtime,
        tools,
        panels,
        main: Rc::new(RefCell::new(main.map_or(MainWindow::Closed, MainWindow::Open))),
    });
    host.load_enabled(cx);

    for place in Place::ALL {
        spawn_hotkey_loop(host.clone(), place, cx);
    }
    spawn_command_loop(host.clone(), cx);
    spawn_tray_loop(host.clone(), tray, cx);
    spawn_sync(host.clone(), cx);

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
/// (On the win thread, which also starts the tray icon.)
fn register_hotkeys(state: &Shared, panels: &[PanelHost; 4], tray: Arc<Tray>) {
    let mut parse_errors: Vec<Option<String>> = vec![None; Place::ALL.len()];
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
    let results = win::spawn_win_thread(slots, tray);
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

/// Opens the main window on the `ui/main` script app. Debug builds hot-reload
/// it and refresh its editor typings. The task ends once it is open.
fn open_main_window(runtime: &Rc<ShellRuntime>, cx: &mut App) -> Task<Option<AnyWindowHandle>> {
    let dir = main_ui_dir();
    if cfg!(debug_assertions)
        && let Err(error) = runtime.write_type_declarations(&dir)
    {
        eprintln!("sol: could not write type declarations in {}: {error}", dir.display());
    }
    let load_runtime = runtime.clone();
    let opening =
        cx.open_window(main_window_options(cx), move |window, cx| load_runtime.load(&dir, window, cx));
    let watch_runtime = runtime.clone();
    cx.spawn(async move |cx| {
        let window: AnyWindowHandle = match opening.await {
            Ok(window) => window.into(),
            Err(error) => {
                eprintln!("sol: could not open the main window: {error:#}");
                return None;
            }
        };
        cx.update(|cx| {
            if cfg!(debug_assertions) {
                let _ = window.update(cx, |view, window, cx| {
                    if let Ok(root) = view.downcast::<ShellRoot>() {
                        match watch_runtime.watch(&root, window, cx) {
                            // Lives as long as the process.
                            Ok(watcher) => std::mem::forget(watcher),
                            Err(error) => eprintln!("sol: hot reload disabled: {error:#}"),
                        }
                    }
                });
            }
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

    /// Lets every Rust tool view exchange edits with its tool's state
    /// (e.g. the sidebar's scratchpad and the store), then has each tool
    /// write what changed to disk.
    fn sync_tools(&self, cx: &mut App) {
        for panel in &self.panels {
            let views: Vec<_> = panel.root.read(cx).views.values().cloned().collect();
            if !views.is_empty() {
                let _ = panel.window.update(cx, |_, window, cx| {
                    for view in &views {
                        view.sync(window, cx);
                    }
                });
            }
        }
        for tool in &self.tools {
            if let Some(save) = &tool.save
                && let Err(error) = save()
            {
                self.state.borrow_mut().log(format!("{} not saved: {error:#}", tool.entry.id));
            }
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
        let hwnd = existing.and_then(|w| w.update(cx, |_, window, _| native::native_handle(window)).ok());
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
                let opening = open_main_window(&self.runtime, cx);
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
    /// otherwise waits for its next invalidation (seconds, in the spike).
    fn redraw(&self, place: Place, cx: &mut App) {
        let panel = self.panel(place);
        panel.root.update(cx, |_, cx| cx.notify());
        let _ = panel.window.update(cx, |_, window, _| window.refresh());
    }

    fn load_enabled(&self, cx: &mut App) {
        let enabled: Vec<String> =
            self.state.borrow().tools.iter().filter(|p| p.enabled).map(|p| p.id.clone()).collect();
        for id in enabled {
            self.load(&id, cx);
        }
        self.sync_roots(cx);
    }

    /// Puts a tool's view in its panel.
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
        let panel = self.panel(info.place);
        let root = panel.root.clone();
        let _ = panel.window.update(cx, |_, window, cx| {
            let view = (tool.view)(window, cx);
            root.update(cx, |root, cx| {
                root.views.insert(id.to_string(), view);
                cx.notify();
            });
        });
        let mut s = self.state.borrow_mut();
        s.tool_mut(id).unwrap().loaded = true;
        s.log(format!("{id} in the {}", info.place.label()));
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
        self.panel(info.place).root.update(cx, |root, cx| {
            root.views.remove(id);
            cx.notify();
        });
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
                let place = self.state.borrow().tool(&id).filter(|p| p.enabled && p.loaded).map(|p| p.place);
                if let Some(place) = place {
                    self.state.borrow_mut().panel_mut(place).active = id;
                    self.sync_roots(cx);
                    self.state.borrow().save_settings();
                    if self.state.borrow().panel(place).shown {
                        self.focus_active(place, cx);
                    }
                }
            }
            Command::NextTool(place, step) => {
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
                let mut s = self.state.borrow_mut();
                s.panel_mut(place).enabled = on;
                s.save_settings();
                s.log(format!("{} {}", place.label(), if on { "on" } else { "off" }));
            }
            Command::SetSize { place, width, height } => {
                let mut s = self.state.borrow_mut();
                let panel = s.panel_mut(place);
                panel.width = width.clamp(MIN_WIDTH, MAX_WIDTH);
                panel.height = height.clamp(MIN_HEIGHT, MAX_HEIGHT);
                panel.apply_dock();
                s.revision.bump();
                s.save_settings();
            }
            Command::SetMargins { place, margin_x, margin_y } => {
                let mut s = self.state.borrow_mut();
                let panel = s.panel_mut(place);
                panel.margin_x = margin_x.clamp(0., MAX_MARGIN);
                panel.margin_y = margin_y.clamp(0., MAX_MARGIN);
                panel.apply_dock();
                s.revision.bump();
                s.save_settings();
                drop(s);
                // The border depends on whether the panel is flush with the edges.
                self.panel(place).root.update(cx, |_, cx| cx.notify());
            }
            Command::ShowMain(page) => {
                {
                    let mut s = self.state.borrow_mut();
                    s.page_request = (s.page_request.0 + 1, page.unwrap_or_default());
                    s.revision.bump();
                }
                self.show_main(cx);
            }
            Command::Quit => {
                self.sync_tools(cx);
                win::remove_tray();
                cx.quit();
            }
        }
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
            self.state.borrow_mut().log(format!("{id} can't be placed in the {}", place.label()));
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

    /// Shows a panel over the current app.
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
        // Rust tool views show the latest state, e.g. the sidebar's scratchpad
        // shows text the main window's page changed a moment ago.
        self.sync_tools(cx);
        let previous = match win::foreground() {
            Some(fg) if fg == hwnd => None,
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
            p.previous = previous;
            p.apply_dock();
            s.revision.bump();
        }
        win::show(hwnd, needs_focus);
        self.focus_active(place, cx);
        self.redraw(place, cx);
    }

    /// Gives a panel's active tool the keyboard (what its view names), if it takes it.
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

    /// Hides a panel. If it has the keyboard, gives it back to what it was summoned over (another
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
            s.panel_mut(place).shown = false;
            s.revision.bump();
        }
        win::hide(hwnd);
        self.sync_tools(cx);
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

/// Runs queued commands on the main thread (tools and views queue them,
/// since a host function must not re-enter the JS engine).
/// Runs what was picked from the tray icon (PRD H4).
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
                    TrayAction::Quit => Command::Quit,
                };
                cx.update(|cx| host.handle(command, cx));
            }
        }
    })
    .detach();
}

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

/// Keeps Rust tool views and their state in step (the sidebar's scratchpad
/// and the main window's page), and has tools write what changed to disk
/// (PRD goal 4: on disk within ~a second).
fn spawn_sync(host: Rc<Host>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            cx.update(|cx| host.sync_tools(cx));
        }
    })
    .detach();
}
