//! Sol: edge-docked panels summoned over any app, hosting plugins, plus a main
//! window with Settings and a page per plugin. See `docs/prd.md`. The host is
//! Rust (windows, hotkeys, focus, timers); plugins are Rust (the scratchpad)
//! or JS loaded by gpui-shell (the pomodoro); the main window is a JS script
//! app in `ui/main/`.
//!
//! Command line:
//! - `sol`: start, or, if Sol is already running, show its main window.
//! - `sol --sol <command>`: send a control command to the running Sol and
//!   print its JSON reply, e.g. `sol --sol panel/left/toggle`, `sol --sol app/quit`.
//! - `sol sol://<command>`: the same, starting Sol first if it isn't running.
//! - `sol --unregister-scheme`: remove the `sol://` URL handler.

mod host;
mod native;
mod pomodoro;
mod revision;
mod win;

use gpui_shell::{ShellRuntime, gpui::App};

use host::control_client;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--unregister-scheme") => {
            match host::unregister_scheme() {
                Ok(()) => println!("removed {}://", control_client::SCHEME),
                Err(error) => eprintln!("{error}"),
            }
            return;
        }
        Some("--sol") => {
            let command = args.get(1).map_or("state", String::as_str);
            match control_client::request(command) {
                Ok(reply) => println!("{reply}"),
                Err(error) => {
                    eprintln!("Sol is not running ({error})");
                    std::process::exit(1);
                }
            }
            return;
        }
        _ => {}
    }
    // A `sol://` URL goes to the running instance; with none running, it runs
    // once this one is up. Without a URL, a running instance shows its main window.
    let startup_command = args.iter().find(|a| control_client::is_url(a)).cloned();
    if let Ok(reply) = control_client::request(startup_command.as_deref().unwrap_or("app/show")) {
        if startup_command.is_some() {
            println!("{reply}");
        }
        return;
    }

    let state = host::SolState::new();
    let store = host::Store::open(host::data_dir().join("scratchpad.md"));
    let timer = pomodoro::new();
    host::export_modules(&state, &store, &timer);

    gpui_kit::application().run(move |cx: &mut App| {
        // The gpui-component catalog and the base layer (plugins import `gpui-base`).
        gpui_shell::components::init(cx);
        let theme = gpui_kit::base::Theme::global_mut(cx);
        theme.appearance = gpui_kit::base::ThemeAppearance::Light;
        theme.tokens.colors = gpui_kit::base::ColorTokens::light();
        theme.tokens.colors.surface = gpui_shell::gpui::rgb(0xffffff).into();
        theme.tokens.colors.border = gpui_shell::gpui::rgb(0xe4e4e7).into();
        let components = gpui_shell::components::components().expect("build component catalog");
        let runtime = ShellRuntime::new_with_components(cx, components).expect("create gpui-shell runtime");

        host::start(state.clone(), store.clone(), runtime, &timer, startup_command.clone(), cx);
        pomodoro::spawn_clock(timer.clone(), cx);
    });
}
