//! The `sol://` URL handler: forwards the URL to the running Sol, or starts
//! Sol with it. A GUI-subsystem exe, so opening a URL flashes no console.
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
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let sol = format!("sol{}", std::env::consts::EXE_SUFFIX);
    let mut command = std::process::Command::new(exe.with_file_name(sol));
    command.arg(&url);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = command.spawn();
}
