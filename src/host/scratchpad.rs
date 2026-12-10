//! The scratchpad: one text, edited from two places — the sidebar plugin (a
//! Rust gpui-base `Textarea`, the editor the spike measured at ~4–5 ms per key
//! up to 100k lines) and the main window's Scratchpad page (JS, through the
//! `scratchpad` module). Both sync through `Store`, which owns the text and
//! writes it to disk.
//!
//! Prototype storage: one file, `%APPDATA%\sol\scratchpad.md`. The jot-core
//! workspace (one `<id>.md` per note) replaces it in PRD milestone 4.

use std::{cell::RefCell, io, path::PathBuf, rc::Rc, sync::Arc};

use gpui_kit::base::input::{Textarea, TextareaState};
use gpui_shell::{
    HostModule, HostValue,
    gpui::{
        App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, IntoElement, ParentElement as _, Render,
        SharedString, Styled as _, Window, div,
    },
};

use crate::revision::Revision;

/// The scratchpad text, shared by every editor showing it.
pub struct Store {
    text: SharedString,
    path: PathBuf,
    /// Changed since the last write.
    dirty: bool,
    /// Bumped on every change, so editors can pick up each other's edits.
    pub revision: Arc<Revision>,
}

pub type SharedStore = Rc<RefCell<Store>>;

impl Store {
    pub fn open(path: PathBuf) -> SharedStore {
        let text = std::fs::read_to_string(&path).unwrap_or_default().into();
        Rc::new(RefCell::new(Store { text, path, dirty: false, revision: Arc::default() }))
    }

    pub fn text(&self) -> SharedString {
        self.text.clone()
    }

    pub fn set(&mut self, text: SharedString) {
        if text != self.text {
            self.text = text;
            self.dirty = true;
            self.revision.bump();
        }
    }

    /// Writes the text if it changed: to a temporary file first, then renamed
    /// over the old one, so a crash never leaves half a note.
    pub fn save(&mut self) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("md.tmp");
        std::fs::write(&tmp, self.text.as_bytes())?;
        std::fs::rename(&tmp, &self.path)?;
        self.dirty = false;
        Ok(())
    }
}

const DECLARATIONS: &str = r#"
  /** The scratchpad text (shared with the sidebar's scratchpad). */
  export function text(): string;
  /** Replaces the text; saved to disk within about a second. */
  export function set_text(text: string): void;
  export function revision(): number;
  /** Resolves with the new revision as soon as it differs from `seen`. */
  export function changed(seen: number): Promise<number>;
"#;

/// The `scratchpad` JS module (the main window's Scratchpad page).
pub fn module(store: &SharedStore) -> HostModule {
    let read = store.clone();
    let write = store.clone();
    let rev = store.clone();
    let revision = store.borrow().revision.clone();
    HostModule::new("scratchpad")
        .function("text", move |_| Ok(read.borrow().text().to_string().into()))
        .function("set_text", move |args| {
            let text = args.string(0)?.to_owned();
            write.borrow_mut().set(text.into());
            Ok(HostValue::Null)
        })
        .function("revision", move |_| Ok((rev.borrow().revision.get() as f64).into()))
        .async_function("changed", move |args| {
            let seen = args.number(0)? as u64;
            let revision = revision.clone();
            Ok(async move { Ok((revision.changed(seen).await as f64).into()) })
        })
        .declarations(DECLARATIONS)
}

/// The sidebar's scratchpad plugin.
pub struct Scratchpad {
    editor: Entity<TextareaState>,
    store: SharedStore,
    /// The text last exchanged with the store.
    synced: SharedString,
}

impl Scratchpad {
    pub fn new(store: SharedStore, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let synced = store.borrow().text();
        let text = synced.clone();
        let editor = cx.new(|cx| TextareaState::new(window, cx).default_value(text));
        Self { editor, store, synced }
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }

    /// Pushes this editor's edits to the store, then takes the store's text if
    /// another editor changed it.
    pub fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mine = self.editor.read(cx).value();
        if mine != self.synced {
            self.store.borrow_mut().set(mine.clone());
            self.synced = mine;
        }
        let theirs = self.store.borrow().text();
        if theirs != self.synced {
            let text = theirs.clone();
            self.editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
            self.synced = theirs;
            cx.notify();
        }
    }
}

impl Render for Scratchpad {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p_2().text_sm().child(Textarea::new(&self.editor))
    }
}
