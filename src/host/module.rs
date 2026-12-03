//! The `sol` JS module, for plugins and the main window's pages. Actions are queued (`SolState::push`)
//! because a host function must not re-enter the JS engine, and loading a
//! plugin does.

use gpui_shell::{HostError, HostModule, HostValue};
use serde_json::Value;

use super::{Command, Place, Shared};

fn to_host(value: &Value) -> HostValue {
    match value {
        Value::Null => HostValue::Null,
        Value::Bool(b) => HostValue::Bool(*b),
        Value::Number(n) => HostValue::Number(n.as_f64().unwrap_or(0.)),
        Value::String(s) => HostValue::Str(s.clone()),
        Value::Array(a) => HostValue::Array(a.iter().map(to_host).collect()),
        Value::Object(o) => HostValue::Object(o.iter().map(|(k, v)| (k.clone(), to_host(v))).collect()),
    }
}

const DECLARATIONS: &str = r#"
  /** Sidebars on the left and right edges, bars centered at the top and bottom. */
  export type Place = "left" | "right" | "top" | "bottom";
  export interface SolPanel {
    place: Place;
    /** Off: its hotkey is ignored and it stays hidden. */
    enabled: boolean;
    /** The registered chord, e.g. "Ctrl+Alt+H". */
    hotkey: string | null;
    /** Why no chord is registered. */
    hotkey_error: string | null;
    shown: boolean;
    active: string;
    /** Logical px. */
    width: number;
    /** Center bars only; sidebars are full height. */
    height: number;
    /** Sidebars: from their edge. Unused by center bars. */
    margin_x: number;
    /** Sidebars: from the top and bottom. Center bars: from their edge. */
    margin_y: number;
  }
  export interface SolPlugin {
    id: string;
    name: string;
    source: "rust" | "js";
    place: Place;
    places: Place[];
    needs_focus: boolean;
    enabled: boolean;
    loaded: boolean;
    error: string | null;
  }
  export interface SolState {
    revision: number;
    panels: SolPanel[];
    plugins: SolPlugin[];
    /** The main window should switch to `page` (empty: stay). `id` goes up per request. */
    page_request: { id: number; page: string };
  }
  export function state(): SolState;
  /** Resolves with the new revision as soon as it differs from `seen`. */
  export function changed(seen: number): Promise<number>;
  /** A plugin declares whether the panel takes the keyboard when it is active. */
  export function set_needs_focus(id: string, needs: boolean): void;
  export function toggle(place: Place): void;
  export function dismiss(place: Place): void;
  /** Turns a plugin on (loads it) or off (unloads it). */
  export function set_plugin(id: string, enabled: boolean): void;
  /** Moves a plugin to another panel (ignored for a place it doesn't allow). */
  export function set_plugin_place(id: string, place: Place): void;
  export function set_panel(place: Place, enabled: boolean): void;
  /** Logical px, clamped to 240–1600 × 120–1000; `height` is ignored for sidebars. */
  export function set_size(place: Place, width: number, height: number): void;
  /** Logical px, 0–400. */
  export function set_margins(place: Place, margin_x: number, margin_y: number): void;
  export function platform(): "windows" | "macos" | "linux";
  /** Quits Sol (hotkeys stop, the tray icon goes away). */
  export function quit(): void;
"#;

const PLATFORM: &str = if cfg!(windows) {
    "windows"
} else if cfg!(target_os = "macos") {
    "macos"
} else {
    "linux"
};

fn place(args: &gpui_shell::HostArguments, i: usize) -> Result<Place, HostError> {
    Place::parse(args.string(i)?).ok_or_else(|| HostError::from("place must be \"left\", \"right\", \"top\" or \"bottom\""))
}

pub fn sol_module(state: &Shared) -> HostModule {
    let push = |state: &Shared, f: fn(&gpui_shell::HostArguments) -> Result<Command, HostError>| {
        let state = state.clone();
        move |args: &gpui_shell::HostArguments| {
            let command = f(args)?;
            state.borrow_mut().push(command);
            Ok(HostValue::Null)
        }
    };
    let read = state.clone();
    let revision = state.borrow().revision.clone();
    let focus = state.clone();

    HostModule::new("sol")
        .function("state", move |_| Ok(to_host(&read.borrow().snapshot())))
        .async_function("changed", move |args| {
            let seen = args.number(0)? as u64;
            let revision = revision.clone();
            Ok(async move { Ok((revision.changed(seen).await as f64).into()) })
        })
        .function("set_needs_focus", move |args| {
            let id = args.string(0)?.to_owned();
            let needs = args.boolean(1)?;
            let mut s = focus.borrow_mut();
            if let Some(p) = s.plugins.iter_mut().find(|p| p.id == id) {
                p.needs_focus = needs;
            }
            s.revision.bump();
            Ok(HostValue::Null)
        })
        .function("toggle", push(state, |a| Ok(Command::Toggle(place(a, 0)?))))
        .function("dismiss", push(state, |a| Ok(Command::Dismiss(place(a, 0)?))))
        .function("set_plugin", push(state, |a| Ok(Command::SetPlugin(a.string(0)?.into(), a.boolean(1)?))))
        .function(
            "set_plugin_place",
            push(state, |a| Ok(Command::SetPluginPlace(a.string(0)?.into(), place(a, 1)?))),
        )
        .function("set_panel", push(state, |a| Ok(Command::SetPanel(place(a, 0)?, a.boolean(1)?))))
        .function(
            "set_size",
            push(state, |a| {
                Ok(Command::SetSize { place: place(a, 0)?, width: a.number(1)? as f32, height: a.number(2)? as f32 })
            }),
        )
        .function(
            "set_margins",
            push(state, |a| {
                Ok(Command::SetMargins {
                    place: place(a, 0)?,
                    margin_x: a.number(1)? as f32,
                    margin_y: a.number(2)? as f32,
                })
            }),
        )
        .function("platform", |_| Ok(PLATFORM.into()))
        .function("quit", push(state, |_| Ok(Command::Quit)))
        .declarations(DECLARATIONS)
}
