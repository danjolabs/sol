//! Starting Sol when the user signs in: a value under the user's `Run` key,
//! which is the only record of the choice, so it can't disagree with Windows.

/// Starts Sol in the tray, without its main window.
pub const MINIMIZED_ARG: &str = "--minimized";

/// What signing in does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtSignIn {
    Nothing,
    /// Starts Sol and opens its main window.
    Start,
    /// Starts Sol in the tray.
    StartMinimized,
}

impl AtSignIn {
    pub fn starts(self) -> bool {
        self != AtSignIn::Nothing
    }

    pub fn starts_minimized(self) -> bool {
        self == AtSignIn::StartMinimized
    }
}

#[cfg(windows)]
mod imp {
    use super::{AtSignIn, MINIMIZED_ARG};
    // The installer removes the value named `Sol` when Sol is uninstalled.
    use sol_identity::NAME;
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
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn command() -> Result<String, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        Ok(format!("\"{}\"", exe.display()))
    }

    /// What an entry does; `command` starts this exe with its main window.
    fn parse(entry: &str, command: &str) -> AtSignIn {
        if entry.eq_ignore_ascii_case(command) {
            AtSignIn::Start
        } else if entry.eq_ignore_ascii_case(&format!("{command} {MINIMIZED_ARG}")) {
            AtSignIn::StartMinimized
        } else {
            AtSignIn::Nothing
        }
    }

    /// What signing in does with this exe. Another copy's entry doesn't count.
    pub fn at_sign_in() -> AtSignIn {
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
        let entry = String::from_utf16_lossy(&value[..len]);
        let choice = command().map_or(AtSignIn::Nothing, |command| parse(&entry, &command));
        if !found || !choice.starts() {
            return AtSignIn::Nothing;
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
        if listed && flags[0] & 1 == 1 {
            AtSignIn::Nothing
        } else {
            choice
        }
    }

    pub fn set_at_sign_in(choice: AtSignIn) -> Result<(), String> {
        let command = match choice {
            AtSignIn::Nothing => return delete(RUN),
            AtSignIn::Start => command()?,
            AtSignIn::StartMinimized => format!("{} {MINIMIZED_ARG}", command()?),
        };
        // Windows skips the entry while it is marked as turned off.
        delete(APPROVED)?;
        let (run, name, value) = (wide(RUN), wide(NAME), wide(&command));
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

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reads_what_an_entry_does() {
            let command = r#""C:\Sol\sol.exe""#;
            let read = |entry| parse(entry, command);
            assert_eq!(read(r#""c:\sol\Sol.exe""#), AtSignIn::Start);
            assert_eq!(
                read(r#""C:\Sol\sol.exe" --minimized"#),
                AtSignIn::StartMinimized
            );
            assert_eq!(read(r#""C:\Other\sol.exe""#), AtSignIn::Nothing);
            assert_eq!(read(""), AtSignIn::Nothing);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::AtSignIn;

    pub fn at_sign_in() -> AtSignIn {
        AtSignIn::Nothing
    }
    pub fn set_at_sign_in(_: AtSignIn) -> Result<(), String> {
        Err("starting at sign-in is Windows-only".into())
    }
}

pub use imp::*;
