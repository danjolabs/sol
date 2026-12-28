//! External control: the `sol://` URL scheme and the local pipe behind it,
//! which also serves `sol --sol <command>`. One request per connection: a
//! line with a URL or a bare path, answered by one line of JSON,
//! `{ ok, command, error?, state }`. The commands are in `parse`.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
};

use gpui_kit::{App, AsyncApp};
use serde_json::{Value, json};

use sol_core::{Place, Revision, WindowType};

use super::{Command, Host, control_client::SCHEME};

/// Requests from the pipe thread, each with the channel its reply goes back on.
#[derive(Default)]
pub struct Inbox {
    requests: Mutex<VecDeque<(String, mpsc::Sender<String>)>>,
    signal: Arc<Revision>,
}

/// Runs the requests the pipe thread receives on the main thread.
pub fn spawn_loop(host: std::rc::Rc<Host>, inbox: Arc<Inbox>, cx: &mut App) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut seen = 0;
        loop {
            let pending: Vec<_> = inbox.requests.lock().unwrap().drain(..).collect();
            for (line, reply) in pending {
                let value = cx.update(|cx| execute(&host, &line, cx));
                let _ = reply.send(value.to_string());
            }
            seen = inbox.signal.changed(seen).await;
        }
    })
    .detach();
}

/// Runs one command and returns the reply.
pub fn execute(host: &Host, line: &str, cx: &mut App) -> Value {
    let path = normalize(line);
    let result = parse(host, &path).map(|commands| {
        for command in commands {
            host.handle(command, cx);
        }
    });
    let state = host.state.borrow().snapshot();
    match result {
        Ok(()) => json!({ "ok": true, "command": path, "state": state }),
        Err(error) => {
            host.state
                .borrow_mut()
                .log(format!("control: `{path}`: {error}"));
            json!({ "ok": false, "command": path, "error": error, "state": state })
        }
    }
}

/// `sol://panel/left/toggle?x=1` → `panel/left/toggle`.
fn normalize(line: &str) -> String {
    let mut s = line.trim();
    if super::control_client::is_url(s) {
        s = &s[SCHEME.len() + 1..];
    }
    let s = s.split(['?', '#']).next().unwrap_or("");
    s.trim_matches('/').to_string()
}

fn place(s: &str) -> Result<Place, String> {
    Place::parse(s).ok_or_else(|| format!("unknown place `{s}` (left, right, top or bottom)"))
}

