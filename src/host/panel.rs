//! A panel window's root view: a header with the tool switcher above the
//! active tool's view and an action bar under it, with resize handles on the
//! edges facing the desktop.

use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, CursorStyle, DragMoveEvent, EmptyView,
    FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, Pixels, Point, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, canvas, div, prelude::FluentBuilder as _, px, rgb,
};

use sol_core::{Place, ToolView, ui};

use super::{
    Command, HIDEABLE, Shared,
    tool_window::{action_bar, icon_button, pin_button},
};
use crate::platform::win;

/// The opacity slider moves in steps of 5%.
const OPACITY_STEP: f32 = 0.05;

/// Grab area of a resize handle, logical px.
const HANDLE: f32 = 6.;

const BG: u32 = 0xffffff;
const CHROME: u32 = 0xf4f4f5;
const BORDER: u32 = 0xe4e4e7;
const FG: u32 = 0x18181b;
const MUTED: u32 = 0x71717a;
const SELECTED: u32 = 0xe4e4e7;

/// A panel edge that can be dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// The drag payload (GPUI drags carry a value; this one is only a marker).
struct Resize;

/// An ongoing resize: where it started, in screen pixels, and the size then.
#[derive(Clone, Copy)]
struct Drag {
    edge: Edge,
    cursor: (i32, i32),
    width: f32,
    height: f32,
    scale: f32,
}

/// The size that puts a panel's dragged edge under the pointer, which is at
/// `at` in its window of size `now`. The opposite edge stays; a center panel's
/// side edges move together.
fn dragged_size(place: Place, edge: Edge, now: (f32, f32), at: (f32, f32)) -> (f32, f32) {
    let ((w, h), (x, y)) = (now, at);
    match edge {
        Edge::Left if place.is_side() => (w - x, h),
        Edge::Right if place.is_side() => (x, h),
        Edge::Left => (w - 2. * x, h),
        Edge::Right => (2. * x - w, h),
        Edge::Top => (w, h - y),
        Edge::Bottom => (w, y),
    }
}

/// The edges a panel can be resized from: those facing the desktop. A
/// center panel grows both ways from its side edges.
fn edges(place: Place) -> &'static [Edge] {
    match place {
        Place::Left => &[Edge::Right],
        Place::Right => &[Edge::Left],
        Place::Top => &[Edge::Bottom, Edge::Left, Edge::Right],
        Place::Bottom => &[Edge::Top, Edge::Left, Edge::Right],
    }
}

pub struct PanelRoot {
    state: Shared,
    place: Place,
    /// Its tools' views, by id.
    pub views: HashMap<String, Rc<dyn ToolView>>,
    focus: FocusHandle,
    drag: Option<Drag>,
    /// The edge being dragged where the pointer's place on the screen isn't
    /// known (Wayland), only its place in the window.
    dragged_edge: Option<Edge>,
    /// Where the focus button was last drawn, logical px in the window.
    pub focus_button: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl PanelRoot {
    pub fn new(state: Shared, place: Place, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            place,
            views: HashMap::new(),
            focus: cx.focus_handle(),
            drag: None,
            dragged_edge: None,
            focus_button: Rc::default(),
        }
    }

    fn push(&self, command: Command) {
        self.state.borrow_mut().push(command);
    }

    fn start_resize(&mut self, edge: Edge) {
        if !HIDEABLE {
            self.dragged_edge = Some(edge);
            return;
        }
        let s = self.state.borrow();
        let panel = s.panel(self.place);
        let (Some(hwnd), Some(cursor)) = (panel.hwnd, win::cursor_pos()) else {
            return;
        };
        let scale = win::work_area(hwnd).map_or(1., |(_, scale)| scale);
        self.drag = Some(Drag {
            edge,
            cursor,
            width: panel.width,
            height: panel.height,
            scale,
        });
    }

    /// Follows the cursor in screen coordinates (the window moves under it)
    /// and re-docks the window on every move.
    fn resize_to_cursor(&mut self) {
        let (Some(d), Some((x, y))) = (self.drag, win::cursor_pos()) else {
            return;
        };
        let (dx, dy) = (
            (x - d.cursor.0) as f32 / d.scale,
            (y - d.cursor.1) as f32 / d.scale,
        );
        let factor = if self.place.is_side() { 1. } else { 2. };
        let (width, height) = match d.edge {
            Edge::Left => (d.width - dx * factor, d.height),
            Edge::Right => (d.width + dx * factor, d.height),
            Edge::Top => (d.width, d.height - dy),
            Edge::Bottom => (d.width, d.height + dy),
        };
        let mut s = self.state.borrow_mut();
        let panel = s.panel_mut(self.place);
        panel.set_size(width, height);
        panel.apply_dock();
    }

