//! Starting Sol when the user signs in: a value under the user's `Run` key,
//! which is the only record of the choice, so it can't disagree with Windows.

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{
            HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW,
            RegGetValueW, RegSetKeyValueW,
        },
    };

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Where Task Manager and Windows Settings record an entry they turned off.
    const APPROVED: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    /// The installer removes the value with this name when Sol is uninstalled.
    const NAME: &str = "Sol";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn command() -> Result<String, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        Ok(format!("\"{}\"", exe.display()))
    }

    /// Whether signing in starts this exe. Another copy's entry doesn't count.
    pub fn starts_at_sign_in() -> bool {
        let (run, approved, name) = (wide(RUN), wide(APPROVED), wide(NAME));
        let mut value = vec![0u16; 1024];
        let mut size = (value.len() * 2) as u32;
        let found = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                run.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                value.as_mut_ptr().cast(),
                &mut size,
            )
        } == ERROR_SUCCESS;
        let len = value.iter().position(|&c| c == 0).unwrap_or(0);
        let ours = command().is_ok_and(|command| {
            command.eq_ignore_ascii_case(&String::from_utf16_lossy(&value[..len]))
        });
        if !found || !ours {
            return false;
        }
        let mut flags = [0u8; 64];
        let mut size = flags.len() as u32;
        let listed = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                approved.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_BINARY,
                std::ptr::null_mut(),
                flags.as_mut_ptr().cast(),
                &mut size,
            )
        } == ERROR_SUCCESS;
        // An odd first byte marks an entry that was turned off there.
        !(listed && flags[0] & 1 == 1)
    }

    pub fn set_starts_at_sign_in(on: bool) -> Result<(), String> {
        if !on {
            return delete(RUN);
        }
        // Windows skips the entry while it is marked as turned off.
        delete(APPROVED)?;
        let (run, name, value) = (wide(RUN), wide(NAME), wide(&command()?));
        match unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                run.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        } {
            ERROR_SUCCESS => Ok(()),
            status => Err(format!("RegSetKeyValueW: {status}")),
        }
    }

    fn delete(key: &str) -> Result<(), String> {
        let (key, name) = (wide(key), wide(NAME));
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } {
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
            status => Err(format!("RegDeleteKeyValueW: {status}")),
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn starts_at_sign_in() -> bool {
        false
    }
    pub fn set_starts_at_sign_in(_: bool) -> Result<(), String> {
        Err("starting at sign-in is Windows-only".into())
    }
}

pub use imp::*;
