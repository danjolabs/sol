//! Native window plumbing: the HWND behind a GPUI window, frame removal,
//! and the chime. No-ops off Windows.

use gpui_kit::Window;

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
            DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE,
            DWMWCP_DONOTROUND, DwmSetWindowAttribute,
        },
        Graphics::Gdi::ClientToScreen,
        System::Diagnostics::Debug::MessageBeep,
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetClientRect, GetWindowLongPtrW, MB_ICONASTERISK,
            SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowDisplayAffinity,
            SetWindowLongPtrW, SetWindowPos, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WS_BORDER,
            WS_CAPTION, WS_DLGFRAME, WS_EX_WINDOWEDGE, WS_POPUP, WS_THICKFRAME,
        },
    };

    pub fn native_handle(window: &gpui_kit::Window) -> Option<NativeHandle> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        }
    }

    fn hwnd(h: NativeHandle) -> HWND {
        h as *mut c_void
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
            let style =
                (style & !(WS_CAPTION | WS_THICKFRAME | WS_BORDER | WS_DLGFRAME)) | WS_POPUP;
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
            DwmSetWindowAttribute(
                h,
                DWMWA_BORDER_COLOR as u32,
                (&raw const border).cast(),
                size_of_val(&border) as u32,
            );
        }
    }

    /// Hides it from every capture, the user's own screenshots included, not
    /// only screen sharing. `WDA_EXCLUDEFROMCAPTURE` needs Windows 10 2004.
    pub fn set_hidden_from_capture(own: NativeHandle, hidden: bool) -> bool {
        let affinity = if hidden {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        unsafe { SetWindowDisplayAffinity(hwnd(own), affinity) != 0 }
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
    pub fn native_handle(_: &gpui_kit::Window) -> Option<NativeHandle> {
        None
    }
    pub fn make_borderless(_: NativeHandle) {}
    /// What other platforms offer:
    /// - macOS: `NSWindow.sharingType = NSWindowSharingNone`; reportedly ignored
    ///   by ScreenCaptureKit since macOS 15.
    /// - Linux: only the compositor can, through rules the user writes:
    ///   - niri: `window-rule { match app-id="..."; block-out-from "screencast" }`
    ///     (or `"screen-capture"`).
    ///   - Hyprland 0.50+: the `noscreenshare` rule (later `no_screen_share = on`).
    ///   - KDE Plasma (KWin): a "Hide from Screencast" setting, reportedly reset
    ///     between sessions.
    ///   - GNOME (Mutter): none.
    pub fn set_hidden_from_capture(_: NativeHandle, _: bool) -> bool {
        false
    }
    pub fn chime() {}
}

pub fn native_handle(window: &Window) -> Option<NativeHandle> {
    imp::native_handle(window)
}
pub use imp::{chime, make_borderless, set_hidden_from_capture};