fn parse(host: &Host, path: &str) -> Result<Vec<Command>, String> {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let s = host.state.borrow();
    Ok(match parts.as_slice() {
        ["state"] | [] => vec![],
        ["app", "show"] => vec![Command::ShowMain(None)],
        ["app", "show", page] => vec![Command::ShowMain(Some(page.to_string()))],
        ["app", "quit"] => vec![Command::Quit],
        ["app", "restart"] => vec![Command::Restart],
        ["app", "hide-from-capture", "on"] => vec![Command::SetHideFromCapture(true)],
        ["app", "hide-from-capture", "off"] => vec![Command::SetHideFromCapture(false)],
        ["app", "start-at-sign-in", "on"] => vec![Command::SetStartAtSignIn(true)],
        ["app", "start-at-sign-in", "off"] => vec![Command::SetStartAtSignIn(false)],
        ["panel", which, action] => {
            let place = place(which)?;
            let shown = s.panel(place).shown;
            match *action {
                "toggle" => vec![Command::Toggle(place)],
                "show" if shown => vec![],
                "show" => vec![Command::Summon(place)],
                "hide" => vec![Command::Dismiss(place)],
                "on" => vec![Command::SetPanel(place, true)],
                "off" => vec![Command::SetPanel(place, false)],
                other => return Err(format!("unknown panel action `{other}`")),
            }
        }
        ["panel", which, "pin", "on"] => vec![Command::SetPanelPinned(place(which)?, true)],
        ["panel", which, "pin", "off"] => vec![Command::SetPanelPinned(place(which)?, false)],
        ["tool", id, rest @ ..] => {
            let tool = s.tool(id).ok_or_else(|| format!("unknown tool `{id}`"))?;
            let ready = tool.enabled && tool.loaded;
            let id = id.to_string();
            match rest {
                [] | ["show"] | ["toggle"] if !ready => return Err(format!("tool `{id}` is off")),
                [] | ["show"] => vec![Command::ShowTool(id)],
                ["toggle"] => vec![Command::ToggleTool(id)],
                ["hide"] => vec![Command::HideTool(id)],
                ["activate"] if tool.window_type == WindowType::Normal => {
                    return Err(format!("tool `{id}` has its own window, not a panel"));
                }
                ["activate"] => vec![Command::Activate(id)],
                ["pin", _] if tool.window_type != WindowType::Normal => {
                    return Err(format!(
                        "tool `{id}` is in a panel; only its own window can be pinned"
                    ));
                }
                ["pin", "on"] => vec![Command::SetToolPinned(id, true)],
                ["pin", "off"] => vec![Command::SetToolPinned(id, false)],
                ["window-type", "popup"] => vec![Command::SetToolWindowType(id, WindowType::Popup)],
                ["window-type", "normal"] => {
                    vec![Command::SetToolWindowType(id, WindowType::Normal)]
                }
                ["focus", "on"] => vec![Command::SetToolFocus(id, true)],
                ["focus", "off"] => vec![Command::SetToolFocus(id, false)],
                ["on"] => vec![Command::SetTool(id, true)],
                ["off"] => vec![Command::SetTool(id, false)],
                ["place", which] => {
                    let to = place(which)?;
                    if !tool.places.contains(&to) {
                        return Err(format!("tool `{id}` can't be placed in the {}", to.label()));
                    }
                    vec![Command::SetToolPlace(id, to)]
                }
                _ => return Err(format!("unknown tool action `{}`", rest.join("/"))),
            }
        }
        _ => return Err(format!("unknown command `{path}`")),
    })
}

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::host::control_client::PIPE_NAME;
    use std::time::Duration;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX, ReadFile,
            WriteFile,
        },
        System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
        },
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Creates the pipe and starts its thread. Fails when another instance
    /// already serves it.
    pub fn serve() -> Result<Arc<Inbox>, String> {
        let name = wide(PIPE_NAME);
        let pipe = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                std::ptr::null(),
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            return Err(format!(
                "{PIPE_NAME} is taken (another instance running?), error {}",
                unsafe { GetLastError() }
            ));
        }
        let pipe = pipe as usize;
        let inbox = Arc::new(Inbox::default());
        let shared = inbox.clone();
        std::thread::Builder::new()
            .name("sol-control".into())
            .spawn(move || {
                let pipe = pipe as windows_sys::Win32::Foundation::HANDLE;
                loop {
                    let connected = unsafe { ConnectNamedPipe(pipe, std::ptr::null_mut()) } != 0
                        || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
                    if connected && let Some(line) = read_line(pipe) {
                        let (tx, rx) = mpsc::channel();
                        shared.requests.lock().unwrap().push_back((line, tx));
                        shared.signal.bump();
                        let reply = rx
                            .recv_timeout(Duration::from_secs(10))
                            .unwrap_or_else(|_| r#"{"ok":false,"error":"timed out"}"#.into());
                        write_all(pipe, format!("{reply}\n").as_bytes());
                        unsafe { FlushFileBuffers(pipe) };
                    }
                    unsafe { DisconnectNamedPipe(pipe) };
                }
                #[allow(unreachable_code)]
                unsafe {
                    CloseHandle(pipe)
                };
            })
            .map_err(|e| e.to_string())?;
        Ok(inbox)
    }

    /// Reads up to a newline (or 4 KiB, or the client closing its end).
    fn read_line(pipe: windows_sys::Win32::Foundation::HANDLE) -> Option<String> {
        let mut out = Vec::new();
        let mut buf = [0u8; 512];
        while !out.contains(&b'\n') && out.len() < 4096 {
            let mut read = 0u32;
            let ok = unsafe {
                ReadFile(
                    pipe,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    &mut read,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || read == 0 {
                break;
            }
            out.extend_from_slice(&buf[..read as usize]);
        }
        let line = String::from_utf8_lossy(&out);
        let line = line.lines().next()?.trim();
        (!line.is_empty()).then(|| line.to_string())
    }

    fn write_all(pipe: windows_sys::Win32::Foundation::HANDLE, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let mut written = 0u32;
            let ok = unsafe {
                WriteFile(
                    pipe,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    &mut written,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || written == 0 {
                return;
            }
            bytes = &bytes[written as usize..];
        }
    }

    const KEY: &str = r"Software\Classes\sol";

    /// Points `sol://` (per user, no admin) at the protocol handler
    /// next to the running exe, unless it already does. Returns what it did.
    pub fn register_scheme() -> Result<String, String> {
        use windows_sys::Win32::System::Registry::{
            HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW,
        };
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let handler = exe.with_file_name("sol-url.exe");
        if !handler.exists() {
            return Err(format!(
                "{} not built (`cargo run` builds only the main exe; run `cargo build`)",
                handler.display()
            ));
        }
        let command = format!("\"{}\" \"%1\"", handler.display());
        let command_key = wide(&format!(r"{KEY}\shell\open\command"));

        let mut current = vec![0u16; 1024];
        let mut size = (current.len() * 2) as u32;
        let found = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                command_key.as_ptr(),
                std::ptr::null(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                current.as_mut_ptr().cast(),
                &mut size,
            )
        } == 0;
        if found {
            let len = current.iter().position(|&c| c == 0).unwrap_or(0);
            if String::from_utf16_lossy(&current[..len]) == command {
                return Ok(format!(
                    "{SCHEME}:// already points at {}",
                    handler.display()
                ));
            }
        }
        let set = |key: &str, name: Option<&str>, value: &str| {
            let key = wide(key);
            let name = name.map(wide);
            let value = wide(value);
            let status = unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
                    REG_SZ,
                    value.as_ptr().cast(),
                    (value.len() * 2) as u32,
                )
            };
            if status == 0 {
                Ok(())
            } else {
                Err(format!(
                    "RegSetKeyValueW {key:?}: {status}",
                    key = String::from_utf16_lossy(&key)
                ))
            }
        };
        set(KEY, None, "URL:Sol")?;
        set(KEY, Some("URL Protocol"), "")?;
        set(&format!(r"{KEY}\shell\open\command"), None, &command)?;
        Ok(format!("registered {SCHEME}:// → {}", handler.display()))
    }

    /// Removes the scheme (`sol --unregister-scheme`).
    pub fn unregister_scheme() -> Result<(), String> {
        use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
        let key = wide(KEY);
        match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr()) } {
            0 | 2 => Ok(()), // 2: not found
            status => Err(format!("RegDeleteTreeW: {status}")),
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use crate::host::control_client::socket_path;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        os::unix::net::{UnixListener, UnixStream},
        time::Duration,
    };

    /// Binds the socket and starts its thread. Fails when another instance
    /// already serves it.
    pub fn serve() -> Result<Arc<Inbox>, String> {
        let path = socket_path().map_err(|e| e.to_string())?;
        if UnixStream::connect(&path).is_ok() {
            return Err(format!(
                "{} is taken (another instance running?)",
                path.display()
            ));
        }
        // Nobody answers: left by a Sol that is gone, and in the way of `bind`.
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let inbox = Arc::new(Inbox::default());
        let shared = inbox.clone();
        std::thread::Builder::new()
            .name("sol-control".into())
            .spawn(move || {
                for client in listener.incoming().flatten() {
                    // A client that went away only loses its own reply.
                    let _ = answer(client, &shared);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(inbox)
    }

    /// Reads a line (up to 4 KiB), has the main thread run it and replies.
    fn answer(mut client: UnixStream, inbox: &Inbox) -> std::io::Result<()> {
        // Clients are served one at a time, so a silent one mustn't hold up the rest.
        client.set_read_timeout(Some(Duration::from_secs(2)))?;
        client.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut line = String::new();
        BufReader::new((&client).take(4096)).read_line(&mut line)?;
        let line = line.trim();
        if line.is_empty() {
            return Ok(());
        }
        let (tx, rx) = mpsc::channel();
        inbox
            .requests
            .lock()
            .unwrap()
            .push_back((line.to_string(), tx));
        inbox.signal.bump();
        let reply = rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| r#"{"ok":false,"error":"timed out"}"#.into());
        client.write_all(format!("{reply}\n").as_bytes())
    }

    pub fn register_scheme() -> Result<String, String> {
        Err("URL scheme registration is Windows-only".into())
    }
    pub fn unregister_scheme() -> Result<(), String> {
        Ok(())
    }
}

pub use imp::{register_scheme, serve, unregister_scheme};
