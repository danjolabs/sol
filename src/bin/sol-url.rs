//! The `sol://` protocol handler (Stream Deck "Website"/"Open" actions,
//! links, `start sol://...`). A GUI-subsystem exe, so a key press doesn't
//! flash a console window. Forwards the URL to the running Sol over its
//! control pipe; if none is running, starts Sol with the URL.
#![windows_subsystem = "windows"]

#[path = "../host/control_client.rs"]
mod control_client;

fn main() {
    let Some(url) = std::env::args().skip(1).find(|a| control_client::is_url(a)) else {
        return;
    };
    if control_client::request(&url).is_ok() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let mut command = std::process::Command::new(exe.with_file_name("sol.exe"));
    command.arg(&url);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = command.spawn();
}
