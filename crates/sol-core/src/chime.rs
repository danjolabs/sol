/// Plays the system's notification sound. Silent off Windows.
pub fn chime() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::{
            System::Diagnostics::Debug::MessageBeep, UI::WindowsAndMessaging::MB_ICONASTERISK,
        };
        MessageBeep(MB_ICONASTERISK);
    }
}