    /// Follows the pointer by its place in the window.
    fn resize_to_pointer(&mut self, at: Point<Pixels>, window: &mut Window) {
        let Some(edge) = self.dragged_edge else {
            return;
        };
        let now = window.viewport_size();
        let (width, height) = dragged_size(
            self.place,
            edge,
            (f32::from(now.width), f32::from(now.height)),
            (f32::from(at.x), f32::from(at.y)),
        );
        let size = {
            let mut s = self.state.borrow_mut();
            let panel = s.panel_mut(self.place);
            panel.set_size(width, height);
            panel.surface_size()
        };
        window.resize(size);
    }

    /// Ends a resize and saves the size.
    fn end_resize(&mut self) {
        if self.drag.take().is_none() && self.dragged_edge.take().is_none() {
            return;
        }
        let (width, height) = {
            let s = self.state.borrow();
            let panel = s.panel(self.place);
            (panel.width, panel.height)
        };
        self.push(Command::SetSize {
            place: self.place,
            width,
            height,
        });
    }

    fn handle(&self, edge: Edge, cx: &mut Context<Self>) -> AnyElement {
        let bar = div()
            .id(SharedString::from(format!("resize-{edge:?}")))
            .absolute()
            .hover(|s| s.bg(rgb(SELECTED)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.start_resize(edge);
                    cx.stop_propagation();
                }),
            )
            .on_drag(Resize, |_, _, _, cx| cx.new(|_| EmptyView));
        match edge {
            Edge::Left => bar
                .top_0()
                .bottom_0()
                .left_0()
                .w(px(HANDLE))
                .cursor(CursorStyle::ResizeLeftRight),
            Edge::Right => bar
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(HANDLE))
                .cursor(CursorStyle::ResizeLeftRight),
            Edge::Top => bar
                .left_0()
                .right_0()
                .top_0()
                .h(px(HANDLE))
                .cursor(CursorStyle::ResizeUpDown),
            Edge::Bottom => bar
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(HANDLE))
                .cursor(CursorStyle::ResizeUpDown),
        }
        .into_any_element()
    }

    /// Brings a pinned panel back into focus: while it is faded, the one place
    /// that takes clicks, so it records where it is drawn.
    fn focus_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let place = self.place;
        let drawn = self.focus_button.clone();
        // Segoe Fluent Icons: TouchPointer.
        icon_button("focus", "\u{E7C9}", false)
            .relative()
            .on_click(cx.listener(move |this, _, _, _| this.push(Command::FocusPanel(place))))
            .child(
                canvas(move |bounds, _, _| drawn.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .into_any_element()
    }

    /// Sets the panel's opacity while faded, showing it while held: a focused
    /// panel is otherwise opaque.
    fn opacity_slider(&self, alpha: u8) -> AnyElement {
        let place = self.place;
        let state = self.state.clone();
        let on_change = move |value: f32, _: &mut Window, _: &mut App| {
            let alpha = (value * 255.).round() as u8;
            state
                .borrow_mut()
                .push(Command::SetPanelFadedAlpha(place, alpha))
        };
        let state = self.state.clone();
        let on_release = move |_: &mut Window, _: &mut App| {
            let mut s = state.borrow_mut();
            if s.panel(place).previewing {
                s.push(Command::EndFadePreview(place));
            }
        };
        let percent = (f32::from(alpha) / 2.55).round();
        div()
            .h_full()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(ui::slider(
                "opacity",
                percent / 100.,
                OPACITY_STEP,
                on_change,
                on_release,
            ))
            // Wide enough for "100%", so the bar doesn't shift as it changes.
            .child(
                div()
                    .w(px(30.))
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child(format!("{percent}%")),
            )
            .into_any_element()
    }

    /// Arms the panel when it becomes the active window (summoned taking focus,
    /// or clicked into), and closes an armed one when it stops being active.
    pub fn activation_changed(&mut self, window: &mut Window, _cx: &mut Context<Self>) {
        let mut s = self.state.borrow_mut();
        let panel = s.panel_mut(self.place);
        if !panel.shown {
            return;
        }
        if window.is_window_active() {
            panel.armed = true;
        } else if panel.armed && !panel.pinned {
            s.push(Command::Dismiss(self.place));
        }
        s.panel_signal.bump();
    }

    /// Moves the keyboard into the active tool: what its view names.
    pub fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.state.borrow().panel(self.place).active.clone();
        match self.views.get(&active) {
            Some(view) => view.focus(window, cx),
            None => window.focus(&self.focus, cx),
        }
    }
}

