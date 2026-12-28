//! Client side of Sol's control pipe (a Unix socket off Windows), shared by `sol --sol <command>`, the
//! single-instance check, and the `sol-url` protocol handler. std and
//! windows-sys only, so the handler binary can include it with `#[path]`.

/// The URL scheme: `sol://panel/left/toggle`.
pub const SCHEME: &str = "sol";

/// Local only (`PIPE_REJECT_REMOTE_CLIENTS`), default security: the creating user.
#[allow(dead_code)]
pub const PIPE_NAME: &str = r"\\.\pipe\sol-control";

/// Whether a command-line argument is one of our URLs.
pub fn is_url(arg: &str) -> bool {
    arg.len() > SCHEME.len()
        && arg[..SCHEME.len()].eq_ignore_ascii_case(SCHEME)
        && arg[SCHEME.len()..].starts_with(':')
}

/// Sends one command (a URL or a bare path such as `panel/left/toggle`) to the
/// running instance and returns its one-line JSON reply. Fails when no
/// instance is running. Before sending, lets the running instance take the
/// foreground, which is ours to give when we were just launched by a click.
#[cfg(windows)]
pub fn request(command: &str) -> std::io::Result<String> {
    use std::{
        fs::OpenOptions,
        io::{BufRead, BufReader, Write},
        os::windows::io::AsRawHandle,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        System::Pipes::GetNamedPipeServerProcessId,
        UI::WindowsAndMessaging::AllowSetForegroundWindow,
    };

    // One pipe instance, busy for the moment it serves another client: retry briefly.
    let started = Instant::now();
    let mut pipe = loop {
        match OpenOptions::new().read(true).write(true).open(PIPE_NAME) {
            Ok(pipe) => break pipe,
            Err(error) => {
                const ERROR_PIPE_BUSY: i32 = 231;
                if error.raw_os_error() != Some(ERROR_PIPE_BUSY)
                    || started.elapsed() > Duration::from_secs(2)
                {
                    return Err(error);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    };
    let mut pid = 0u32;
    unsafe {
        if GetNamedPipeServerProcessId(pipe.as_raw_handle() as _, &mut pid) != 0 {
            AllowSetForegroundWindow(pid);
        }
    }
    pipe.write_all(command.trim().as_bytes())?;
    pipe.write_all(b"\n")?;
    let mut reply = String::new();
    BufReader::new(pipe).read_line(&mut reply)?;
    Ok(reply.trim_end().to_string())
}

/// The control socket, in the folder only this user can open.
#[cfg(not(windows))]
pub fn socket_path() -> std::io::Result<std::path::PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(|dir| std::path::PathBuf::from(dir).join("sol-control.sock"))
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "XDG_RUNTIME_DIR is not set, so there is nowhere for the control socket",
            )
        })
}

#[cfg(not(windows))]
pub fn request(command: &str) -> std::io::Result<String> {
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixStream,
        time::Duration,
    };

    let mut socket = UnixStream::connect(socket_path()?)?;
    // Longer than Sol waits for its main thread before it replies.
    socket.set_read_timeout(Some(Duration::from_secs(15)))?;
    socket.write_all(format!("{}\n", command.trim()).as_bytes())?;
    let mut reply = String::new();
    BufReader::new(socket).read_line(&mut reply)?;
    Ok(reply.trim_end().to_string())
}
