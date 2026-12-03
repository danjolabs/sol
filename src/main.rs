//! Sol: an edge-docked overlay summoned over any app, hosting plugins.
//! See `docs/prd.md`. The host is Rust (windows, hotkeys, focus, timers);
//! plugins are Rust (the scratchpad) or JS loaded by gpui-shell (the pomodoro).
//!
//! Command line:
//! - `sol`: start (or, if Sol is already running, do nothing).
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
    // once this one is up. Without a URL, a running instance means: nothing to do.
    let startup_command = args.iter().find(|a| control_client::is_url(a)).cloned();
    if let Ok(reply) = control_client::request(startup_command.as_deref().unwrap_or("state")) {
        if startup_command.is_some() {
            println!("{reply}");
        } else {
            eprintln!("Sol is already running.");
        }
        return;
    }

    let state = host::SolState::new();
    let timer = pomodoro::new();

    gpui_platform::application().run(move |cx: &mut App| {
        // The gpui-component catalog and the base layer (plugins import `gpui-base`).
        gpui_shell::components::init(cx);
        let theme = gpui_base::Theme::global_mut(cx);
        theme.appearance = gpui_base::ThemeAppearance::Light;
        theme.tokens.colors = gpui_base::ColorTokens::light();
        theme.tokens.colors.surface = gpui_shell::gpui::rgb(0xffffff).into();
        theme.tokens.colors.border = gpui_shell::gpui::rgb(0xe4e4e7).into();
        let components = gpui_shell::components::components().expect("build component catalog");
        let runtime = ShellRuntime::new_with_components(cx, components).expect("create gpui-shell runtime");

        host::start(state.clone(), runtime, &timer, startup_command.clone(), cx);
        pomodoro::spawn_clock(timer.clone(), cx);
    });
}
