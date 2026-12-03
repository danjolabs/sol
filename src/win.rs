//! Win32 pieces of the panels: the global hotkey thread (which also tracks the
//! last foreground window of other apps), foreground save/restore and
//! placement. Everything is a no-op (or `None`) off Windows.
//!
//! Why raw `RegisterHotKey` and not the `global-hotkey` crate: gpui-kit-playground
//! `docs/sol-spike/decisions.md`.

use std::sync::{
    Arc,
    atomic::{AtomicIsize, AtomicUsize, Ordering},
};

use crate::{native::NativeHandle, revision::Revision};

/// Presses waiting for the main thread, and a wake-up for it.
#[derive(Default)]
pub struct Hotkey {
    pub pending: AtomicUsize,
    pub signal: Arc<Revision>,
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
        Ok(Chord { modifiers, vk, label: s.trim().to_string() })
    }
}

fn vk_of(key: &str) -> Option<u32> {
    let b = key.as_bytes();
    if b.len() == 1 && b[0].is_ascii_alphanumeric() {
        return Some(b[0].to_ascii_uppercase() as u32);
    }
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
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

/// The window of another app that was last in the foreground (set by the
/// hotkey thread's foreground hook). Used as "what to go back to" when the
/// panel was activated by a click rather than a hotkey.
static LAST_EXTERNAL: AtomicIsize = AtomicIsize::new(0);

pub fn last_external() -> Option<NativeHandle> {
    let h = LAST_EXTERNAL.load(Ordering::Relaxed);
    (h != 0 && is_window(h)).then_some(h)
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
        Foundation::{HWND, RECT},
        System::Threading::{AttachThreadInput, GetCurrentThreadId},
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook},
            Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey},
            WindowsAndMessaging::{
                EVENT_SYSTEM_FOREGROUND, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, HWND_TOPMOST,
                IsIconic, IsWindow, MSG, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
                SetForegroundWindow, SetWindowPos, ShowWindow, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
                WM_HOTKEY,
            },
        },
    };

    fn hwnd(h: NativeHandle) -> HWND {
        h as *mut c_void
    }

    unsafe extern "system" fn on_foreground(
        _hook: HWINEVENTHOOK,
        _event: u32,
        h: HWND,
        id_object: i32,
        _id_child: i32,
        _thread: u32,
        _time: u32,
    ) {
        // OBJID_WINDOW = 0. Our own windows are skipped by WINEVENT_SKIPOWNPROCESS.
        if id_object == 0 && !h.is_null() {
            LAST_EXTERNAL.store(h as isize, Ordering::Relaxed);
        }
    }

    /// Starts the hotkey thread. Each slot gets the first of its candidate
    /// chords that Windows lets us register (hotkey id = slot index + 1).
    /// Returns once registration is done: per slot, the chord or why none.
    pub fn spawn_hotkeys(slots: Vec<(Vec<Chord>, Arc<Hotkey>)>) -> Vec<Result<Chord, String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let count = slots.len();
        std::thread::Builder::new()
            .name("sol-hotkey".into())
            .spawn(move || {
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
                            .find(|c| unsafe {
                                RegisterHotKey(std::ptr::null_mut(), i as i32 + 1, c.modifiers | MOD_NOREPEAT, c.vk) != 0
                            })
                            .cloned()
                            .ok_or_else(|| {
                                let tried: Vec<&str> = candidates.iter().map(|c| c.label.as_str()).collect();
                                format!("{} taken by another app", tried.join(", "))
                            })
                    })
                    .collect();
                let _ = tx.send(results);

                let fg = unsafe { GetForegroundWindow() };
                LAST_EXTERNAL.store(fg as isize, Ordering::Relaxed);
                // Out-of-context hooks are delivered through this thread's message loop.
                unsafe {
                    SetWinEventHook(
                        EVENT_SYSTEM_FOREGROUND,
                        EVENT_SYSTEM_FOREGROUND,
                        std::ptr::null_mut(),
                        Some(on_foreground),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    );
                }

                let mut msg: MSG = unsafe { zeroed() };
                while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
                    if msg.message == WM_HOTKEY
                        && let Some((_, shared)) = slots.get(msg.wParam.wrapping_sub(1))
                    {
                        shared.pending.fetch_add(1, Ordering::AcqRel);
                        shared.signal.bump();
                    }
                }
            })
            .expect("spawn hotkey thread");
        rx.recv().unwrap_or_else(|_| vec![Err("hotkey thread failed".into()); count])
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
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | if activate { 0 } else { SWP_NOACTIVATE },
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

    /// The work area (screen minus taskbar) of the window's monitor, in
    /// physical pixels, and the window's DPI scale.
    pub fn work_area(h: NativeHandle) -> Option<(Rect, f32)> {
        use windows_sys::Win32::{
            Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
            UI::HiDpi::GetDpiForWindow,
        };
        unsafe {
            let mut info: MONITORINFO = zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
                return None;
            }
            let a = info.rcWork;
            let scale = GetDpiForWindow(hwnd(h)).max(96) as f32 / 96.;
            Some((Rect { left: a.left, top: a.top, right: a.right, bottom: a.bottom }, scale))
        }
    }

    /// Moves and sizes the window (physical pixels), keeping it topmost and
    /// without showing or activating it.
    pub fn set_rect(h: NativeHandle, r: Rect) {
        unsafe {
            SetWindowPos(hwnd(h), HWND_TOPMOST, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE);
        }
    }

    /// The cursor's screen position in physical pixels.
    pub fn cursor_pos() -> Option<(i32, i32)> {
        use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
        let mut p = POINT { x: 0, y: 0 };
        (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
    }

    #[allow(dead_code)]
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
    pub fn spawn_hotkeys(slots: Vec<(Vec<Chord>, Arc<Hotkey>)>) -> Vec<Result<Chord, String>> {
        vec![Err("global hotkeys are Windows-only for now".into()); slots.len()]
    }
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
    pub fn work_area(_: NativeHandle) -> Option<(Rect, f32)> {
        None
    }
    pub fn set_rect(_: NativeHandle, _: Rect) {}
    pub fn cursor_pos() -> Option<(i32, i32)> {
        None
    }
    #[allow(dead_code)]
    pub fn rect(_: NativeHandle) -> Option<Rect> {
        None
    }
}

pub use imp::*;
