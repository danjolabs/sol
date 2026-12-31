//! Windows' own notifications (toasts). Sent here rather than through GPUI,
//! which makes them silent: Windows' sound follows Do Not Disturb by itself.

#[cfg(windows)]
mod imp {
    use sol_identity::{APP_ID, NAME};
    use windows::{
        UI::Notifications::{
            ToastNotification, ToastNotificationManager, ToastNotificationMode, ToastTemplateType,
        },
        core::{HSTRING, h},
    };
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};

    /// Shows a notification in place of the last one with the same `tag` (at
    /// most 64 characters), with Windows' sound unless `silent`. Can wait on
    /// Windows, so not for the main thread.
    pub fn show(tag: &str, title: &str, body: &str, silent: bool) -> Result<(), String> {
        register()?;
        send(tag, title, body, silent).map_err(|error| error.to_string())
    }

    /// Whether Windows holds notifications back. False if it doesn't say, as
    /// before Windows 11. Can wait on Windows, so not for the main thread.
    pub fn do_not_disturb() -> bool {
        ToastNotificationManager::GetDefault()
            .and_then(|manager| manager.NotificationMode())
            .is_ok_and(|mode| mode != ToastNotificationMode::Unrestricted)
    }

    fn send(tag: &str, title: &str, body: &str, silent: bool) -> windows::core::Result<()> {
        // A title over a text.
        let document =
            ToastNotificationManager::GetTemplateContent(ToastTemplateType::ToastText02)?;
        let texts = document.GetElementsByTagName(h!("text"))?;
        for (index, text) in [title, body].into_iter().enumerate() {
            let node = document.CreateTextNode(&HSTRING::from(text))?;
            texts.Item(index as u32)?.AppendChild(&node)?;
        }
        if silent {
            let audio = document.CreateElement(h!("audio"))?;
            audio.SetAttribute(h!("silent"), h!("true"))?;
            document.DocumentElement()?.AppendChild(&audio)?;
        }
        let toast = ToastNotification::CreateToastNotification(&document)?;
        toast.SetTag(&HSTRING::from(tag))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)
    }

    /// Windows drops the notifications of an application id it doesn't know.
    fn register() -> Result<(), String> {
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
        let key = wide(&format!(r"Software\Classes\AppUserModelId\{APP_ID}"));
        let (name, value) = (wide("DisplayName"), wide(NAME));
        match unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        } {
            0 => Ok(()),
            status => Err(format!("RegSetKeyValueW: {status}")),
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn show(_: &str, _: &str, _: &str, _: bool) -> Result<(), String> {
        Err("system notifications are Windows-only".into())
    }
    pub fn do_not_disturb() -> bool {
        false
    }
}

pub use imp::{do_not_disturb, show};