impl Render for PanelRoot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let place = self.place;
        let s = self.state.borrow();
        let panel = s.panel(place);
        let tabs: Vec<(String, String)> = s
            .usable(place)
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        let active = panel.active.clone();
        let flush = panel.flush();
        let pinned = panel.pinned;
        let faded_alpha = panel.faded_alpha;
        drop(s);
        if !pinned {
            self.focus_button.set(None);
        }

        let body = self.views.get(&active).map(|view| view.view());
        let state = self.state.clone();
        // Last children, so they sit on top of the tool's view.
        let handles: Vec<AnyElement> = edges(place)
            .iter()
            .map(|&edge| self.handle(edge, cx))
            .collect();

        div()
            .id(SharedString::from(format!("sol-panel-{}", place.as_str())))
            .key_context("SolPanel")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(FG))
            .border_color(rgb(BORDER))
            // Flush with the screen edge: only the sides facing the desktop get a border.
            .map(|el| match (flush, place) {
                (false, _) => el.border_1(),
                (true, Place::Left) => el.border_r_1(),
                (true, Place::Right) => el.border_l_1(),
                (true, Place::Top) => el.border_b_1().border_l_1().border_r_1(),
                (true, Place::Bottom) => el.border_t_1().border_l_1().border_r_1(),
            })
            .relative()
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<Resize>, window, _| {
                    this.resize_to_cursor();
                    this.resize_to_pointer(event.event.position, window);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.end_resize()),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.end_resize()),
            )
            // Capture phase: Escape and Ctrl+Tab reach the host before a tool's editor.
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                let k = &event.keystroke;
                let m = &k.modifiers;
                if k.key == "escape" && !m.modified() {
                    this.push(Command::Dismiss(this.place));
                    cx.stop_propagation();
                } else if k.key == "tab" && m.control {
                    this.push(Command::NextTool(this.place, if m.shift { -1 } else { 1 }));
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .h(px(36.))
                    .px_2()
                    .bg(rgb(CHROME))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .children(tabs.into_iter().map(|(id, name)| {
                        let on = id == active;
                        let state = state.clone();
                        div()
                            .id(SharedString::from(format!("tab-{id}")))
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .text_xs()
                            .when(on, |el| el.bg(rgb(SELECTED)))
                            .text_color(rgb(if on { FG } else { MUTED }))
                            .hover(|s| s.bg(rgb(SELECTED)))
                            .on_click(move |_, _, _| {
                                state.borrow_mut().push(Command::Activate(id.clone()))
                            })
                            .child(name)
                    }))
                    .child(div().flex_1())
                    // Segoe Fluent Icons: ChromeClose.
                    .child(
                        icon_button("close", "\u{E8BB}", false)
                            .h(px(28.))
                            .rounded_md()
                            .on_click(
                                cx.listener(move |this, _, _, _| {
                                    this.push(Command::Dismiss(place))
                                }),
                            ),
                    ),
            )
            .child(div().flex_1().min_h_0().overflow_hidden().map(|el| {
                match body {
                    Some(view) => el.child(view),
                    None => el
                        .p_4()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child("No tool here. Turn one on or move one here in Sol's Settings."),
                }
            }))
            .child(action_bar(
                (cfg!(windows) && pinned)
                    .then(|| [self.focus_button(cx), self.opacity_slider(faded_alpha)])
                    .into_iter()
                    .flatten(),
                cfg!(any(windows, target_os = "linux")).then(|| {
                    pin_button(pinned, move |_, _, _| {
                        state
                            .borrow_mut()
                            .push(Command::SetPanelPinned(place, !pinned))
                    })
                }),
            ))
            .children(handles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_edge_follows_the_pointer() {
        let now = (400., 700.);
        let size = |place, edge, at| dragged_size(place, edge, now, at);
        assert_eq!(size(Place::Left, Edge::Right, (450., 9.)), (450., 700.));
        // Left of the window, so wider.
        assert_eq!(size(Place::Right, Edge::Left, (-50., 9.)), (450., 700.));
        assert_eq!(size(Place::Top, Edge::Bottom, (9., 750.)), (400., 750.));
        assert_eq!(size(Place::Bottom, Edge::Top, (9., -50.)), (400., 750.));
        // Both sides of a center panel move.
        assert_eq!(size(Place::Top, Edge::Right, (425., 9.)), (450., 700.));
        assert_eq!(size(Place::Top, Edge::Left, (-25., 9.)), (450., 700.));
    }
}
