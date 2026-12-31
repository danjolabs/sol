//! Sol: panels docked to the screen edges, summoned over any app, showing
//! Sol's tools; and a main window with Settings and a page per tool.
//!
//! Command line:
//! - `sol`: start, or show the running Sol's main window.
//! - `sol --minimized`: start in the tray, without the main window; as signing in
//!   can. Does nothing if Sol is running.
//! - `sol --sol <command>`: send a command to the running Sol and print its JSON reply.
//! - `sol sol://<command>`: the same, starting Sol first if it isn't running.
//! - `sol --unregister-scheme`: remove the `sol://` URL handler.
//!
//! A development build is a Sol of its own (see `sol_identity`): it talks to a
//! running development Sol only, and its URLs are `sol-dev://`.

// A release build starts from shortcuts without a console window; debug builds
// keep theirs so a terminal shows the log and waits for `--sol` replies.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod host;
mod platform;

use gpui_kit::App;

use host::control_client;
use platform::startup;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        attach_parent_console();
    }
    match args.first().map(String::as_str) {
        Some("--unregister-scheme") => {
            match host::unregister_scheme() {
                Ok(()) => println!("removed {}://", sol_identity::SCHEME),
                Err(error) => eprintln!("{error}"),
            }
            return;
        }
        Some("--sol") => {
            let command = args.get(1).map_or("state", String::as_str);
            match control_client::request(command) {
                Ok(reply) => println!("{reply}"),
                Err(error) => {
                    eprintln!("{} is not running ({error})", sol_identity::NAME);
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
    let minimized = args.iter().any(|a| a == startup::MINIMIZED_ARG);
    let request = match &startup_command {
        Some(command) => command.as_str(),
        None if minimized => "state",
        None => "app/show",
    };
    if let Ok(reply) = control_client::request(request) {
        if startup_command.is_some() {
            println!("{reply}");
        }
        return;
    }

    let mut saved = host::StateFile::read();
    let windows = saved.take_windows();
    let tools = sol_tools::all(&saved.tools);
    let state = host::SolState::new(&tools, &saved, windows);

    gpui_kit::application().run(move |cx: &mut App| {
        // GPUI Base: inputs and the global theme.
        gpui_kit::init(cx);
        let theme = gpui_kit::base::Theme::global_mut(cx);
        theme.appearance = gpui_kit::base::ThemeAppearance::Light;
        theme.tokens.colors = gpui_kit::base::ColorTokens::light();
        theme.tokens.colors.surface = gpui_kit::rgb(0xffffff).into();
        theme.tokens.colors.border = gpui_kit::rgb(0xe4e4e7).into();

        host::start(state, tools, minimized, startup_command, cx);
    });
}

/// Lets a release build print its replies to the terminal it was run from.
/// The terminal doesn't wait for a GUI exe, so the reply may land after its
/// prompt; piping the output (`sol --sol state | Out-String`) waits for it.
fn attach_parent_console() {
    #[cfg(all(windows, not(debug_assertions)))]
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
