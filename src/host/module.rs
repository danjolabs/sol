//! The `sol` JS module plugins import. Actions are queued (`SolState::push`)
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
  /** The left sidebar, and bars centered at the top and bottom. */
  export type Place = "left" | "top" | "bottom";
  export interface SolPanel {
    place: Place;
    enabled: boolean;
    hotkey: string | null;
    hotkey_error: string | null;
    /** Center bars: visible. Sidebar: expanded (otherwise the strip). */
    shown: boolean;
    active: string;
    width: number;
    height: number;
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
  }
  export function state(): SolState;
  /** Resolves with the new revision as soon as it differs from `seen`. */
  export function changed(seen: number): Promise<number>;
  /** A plugin declares whether the panel takes the keyboard when it is active. */
  export function set_needs_focus(id: string, needs: boolean): void;
  export function toggle(place: Place): void;
  /** Hides a center bar, or collapses the sidebar. */
  export function dismiss(place: Place): void;
"#;

fn place(args: &gpui_shell::HostArguments, i: usize) -> Result<Place, HostError> {
    Place::parse(args.string(i)?).ok_or_else(|| HostError::from("place must be \"left\", \"top\" or \"bottom\""))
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
        .declarations(DECLARATIONS)
}
