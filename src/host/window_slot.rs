//! The window of a panel or a `normal` tool: always there where windows can be
//! hidden, else open only while it shows.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{AnyWindowHandle, App, Entity, Render, Task, Window, WindowOptions};

#[derive(Clone, Default)]
pub struct WindowSlot(Rc<Slot>);

#[derive(Default)]
struct Slot {
    window: Cell<Option<AnyWindowHandle>>,
    /// Goes up when a window is asked for or closed. Windows open on a later
    /// turn of the loop, so one may come when it is no longer wanted.
    turn: Cell<u64>,
}

impl WindowSlot {
    pub fn new(window: AnyWindowHandle) -> Self {
        let slot = Self::default();
        slot.0.window.set(Some(window));
        slot
    }

    /// Runs `f` on the window, if it is open.
    pub fn update<R>(&self, cx: &mut App, f: impl FnOnce(&mut Window, &mut App) -> R) -> Option<R> {
        let window = self.0.window.get()?;
        window.update(cx, |_, window, cx| f(window, cx)).ok()
    }

    /// Opens a window in place of the current one.
    pub fn open<V: Render>(
        &self,
        options: WindowOptions,
        cx: &mut App,
        build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    ) -> Task<gpui_kit::Result<()>> {
        self.close(cx);
        let turn = self.0.turn.get();
        let opening = cx.open_window(options, build);
        let slot = self.clone();
        cx.spawn(async move |cx| {
            let window: AnyWindowHandle = opening.await?.into();
            if slot.0.turn.get() == turn {
                slot.0.window.set(Some(window));
            } else {
                let _ = cx.update(|cx| window.update(cx, |_, window, _| window.remove_window()));
            }
            Ok(())
        })
    }

    pub fn close(&self, cx: &mut App) {
        self.0.turn.set(self.0.turn.get() + 1);
        if let Some(window) = self.0.window.take() {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }
}
