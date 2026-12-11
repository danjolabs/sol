//! Sol: panels docked to the screen edges, summoned over any app, showing
//! Sol's tools; and a main window with Settings and a page per tool.
//!
//! Command line:
//! - `sol`: start, or show the running Sol's main window.
//! - `sol --sol <command>`: send a command to the running Sol and print its JSON reply.
//! - `sol sol://<command>`: the same, starting Sol first if it isn't running.
//! - `sol --unregister-scheme`: remove the `sol://` URL handler.

mod host;
mod native;
mod tools;
mod revision;
mod ui;
mod win;

use gpui_kit::App;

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
    if args.first().map(String::as_str) == Some(host::RESTART_ARG) {
        // The Sol that started this one is quitting; its hotkeys and control
        // pipe are free once it is gone.
        for _ in 0..100 {
            if control_client::request("state").is_err() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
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

    let mut saved = host::StateFile::read();
    let windows = saved.take_windows();
    let tools = tools::all(&saved.tools);
    let state = host::SolState::new(&tools, &saved, windows);

    gpui_kit::application().run(move |cx: &mut App| {
        // GPUI Base: inputs and the global theme.
        gpui_kit::init(cx);
        let theme = gpui_kit::base::Theme::global_mut(cx);
        theme.appearance = gpui_kit::base::ThemeAppearance::Light;
        theme.tokens.colors = gpui_kit::base::ColorTokens::light();
        theme.tokens.colors.surface = gpui_kit::rgb(0xffffff).into();
        theme.tokens.colors.border = gpui_kit::rgb(0xe4e4e7).into();

        host::start(state, tools, startup_command, cx);
    });
}
