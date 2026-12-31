//! Win32 pieces: the "win" thread (global hotkeys and the tray icon, both
//! delivered through its message loop), foreground save/restore and panel
//! placement. Everything is a no-op (or `None`) off Windows.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicIsize, AtomicUsize, Ordering},
    },
};

use sol_core::Revision;

use super::native::NativeHandle;

/// Presses waiting for the main thread, and a wake-up for it.
#[derive(Default)]
pub struct Hotkey {
    pub pending: AtomicUsize,
    pub signal: Arc<Revision>,
}

/// A change to the registered hotkeys, run on the win thread (only the thread
/// that registered a hotkey can unregister it).
enum HotkeyRequest {
    /// Registers the slot's first free chord of `candidates` in place of its
    /// current one; with none free, keeps the current one. No candidates: none.
    Bind {
        slot: usize,
        candidates: Vec<Chord>,
        reply: std::sync::mpsc::Sender<Result<Option<Chord>, String>>,
    },
    /// Unregisters every chord, or registers them again, so they reach Sol's
    /// own windows while a new one is being recorded.
    Pause(bool),
}

static HOTKEY_REQUESTS: Mutex<Vec<HotkeyRequest>> = Mutex::new(Vec::new());

/// What was picked from the tray icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    /// Left click, or "Open Sol".
    Open,
    Settings,
    /// "Update to x.y.z", shown while a newer release is out.
    Update,
    Quit,
}

/// Tray picks waiting for the main thread, and a wake-up for it.
#[derive(Default)]
pub struct Tray {
    pub actions: Mutex<VecDeque<TrayAction>>,
    pub signal: Arc<Revision>,
}

/// The tray's queue, for the window procedure (which has no other way in).
static TRAY: OnceLock<Arc<Tray>> = OnceLock::new();
/// The hidden window that owns the tray icon.
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
/// The newer release's version, offered in the tray menu.
static TRAY_UPDATE: Mutex<Option<String>> = Mutex::new(None);

pub fn set_tray_update(version: Option<String>) {
    *TRAY_UPDATE.lock().unwrap() = version;
}

#[allow(dead_code)]
fn push_tray(action: TrayAction) {
    if let Some(tray) = TRAY.get() {
        tray.actions.lock().unwrap().push_back(action);
        tray.signal.bump();
    }
}

const MOD_ALT: u32 = 0x1;
const MOD_CONTROL: u32 = 0x2;
const MOD_SHIFT: u32 = 0x4;
const MOD_WIN: u32 = 0x8;

/// A global hotkey chord, e.g. `Ctrl+Alt+H`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chord {
    pub modifiers: u32,
    pub vk: u32,
    pub label: String,
}

impl Chord {
    /// Parses `Ctrl+Alt+H`, `Ctrl+Shift+Space`, `Win+Alt+F5`, … At least one
    /// modifier is required.
    pub fn parse(s: &str) -> Result<Chord, String> {
        let mut modifiers = 0;
        let mut vk = None;
        for part in s.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => modifiers |= MOD_CONTROL,
                "alt" => modifiers |= MOD_ALT,
                "shift" => modifiers |= MOD_SHIFT,
                "win" | "super" | "meta" => modifiers |= MOD_WIN,
                "" => return Err(format!("`{s}`: empty key")),
                key => {
                    if vk.is_some() {
                        return Err(format!("`{s}`: more than one key"));
                    }
                    vk = Some(vk_of(key).ok_or_else(|| format!("`{s}`: unknown key `{part}`"))?);
                }
            }
        }
        let vk = vk.ok_or_else(|| format!("`{s}`: no key"))?;
        if modifiers == 0 {
            return Err(format!("`{s}`: needs a modifier"));
        }
        Ok(Chord {
            modifiers,
            vk,
            label: s.trim().to_string(),
        })
    }
}

