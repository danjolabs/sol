//! Native window plumbing: the HWND behind a GPUI window, frame removal,
//! foreground-fullscreen detection and the chime. No-ops off Windows.

use gpui_shell::gpui::Window;

/// Opaque native window id (HWND on Windows).
pub type NativeHandle = isize;

#[cfg(windows)]
mod imp {
    use super::NativeHandle;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::{ffi::c_void, mem::zeroed};
    use windows_sys::Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
            DwmSetWindowAttribute,
        },
        Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
        System::Diagnostics::Debug::MessageBeep,
        UI::{
            Shell::{QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState},
            WindowsAndMessaging::{
                GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetClientRect, GetForegroundWindow, GetShellWindow,
                GetWindowLongPtrW, GetWindowRect, MB_ICONASTERISK, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER,
                SetWindowLongPtrW, SetWindowPos, WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_EX_WINDOWEDGE, WS_POPUP,
                WS_THICKFRAME,
            },
        },
    };

    pub fn native_handle(window: &gpui_shell::gpui::Window) -> Option<NativeHandle> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        }
    }

    fn hwnd(h: NativeHandle) -> HWND {
        h as *mut c_void
    }

    fn is_desktop(fg: HWND) -> bool {
        if fg == unsafe { GetShellWindow() } {
            return true;
        }
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(fg, buf.as_mut_ptr(), buf.len() as i32) };
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd")
    }

    /// Whether a fullscreen app (game, video, presentation) is in front.
    pub fn foreground_is_fullscreen(own: NativeHandle) -> bool {
        unsafe {
            let mut state = 0;
            if SHQueryUserNotificationState(&mut state) == 0
                && matches!(state, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
            {
                return true;
            }
            // Fallback: a borderless window covering its whole monitor (browser F11, many games).
            let fg = GetForegroundWindow();
            if fg.is_null() || fg == hwnd(own) || is_desktop(fg) {
                return false;
            }
            let mut rect: RECT = zeroed();
            if GetWindowRect(fg, &mut rect) == 0 {
                return false;
            }
            let mut info: MONITORINFO = zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
                return false;
            }
            let m = info.rcMonitor;
            rect.left <= m.left && rect.top <= m.top && rect.right >= m.right && rect.bottom >= m.bottom
        }
    }

    /// GPUI's `WindowKind::PopUp` window gets `WS_CAPTION` from Windows, leaving
    /// an unpainted frame and rounded corners. This turns it into a frameless
    /// `WS_POPUP` the exact size of what GPUI draws.
    pub fn make_borderless(own: NativeHandle) {
        let h = hwnd(own);
        unsafe {
            let mut client: RECT = zeroed();
            GetClientRect(h, &mut client);
            let mut origin = POINT { x: 0, y: 0 };
            ClientToScreen(h, &mut origin);

            let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
            let style = (style & !(WS_CAPTION | WS_THICKFRAME | WS_BORDER | WS_DLGFRAME)) | WS_POPUP;
            SetWindowLongPtrW(h, GWL_STYLE, style as isize);
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & !WS_EX_WINDOWEDGE;
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex as isize);
            SetWindowPos(
                h,
                std::ptr::null_mut(),
                origin.x,
                origin.y,
                client.right - client.left,
                client.bottom - client.top,
                SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
            );

            let corners = DWMWCP_DONOTROUND;
            DwmSetWindowAttribute(
                h,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&raw const corners).cast(),
                size_of_val(&corners) as u32,
            );
            let border = DWMWA_COLOR_NONE;
            DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR as u32, (&raw const border).cast(), size_of_val(&border) as u32);
        }
    }

    pub fn chime() {
        unsafe {
            MessageBeep(MB_ICONASTERISK);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::NativeHandle;
    pub fn native_handle(_: &gpui_shell::gpui::Window) -> Option<NativeHandle> {
        None
    }
    pub fn foreground_is_fullscreen(_: NativeHandle) -> bool {
        false
    }
    pub fn make_borderless(_: NativeHandle) {}
    pub fn chime() {}
}

pub fn native_handle(window: &Window) -> Option<NativeHandle> {
    imp::native_handle(window)
}
pub use imp::{chime, foreground_is_fullscreen, make_borderless};
