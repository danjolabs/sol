//! The scratchpad plugin, in Rust: a gpui-base `Textarea` (rope-backed, soft
//! wrap), the editor the spike measured at ~4–5 ms per key up to 100k lines.
//!
//! Prototype storage: one file, `%APPDATA%\sol\scratchpad.md`, autosaved. The
//! jot-core workspace (one `<id>.md` per note) replaces it in PRD milestone 4.

use std::{io, path::PathBuf};

use gpui_base::input::{Textarea, TextareaState};
use gpui_shell::gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div,
};

pub struct Scratchpad {
    editor: Entity<TextareaState>,
    path: PathBuf,
    /// What is on disk, to skip writes when nothing changed.
    saved: SharedString,
}

impl Scratchpad {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved: SharedString = std::fs::read_to_string(&path).unwrap_or_default().into();
        let text = saved.clone();
        let editor = cx.new(|cx| TextareaState::new(window, cx).default_value(text));
        Self { editor, path, saved }
    }

    pub fn text(&self, cx: &App) -> SharedString {
        self.editor.read(cx).value()
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }

    /// Writes the text if it changed since the last save: to a temporary file
    /// first, then renamed over the old one, so a crash never leaves half a note.
    pub fn save_if_changed(&mut self, cx: &mut Context<Self>) -> io::Result<()> {
        let text = self.text(cx);
        if text == self.saved {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("md.tmp");
        std::fs::write(&tmp, text.as_bytes())?;
        std::fs::rename(&tmp, &self.path)?;
        self.saved = text;
        Ok(())
    }
}

impl Render for Scratchpad {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p_2().text_sm().child(Textarea::new(&self.editor))
    }
}