fn vk_of(key: &str) -> Option<u32> {
    let b = key.as_bytes();
    if b.len() == 1 && b[0].is_ascii_alphanumeric() {
        return Some(b[0].to_ascii_uppercase() as u32);
    }
    if let Some(n) = key
        .strip_prefix('f')
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Some(0x6F + n); // VK_F1 = 0x70
    }
    Some(match key {
        "space" => 0x20,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "`" | "backquote" => 0xC0,
        ";" => 0xBA,
        "," => 0xBC,
        "." => 0xBE,
        "/" => 0xBF,
        "[" => 0xDB,
        "]" => 0xDD,
        _ => return None,
    })
}

/// A window's outer rectangle, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::{ffi::c_void, mem::zeroed};
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::{AttachThreadInput, GetCurrentThreadId},
        },
        UI::{
            Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey},
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
                DispatchMessageW, GetCursorPos, GetForegroundWindow, GetMessageW,
                GetWindowThreadProcessId, HWND_TOPMOST, IDI_APPLICATION, IsIconic, IsWindow,
                LoadIconW, MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostThreadMessageW,
                RegisterClassW, RegisterWindowMessageW, SW_HIDE, SW_RESTORE, SWP_NOACTIVATE,
                SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos,
                ShowWindow, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
                TranslateMessage, WM_APP, WM_CONTEXTMENU, WM_HOTKEY, WM_LBUTTONUP, WM_NULL,
                WM_RBUTTONUP, WNDCLASSW,
            },
        },
    };

    /// The tray icon's callback message, and its id.
    const WM_TRAY: u32 = WM_APP + 1;
    /// Posted to the win thread when `HOTKEY_REQUESTS` has work.
    const WM_HOTKEY_REQUEST: u32 = WM_APP + 2;
    static WIN_THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn register(slot: usize, chord: &Chord) -> bool {
        unsafe {
            RegisterHotKey(
                std::ptr::null_mut(),
                slot as i32 + 1,
                chord.modifiers | MOD_NOREPEAT,
                chord.vk,
            ) != 0
        }
    }

    fn unregister(slot: usize) {
        unsafe {
            UnregisterHotKey(std::ptr::null_mut(), slot as i32 + 1);
        }
    }

    fn post(request: HotkeyRequest) -> bool {
        HOTKEY_REQUESTS.lock().unwrap().push(request);
        let thread = WIN_THREAD.load(Ordering::Acquire);
        thread != 0 && unsafe { PostThreadMessageW(thread, WM_HOTKEY_REQUEST, 0, 0) } != 0
    }

    /// Gives a hotkey slot the first free chord of `candidates` (none: no
    /// hotkey). Keeps its current chord if none is free.
    pub fn rebind(slot: usize, candidates: Vec<Chord>) -> Result<Option<Chord>, String> {
        let (reply, answer) = std::sync::mpsc::channel();
        if !post(HotkeyRequest::Bind {
            slot,
            candidates,
            reply,
        }) {
            return Err("the hotkey thread isn't running".into());
        }
        answer
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap_or_else(|_| Err("the hotkey thread didn't answer".into()))
    }

    pub fn pause_hotkeys(paused: bool) {
        post(HotkeyRequest::Pause(paused));
    }

    /// Runs the queued hotkey requests. `current` is each slot's chord.
    fn run_hotkey_requests(current: &mut [Option<Chord>], paused: &mut bool) {
        let requests: Vec<HotkeyRequest> = std::mem::take(&mut *HOTKEY_REQUESTS.lock().unwrap());
        for request in requests {
            match request {
                HotkeyRequest::Pause(pause) if pause != *paused => {
                    *paused = pause;
                    for (slot, chord) in current.iter().enumerate() {
                        match chord {
                            Some(chord) if !pause => {
                                register(slot, chord);
                            }
                            Some(_) => unregister(slot),
                            None => {}
                        }
                    }
                }
                HotkeyRequest::Pause(_) => {}
                HotkeyRequest::Bind {
                    slot,
                    candidates,
                    reply,
                } => {
                    let Some(old) = current.get(slot).cloned() else {
                        let _ = reply.send(Err(format!("no hotkey slot {slot}")));
                        continue;
                    };
                    if !*paused && old.is_some() {
                        unregister(slot);
                    }
                    let result = if candidates.is_empty() {
                        Ok(None)
                    } else if *paused {
                        Ok(candidates.first().cloned())
                    } else {
                        candidates
                            .iter()
                            .find(|c| register(slot, c))
                            .cloned()
                            .map(Some)
                            .ok_or_else(|| {
                                let tried: Vec<&str> =
                                    candidates.iter().map(|c| c.label.as_str()).collect();
                                format!("{} taken by another app", tried.join(", "))
                            })
                    };
                    match &result {
                        Ok(chord) => current[slot] = chord.clone(),
                        Err(_) => {
                            if let Some(old) = &old
                                && !*paused
                            {
                                register(slot, old);
                            }
                        }
                    }
                    let _ = reply.send(result);
                }
            }
        }
    }
    const TRAY_ID: u32 = 1;
    const MENU_OPEN: usize = 1;
    const MENU_SETTINGS: usize = 2;
    const MENU_QUIT: usize = 3;
    const MENU_UPDATE: usize = 4;
    /// Broadcast when Explorer (and so the taskbar) restarts: the icon must be added again.
    static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn icon_data(h: HWND) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = h;
        nid.uID = TRAY_ID;
        nid
    }

    fn add_tray_icon(h: HWND) {
        let mut nid = icon_data(h);
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        // Placeholder: the stock application icon.
        nid.hIcon = unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) };
        for (slot, c) in nid.szTip.iter_mut().zip(sol_identity::NAME.encode_utf16()) {
            *slot = c;
        }
        unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
    }

    /// Removes the tray icon (on quit; otherwise it lingers until hovered).
    pub fn remove_tray() {
        let h = TRAY_HWND.load(Ordering::Relaxed);
        if h != 0 {
            let nid = icon_data(hwnd(h));
            unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
        }
    }

    fn show_tray_menu(h: HWND) {
        unsafe {
            let menu = CreatePopupMenu();
            let name = sol_identity::NAME;
            let (open, settings, quit) = (
                wide(&format!("Open {name}")),
                wide("Settings"),
                wide(&format!("Quit {name}")),
            );
            AppendMenuW(menu, MF_STRING, MENU_OPEN, open.as_ptr());
            AppendMenuW(menu, MF_STRING, MENU_SETTINGS, settings.as_ptr());
            if let Some(version) = TRAY_UPDATE.lock().unwrap().clone() {
                let update = wide(&format!("Update to {version}"));
                AppendMenuW(menu, MF_STRING, MENU_UPDATE, update.as_ptr());
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(menu, MF_STRING, MENU_QUIT, quit.as_ptr());
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            // Without these two, the menu doesn't close when you click elsewhere.
            SetForegroundWindow(h);
            let picked = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                p.x,
                p.y,
                0,
                h,
                std::ptr::null(),
            );
            PostMessageW(h, WM_NULL, 0, 0);
            DestroyMenu(menu);
            match picked as usize {
                MENU_OPEN => push_tray(TrayAction::Open),
                MENU_SETTINGS => push_tray(TrayAction::Settings),
                MENU_UPDATE => push_tray(TrayAction::Update),
                MENU_QUIT => push_tray(TrayAction::Quit),
                _ => {}
            }
        }
    }

    unsafe extern "system" fn tray_proc(
        h: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_TRAY {
            match (lparam as u32) & 0xFFFF {
                WM_LBUTTONUP => push_tray(TrayAction::Open),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_tray_menu(h),
                _ => {}
            }
            return 0;
        }
        let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
        if taskbar_created != 0 && msg == taskbar_created {
            add_tray_icon(h);
            return 0;
        }
        unsafe { DefWindowProcW(h, msg, wparam, lparam) }
    }

    /// A hidden top-level window for the tray icon's messages (not message-only:
    /// those don't get the TaskbarCreated broadcast).
    fn create_tray(tray: Arc<Tray>) {
        let _ = TRAY.set(tray);
        unsafe {
            TASKBAR_CREATED.store(
                RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                Ordering::Relaxed,
            );
            let instance = GetModuleHandleW(std::ptr::null());
            let class = wide("SolTray");
            let mut wc: WNDCLASSW = zeroed();
            wc.lpfnWndProc = Some(tray_proc);
            wc.hInstance = instance;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            let title = wide(sol_identity::NAME);
            let h = CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if h.is_null() {
                eprintln!("sol: could not create the tray window");
                return;
            }
            TRAY_HWND.store(h as isize, Ordering::Relaxed);
            add_tray_icon(h);
        }
    }

    fn hwnd(h: NativeHandle) -> HWND {
        h as *mut c_void
    }

    /// Starts the win thread: the tray icon, and the hotkeys. Each slot gets the
    /// first of its candidate chords that Windows lets us register (hotkey id =
    /// slot index + 1). Returns once registration is done: per slot, the chord
    /// or why none.
    pub fn spawn_win_thread(
        slots: Vec<(Vec<Chord>, Arc<Hotkey>)>,
        tray: Arc<Tray>,
    ) -> Vec<Result<Chord, String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let count = slots.len();
        std::thread::Builder::new()
            .name("sol-hotkey".into())
            .spawn(move || {
                WIN_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
                // Registered with a null HWND, WM_HOTKEY goes to *this* thread's queue.
                let results: Vec<Result<Chord, String>> = slots
                    .iter()
                    .enumerate()
                    .map(|(i, (candidates, _))| {
                        if candidates.is_empty() {
                            return Err("no hotkey set".into());
                        }
                        candidates
                            .iter()
                            .find(|c| register(i, c))
                            .cloned()
                            .ok_or_else(|| {
                                let tried: Vec<&str> =
                                    candidates.iter().map(|c| c.label.as_str()).collect();
                                format!("{} taken by another app", tried.join(", "))
                            })
                    })
                    .collect();
                let mut current: Vec<Option<Chord>> =
                    results.iter().map(|r| r.as_ref().ok().cloned()).collect();
                let mut paused = false;
                let _ = tx.send(results);
                create_tray(tray);

                let mut msg: MSG = unsafe { zeroed() };
                while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
                    if msg.message == WM_HOTKEY_REQUEST && msg.hwnd.is_null() {
                        run_hotkey_requests(&mut current, &mut paused);
                        continue;
                    }
                    if msg.message == WM_HOTKEY {
                        if let Some((_, shared)) = slots.get(msg.wParam.wrapping_sub(1)) {
                            shared.pending.fetch_add(1, Ordering::AcqRel);
                            shared.signal.bump();
                        }
                        continue;
                    }
                    // The tray window's messages.
                    unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            })
            .expect("spawn hotkey thread");
        rx.recv()
            .unwrap_or_else(|_| vec![Err("hotkey thread failed".into()); count])
    }

    pub fn foreground() -> Option<NativeHandle> {
        let fg = unsafe { GetForegroundWindow() };
        (!fg.is_null()).then_some(fg as NativeHandle)
    }

    pub fn is_window(h: NativeHandle) -> bool {
        unsafe { IsWindow(hwnd(h)) != 0 }
    }

    pub fn is_minimized(h: NativeHandle) -> bool {
        unsafe { IsIconic(hwnd(h)) != 0 }
    }

    /// Makes `h` the foreground window. GPUI's `activate_window` can't take
    /// the foreground from another process, so this calls Win32 directly,
    /// with the `AttachThreadInput` workaround when the foreground lock refuses.
    pub fn bring_to_front(h: NativeHandle) -> bool {
        unsafe {
            if SetForegroundWindow(hwnd(h)) != 0 && GetForegroundWindow() == hwnd(h) {
                return true;
            }
            let fg = GetForegroundWindow();
            let fg_thread = GetWindowThreadProcessId(fg, std::ptr::null_mut());
            let me = GetCurrentThreadId();
            if fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, 1) != 0 {
                SetForegroundWindow(hwnd(h));
                AttachThreadInput(me, fg_thread, 0);
            }
            GetForegroundWindow() == hwnd(h)
        }
    }

    /// Shows the window on top. With `activate`, also makes it foreground.
    pub fn show(h: NativeHandle, activate: bool) {
        unsafe {
            SetWindowPos(
                hwnd(h),
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_SHOWWINDOW
                    | if activate { 0 } else { SWP_NOACTIVATE },
            );
        }
        if activate {
            bring_to_front(h);
        }
    }

    pub fn hide(h: NativeHandle) {
        unsafe {
            ShowWindow(hwnd(h), SW_HIDE);
        }
    }

    pub fn open_folder(path: &std::path::Path) -> std::io::Result<()> {
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()
            .map(|_| ())
    }

    pub fn is_visible(h: NativeHandle) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
        unsafe { IsWindowVisible(hwnd(h)) != 0 }
    }

    /// Shows an ordinary (not topmost) window above the others, restored if
    /// minimized and moved back onto a display if none shows it. With
    /// `activate`, also makes it foreground.
    pub fn show_window(h: NativeHandle, activate: bool, maximize: bool) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_TOP, SW_SHOWMAXIMIZED};
        restore(h);
        ensure_on_screen(h);
        unsafe {
            if maximize && activate {
                ShowWindow(hwnd(h), SW_SHOWMAXIMIZED);
            } else if maximize {
                show_maximized_inactive(h);
            } else {
                SetWindowPos(
                    hwnd(h),
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE
                        | SWP_NOSIZE
                        | SWP_SHOWWINDOW
                        | if activate { 0 } else { SWP_NOACTIVATE },
                );
            }
        }
        if activate {
            bring_to_front(h);
        }
    }

    /// Every ShowWindow command that maximizes also activates, so this
    /// maximizes the hidden window by hand: the maximized style, then the
    /// rect Windows gives a maximized window (the work area grown by the
    /// resize frame, which GPUI's frame takes back off), shown without
    /// activating. The restored rect stays as it was: Windows doesn't record
    /// it while the window has the maximized style.
    fn show_maximized_inactive(h: NativeHandle) {
        use windows_sys::Win32::{
            Graphics::Gdi::{
                GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
            },
            UI::{
                HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
                WindowsAndMessaging::{
                    GWL_STYLE, GetWindowLongPtrW, HWND_TOP, SM_CXPADDEDBORDER, SM_CXSIZEFRAME,
                    SM_CYSIZEFRAME, SWP_FRAMECHANGED, SetWindowLongPtrW, WS_MAXIMIZE,
                },
            },
        };
        unsafe {
            let mut info: MONITORINFO = zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(
                MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST),
                &mut info,
            ) == 0
            {
                return;
            }
            let dpi = GetDpiForWindow(hwnd(h));
            let padding = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            let fx = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + padding;
            let fy = GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + padding;
            let a = info.rcWork;
            let style = GetWindowLongPtrW(hwnd(h), GWL_STYLE);
            SetWindowLongPtrW(hwnd(h), GWL_STYLE, style | WS_MAXIMIZE as isize);
            SetWindowPos(
                hwnd(h),
                HWND_TOP,
                a.left - fx,
                a.top - fy,
                a.right - a.left + 2 * fx,
                a.bottom - a.top + 2 * fy,
                SWP_FRAMECHANGED | SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
        }
    }

    /// Moves a window that no display shows (one was unplugged while it was
    /// hidden) into the nearest display's work area, shrinking it to fit.
    fn ensure_on_screen(h: NativeHandle) {
        use windows_sys::Win32::{
            Graphics::Gdi::{
                GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO,
                MonitorFromWindow,
            },
            UI::WindowsAndMessaging::SWP_NOZORDER,
        };
        unsafe {
            if !MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONULL).is_null() {
                return;
            }
            let mut info: MONITORINFO = zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            let Some(r) = rect(h) else { return };
            if GetMonitorInfoW(
                MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST),
                &mut info,
            ) == 0
            {
                return;
            }
            let a = info.rcWork;
            let width = (r.right - r.left).min(a.right - a.left);
            let height = (r.bottom - r.top).min(a.bottom - a.top);
            let x = r.left.clamp(a.left, a.right - width);
            let y = r.top.clamp(a.top, a.bottom - height);
            SetWindowPos(
                hwnd(h),
                std::ptr::null_mut(),
                x,
                y,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    /// Restores a minimized window (no-op otherwise).
    pub fn restore(h: NativeHandle) {
        if is_minimized(h) {
            unsafe {
                ShowWindow(hwnd(h), SW_RESTORE);
            }
        }
    }

    /// The work area (screen minus taskbar) of the window's monitor, in
    /// physical pixels, and the window's DPI scale.
    pub fn work_area(h: NativeHandle) -> Option<(Rect, f32)> {
        use windows_sys::Win32::{
            Graphics::Gdi::{
                GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
            },
            UI::HiDpi::GetDpiForWindow,
        };
        unsafe {
            let mut info: MONITORINFO = zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(
                MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST),
                &mut info,
            ) == 0
            {
                return None;
            }
            let a = info.rcWork;
            let scale = GetDpiForWindow(hwnd(h)).max(96) as f32 / 96.;
            Some((
                Rect {
                    left: a.left,
                    top: a.top,
                    right: a.right,
                    bottom: a.bottom,
                },
                scale,
            ))
        }
    }

    /// Keeps the window above all others that aren't topmost, or lets it go.
    pub fn set_topmost(h: NativeHandle, on: bool) {
        use windows_sys::Win32::UI::WindowsAndMessaging::HWND_NOTOPMOST;
        unsafe {
            SetWindowPos(
                hwnd(h),
                if on { HWND_TOPMOST } else { HWND_NOTOPMOST },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// Moves and sizes the window (physical pixels), keeping it topmost and
    /// without showing or activating it.
    pub fn set_rect(h: NativeHandle, r: Rect) {
        unsafe {
            SetWindowPos(
                hwnd(h),
                HWND_TOPMOST,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE,
            );
        }
    }

    /// Draws the window at `alpha`, or (`None`) opaque and clickable again.
    pub fn set_alpha(h: NativeHandle, alpha: Option<u8>) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SetLayeredWindowAttributes,
            SetWindowLongPtrW, WS_EX_LAYERED, WS_EX_TRANSPARENT,
        };
        unsafe {
            let ex = GetWindowLongPtrW(hwnd(h), GWL_EXSTYLE) as u32;
            match alpha {
                Some(alpha) => {
                    let ex = ex | WS_EX_LAYERED;
                    SetWindowLongPtrW(hwnd(h), GWL_EXSTYLE, ex as isize);
                    SetLayeredWindowAttributes(hwnd(h), 0, alpha, LWA_ALPHA);
                }
                None => {
                    let ex = ex & !(WS_EX_LAYERED | WS_EX_TRANSPARENT);
                    SetWindowLongPtrW(hwnd(h), GWL_EXSTYLE, ex as isize);
                }
            }
        }
    }

    /// For a window drawn at an alpha: whether clicks go through it. Windows passes the
    /// pointer through `WS_EX_TRANSPARENT` only on a layered window.
    pub fn set_click_through(h: NativeHandle, on: bool) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_TRANSPARENT,
        };
        unsafe {
            let ex = GetWindowLongPtrW(hwnd(h), GWL_EXSTYLE) as u32;
            let want = if on {
                ex | WS_EX_TRANSPARENT
            } else {
                ex & !WS_EX_TRANSPARENT
            };
            if want != ex {
                SetWindowLongPtrW(hwnd(h), GWL_EXSTYLE, want as isize);
            }
        }
    }

    /// Keeps a click on the window from making it the active one.
    pub fn never_activate(h: NativeHandle) {
        use windows_sys::Win32::UI::{
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::{MA_NOACTIVATE, WM_MOUSEACTIVATE},
        };
        // GPUI answers this message itself, always with "activate".
        unsafe extern "system" fn answer(
            h: HWND,
            message: u32,
            wparam: WPARAM,
            lparam: LPARAM,
            _id: usize,
            _data: usize,
        ) -> LRESULT {
            if message == WM_MOUSEACTIVATE {
                return MA_NOACTIVATE as LRESULT;
            }
            unsafe { DefSubclassProc(h, message, wparam, lparam) }
        }
        unsafe {
            SetWindowSubclass(hwnd(h), Some(answer), 1, 0);
        }
    }

    /// Whether an app, a game or a presentation fills the screen.
    pub fn full_screen() -> bool {
        use windows_sys::Win32::UI::Shell::{
            QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
            SHQueryUserNotificationState,
        };
        let mut state = 0;
        let result = unsafe { SHQueryUserNotificationState(&mut state) };
        result == 0
            && matches!(
                state,
                QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
            )
    }

    /// The cursor's screen position in physical pixels.
    pub fn cursor_pos() -> Option<(i32, i32)> {
        use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
        let mut p = POINT { x: 0, y: 0 };
        (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
    }

    pub fn rect(h: NativeHandle) -> Option<Rect> {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
        let mut r: RECT = unsafe { zeroed() };
        (unsafe { GetWindowRect(hwnd(h), &mut r) } != 0).then_some(Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        })
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn spawn_win_thread(
        slots: Vec<(Vec<Chord>, Arc<Hotkey>)>,
        _tray: Arc<Tray>,
    ) -> Vec<Result<Chord, String>> {
        let _ = &TRAY_HWND;
        vec![Err("global hotkeys are Windows-only".into()); slots.len()]
    }
    pub fn remove_tray() {}
    pub fn rebind(_: usize, _: Vec<Chord>) -> Result<Option<Chord>, String> {
        let _ = &HOTKEY_REQUESTS;
        Err("global hotkeys are Windows-only".into())
    }
    pub fn pause_hotkeys(_: bool) {}
    pub fn foreground() -> Option<NativeHandle> {
        None
    }
    pub fn is_window(_: NativeHandle) -> bool {
        false
    }
    pub fn is_minimized(_: NativeHandle) -> bool {
        false
    }
    pub fn bring_to_front(_: NativeHandle) -> bool {
        false
    }
    pub fn show(_: NativeHandle, _: bool) {}
    pub fn hide(_: NativeHandle) {}
    pub fn open_folder(_: &std::path::Path) -> std::io::Result<()> {
        Err(std::io::Error::other("opening a folder is Windows-only"))
    }
    pub fn is_visible(_: NativeHandle) -> bool {
        false
    }
    pub fn show_window(_: NativeHandle, _: bool, _: bool) {}
    pub fn restore(_: NativeHandle) {}
    pub fn work_area(_: NativeHandle) -> Option<(Rect, f32)> {
        None
    }
    pub fn set_rect(_: NativeHandle, _: Rect) {}
    pub fn set_topmost(_: NativeHandle, _: bool) {}
    pub fn set_alpha(_: NativeHandle, _: Option<u8>) {}
    pub fn set_click_through(_: NativeHandle, _: bool) {}
    pub fn never_activate(_: NativeHandle) {}
    pub fn full_screen() -> bool {
        false
    }
    pub fn cursor_pos() -> Option<(i32, i32)> {
        None
    }
    #[allow(dead_code)]
    pub fn rect(_: NativeHandle) -> Option<Rect> {
        None
    }
}

pub use imp::*;
