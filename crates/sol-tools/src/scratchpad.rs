//! The scratchpad: one text, edited in a panel and on a page. Each editor
//! hands its edits to `Store` once typing pauses and takes the other's from
//! it; the store writes the text to disk.

use std::{cell::RefCell, io, path::PathBuf, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::base::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::{
    AnyView, App, AppContext as _, Context, Entity, Focusable as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px, rgb,
};
use sol_core::{Entry, Page, Place, Revision, Tool, ToolView, WindowType, data_dir};

/// How long typing pauses before an editor hands its edits to the store.
const HAND_OVER_AFTER: Duration = Duration::from_millis(250);

/// The scratchpad tool.
pub fn tool() -> Tool {
    let store = Store::open(data_dir().join("scratchpad.md"));
    let view_store = store.clone();
    let page_store = store.clone();
    Tool {
        entry: Entry {
            id: "scratchpad",
            name: "Scratchpad",
            place: Place::Left,
            // A note wants the full height.
            places: &[Place::Left, Place::Right],
            window_type: WindowType::Popup,
        },
        view: Box::new(move |window, cx| {
            Rc::new(ScratchpadHandle(cx.new(|cx| {
                Scratchpad::new(view_store.clone(), false, window, cx)
            })))
        }),
        page: Some(Page {
            label: "Scratchpad",
            make: Box::new(move |window, cx| {
                cx.new(|cx| Scratchpad::new(page_store.clone(), true, window, cx))
                    .into()
            }),
        }),
        start: None,
        save: Some(Box::new(move || Ok(store.borrow_mut().save()?))),
        state: None,
        settings: None,
    }
}

/// The scratchpad text, shared by every editor showing it.
struct Store {
    text: SharedString,
    path: PathBuf,
    /// Changed since the last write.
    dirty: bool,
    /// Bumped on every change, so editors can pick up each other's edits.
    revision: Arc<Revision>,
}

type SharedStore = Rc<RefCell<Store>>;

impl Store {
    fn open(path: PathBuf) -> SharedStore {
        let text = std::fs::read_to_string(&path).unwrap_or_default().into();
        Rc::new(RefCell::new(Store {
            text,
            path,
            dirty: false,
            revision: Arc::default(),
        }))
    }

    fn text(&self) -> SharedString {
        self.text.clone()
    }

    fn set(&mut self, text: SharedString) {
        if text != self.text {
            self.text = text;
            self.dirty = true;
            self.revision.bump();
        }
    }

    /// Writes the text if it changed: to a temporary file first, then renamed
    /// over the old one, so a crash never leaves half a note.
    fn save(&mut self) -> io::Result<()> {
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

/// An editor on the scratchpad text: the side panel's, or the main window's
/// page (`page`: larger, with a footer).
struct Scratchpad {
    editor: Entity<TextareaState>,
    store: SharedStore,
    /// The text last exchanged with the store.
    synced: SharedString,
    /// Counts edits, so only the last one in a burst hands the text over.
    edits: u64,
    page: bool,
    _changes: Subscription,
}

impl Scratchpad {
    fn new(store: SharedStore, page: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let synced = store.borrow().text();
        let text = synced.clone();
        let editor = cx.new(|cx| TextareaState::new(window, cx).default_value(text));

        // Our edits → the store, once typing pauses.
        let changes = cx.subscribe_in(
            &editor,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                this.edits += 1;
                let edit = this.edits;
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(HAND_OVER_AFTER).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.edits == edit {
                            this.hand_over(cx);
                        }
                    });
                })
                .detach();
            },
        );

        // The other editor's edits → here.
        let revision = store.borrow().revision.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut seen = revision.get();
            loop {
                seen = revision.changed(seen).await;
                if this
                    .update_in(cx, |this, window, cx| this.take_over(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        Self {
            editor,
            store,
            synced,
            edits: 0,
            page,
            _changes: changes,
        }
    }

    /// Hands this editor's text to the store if it changed.
    fn hand_over(&mut self, cx: &mut Context<Self>) {
        let mine = self.editor.read(cx).value();
        if mine != self.synced {
            self.store.borrow_mut().set(mine.clone());
            self.synced = mine;
        }
    }

    /// Takes the store's text if the other editor changed it.
    fn take_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theirs = self.store.borrow().text();
        if theirs != self.synced {
            self.synced = theirs.clone();
            if theirs != self.editor.read(cx).value() {
                self.editor
                    .update(cx, |editor, cx| editor.set_value(theirs, window, cx));
                cx.notify();
            }
        }
    }
}

impl Render for Scratchpad {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if !self.page {
            return div()
                .size_full()
                .p_2()
                .text_sm()
                .child(Textarea::new(&self.editor));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p(px(16.))
                    .text_size(px(14.))
                    .child(Textarea::new(&self.editor)),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(24.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(rgb(0xe4e4e7))
                    .text_size(px(11.))
                    .text_color(rgb(0x71717a))
                    .child(SharedString::from(format!(
                        "Saved to {} · same text as the side panel's scratchpad",
                        self.store.borrow().path.display()
                    ))),
            )
    }
}

/// The panel view as the host holds it.
struct ScratchpadHandle(Entity<Scratchpad>);

impl ToolView for ScratchpadHandle {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        self.0
            .read(cx)
            .editor
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
    }

    fn sync(&self, cx: &mut App) {
        self.0.update(cx, |pad, cx| pad.hand_over(cx));
    }
}
