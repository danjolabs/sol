//! A panel window's Rust root: the collapsed strip (sidebar only), or a
//! header with the plugin switcher above the active plugin's view, with
//! resize handles on the edges facing the desktop.

use std::collections::HashMap;

use gpui_shell::gpui::{
    AnyElement, AnyView, AppContext as _, Context, CursorStyle, DragMoveEvent, EmptyView, Entity, FocusHandle,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px, rgb,
};

use super::{Command, MAX_HEIGHT, MAX_WIDTH, MIN_HEIGHT, MIN_WIDTH, Place, Shared, scratchpad::Scratchpad};
use crate::win;

/// Grab area of a resize handle, logical px.
const HANDLE: f32 = 6.;

const BG: u32 = 0xffffff;
const CHROME: u32 = 0xf4f4f5;
const BORDER: u32 = 0xe4e4e7;
const FG: u32 = 0x18181b;
const MUTED: u32 = 0x71717a;
const SELECTED: u32 = 0xe4e4e7;
const ERROR: u32 = 0xdc2626;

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

/// The edges a panel can be resized from: those facing the desktop. A
/// centered bar grows both ways from its side edges.
fn edges(place: Place) -> &'static [Edge] {
    match place {
        Place::Left => &[Edge::Right],
        Place::Top => &[Edge::Bottom, Edge::Left, Edge::Right],
        Place::Bottom => &[Edge::Top, Edge::Left, Edge::Right],
    }
}

pub struct PanelRoot {
    state: Shared,
    place: Place,
    /// Loaded plugins' views, by id.
    pub views: HashMap<String, AnyView>,
    pub scratchpad: Option<Entity<Scratchpad>>,
    focus: FocusHandle,
    drag: Option<Drag>,
}

impl PanelRoot {
    pub fn new(state: Shared, place: Place, cx: &mut Context<Self>) -> Self {
        Self { state, place, views: HashMap::new(), scratchpad: None, focus: cx.focus_handle(), drag: None }
    }

    fn push(&self, command: Command) {
        self.state.borrow_mut().push(command);
    }

    fn start_resize(&mut self, edge: Edge) {
        let s = self.state.borrow();
        let panel = s.panel(self.place);
        let (Some(hwnd), Some(cursor)) = (panel.hwnd, win::cursor_pos()) else {
            return;
        };
        let scale = win::work_area(hwnd).map_or(1., |(_, scale)| scale);
        self.drag = Some(Drag { edge, cursor, width: panel.width, height: panel.height, scale });
    }

    /// Follows the cursor in screen coordinates (the window moves under it)
    /// and re-docks the window on every move.
    fn resize_to_cursor(&mut self) {
        let (Some(d), Some((x, y))) = (self.drag, win::cursor_pos()) else {
            return;
        };
        let (dx, dy) = ((x - d.cursor.0) as f32 / d.scale, (y - d.cursor.1) as f32 / d.scale);
        let factor = if self.place.is_side() { 1. } else { 2. };
        let (width, height) = match d.edge {
            Edge::Left => (d.width - dx * factor, d.height),
            Edge::Right => (d.width + dx * factor, d.height),
            Edge::Top => (d.width, d.height - dy),
            Edge::Bottom => (d.width, d.height + dy),
        };
        let mut s = self.state.borrow_mut();
        let panel = s.panel_mut(self.place);
        panel.width = width.round().clamp(MIN_WIDTH, MAX_WIDTH);
        panel.height = height.round().clamp(MIN_HEIGHT, MAX_HEIGHT);
        panel.apply_dock();
    }

    /// Ends a resize and saves the size.
    fn end_resize(&mut self) {
        if self.drag.take().is_none() {
            return;
        }
        let (width, height) = {
            let s = self.state.borrow();
            let panel = s.panel(self.place);
            (panel.width, panel.height)
        };
        self.push(Command::SetSize { place: self.place, width, height });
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
            Edge::Left => bar.top_0().bottom_0().left_0().w(px(HANDLE)).cursor(CursorStyle::ResizeLeftRight),
            Edge::Right => bar.top_0().bottom_0().right_0().w(px(HANDLE)).cursor(CursorStyle::ResizeLeftRight),
            Edge::Top => bar.left_0().right_0().top_0().h(px(HANDLE)).cursor(CursorStyle::ResizeUpDown),
            Edge::Bottom => bar.left_0().right_0().bottom_0().h(px(HANDLE)).cursor(CursorStyle::ResizeUpDown),
        }
        .into_any_element()
    }

    /// Moves the keyboard into the active plugin.
    pub fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.state.borrow().panel(self.place).active.clone();
        if active == super::SCRATCHPAD
            && let Some(pad) = &self.scratchpad
        {
            pad.read(cx).focus_handle(cx).focus(window, cx);
            return;
        }
        // A JS plugin: its first tab stop. The tab stops are the last frame's,
        // so after a plugin switch try again once the new view has painted.
        window.focus(&self.focus, cx);
        window.focus_next(cx);
        let root_focus = self.focus.clone();
        window.on_next_frame(move |window, cx| {
            if root_focus.is_focused(window) {
                window.focus_next(cx);
            }
        });
    }

    /// The collapsed sidebar: one icon per sidebar plugin. Clicking an icon
    /// expands the sidebar on that plugin; clicking elsewhere on the strip
    /// expands it on the active one.
    fn render_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = self.state.borrow();
        let icons: Vec<(String, String, String)> =
            s.usable(Place::Left).map(|p| (p.id.clone(), p.icon.clone(), p.name.clone())).collect();
        let panel = s.panel(Place::Left);
        let active = panel.active.clone();
        let flush = panel.flush();
        // Any panel without a hotkey: say so here, where it is always visible.
        let hotkey_errors: Vec<String> = s
            .panels
            .iter()
            .filter_map(|p| p.hotkey_error.as_ref().map(|e| format!("{}: {e}", p.place.label())))
            .collect();
        drop(s);

        div()
            .id("sol-strip")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .pt_2()
            .bg(rgb(CHROME))
            .text_color(rgb(FG))
            .border_color(rgb(BORDER))
            .map(|el| if flush { el.border_r_1() } else { el.border_1() })
            .cursor(CursorStyle::PointingHand)
            .on_click(cx.listener(|this, _, _, _| this.push(Command::Summon(Place::Left))))
            .children(icons.into_iter().map(|(id, icon, name)| {
                let on = id == active;
                let state = self.state.clone();
                div()
                    .id(SharedString::from(format!("strip-{id}")))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded_md()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(on, |el| el.bg(rgb(SELECTED)))
                    .text_color(rgb(if on { FG } else { MUTED }))
                    .hover(|s| s.bg(rgb(SELECTED)))
                    .hint(name)
                    .on_click(move |_, _, cx| {
                        let mut s = state.borrow_mut();
                        s.push(Command::Activate(id.clone()));
                        s.push(Command::Summon(Place::Left));
                        cx.stop_propagation();
                    })
                    .child(icon)
            }))
            .when(!hotkey_errors.is_empty(), |el| {
                el.child(div().flex_1()).child(
                    div()
                        .id("strip-hotkey-error")
                        .mb_2()
                        .size(px(20.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(ERROR))
                        .text_color(rgb(BG))
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .hint(hotkey_errors.join("\n"))
                        .child("!"),
                )
            })
            .into_any_element()
    }
}

/// A plain text tooltip.
trait Hint: Sized {
    fn hint(self, text: impl Into<SharedString>) -> Self;
}

impl<E: gpui_shell::gpui::StatefulInteractiveElement> Hint for E {
    fn hint(self, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        self.tooltip(move |_, cx| cx.new(|_| Tooltip(text.clone())).into())
    }
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(FG))
            .text_color(rgb(BG))
            .text_xs()
            .child(self.0.clone())
    }
}

impl Render for PanelRoot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let place = self.place;
        let s = self.state.borrow();
        let panel = s.panel(place);
        if panel.is_strip() {
            drop(s);
            return div()
                .id("sol-panel-left")
                .track_focus(&self.focus)
                .size_full()
                .child(self.render_strip(cx));
        }
        let tabs: Vec<(String, String)> = s.usable(place).map(|p| (p.id.clone(), p.name.clone())).collect();
        let active = panel.active.clone();
        let (hotkey, hotkey_failed) = match (&panel.hotkey, &panel.hotkey_error) {
            (Some(chord), _) => (chord.clone(), false),
            (None, Some(error)) => (format!("No hotkey: {error}"), true),
            (None, None) => ("No hotkey".into(), true),
        };
        let flush = panel.flush();
        drop(s);

        let body = self.views.get(&active).cloned();
        let state = self.state.clone();
        // Last children, so they sit on top of the plugin's view.
        let handles: Vec<AnyElement> = edges(place).iter().map(|&edge| self.handle(edge, cx)).collect();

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
                (true, Place::Top) => el.border_b_1().border_l_1().border_r_1(),
                (true, Place::Bottom) => el.border_t_1().border_l_1().border_r_1(),
            })
            .relative()
            .on_drag_move(cx.listener(|this, _: &DragMoveEvent<Resize>, _, _| this.resize_to_cursor()))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.end_resize()))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.end_resize()))
            // Capture phase: Escape and Ctrl+Tab reach the host before a plugin's editor.
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                let k = &event.keystroke;
                let m = &k.modifiers;
                if k.key == "escape" && !m.modified() {
                    this.push(Command::Dismiss(this.place));
                    cx.stop_propagation();
                } else if k.key == "tab" && m.control {
                    this.push(Command::NextPlugin(this.place, if m.shift { -1 } else { 1 }));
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
                    .child(div().px_1().text_sm().font_weight(FontWeight::BOLD).child("Sol"))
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
                            .on_click(move |_, _, _| state.borrow_mut().push(Command::Activate(id.clone())))
                            .child(name)
                    }))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(if hotkey_failed { ERROR } else { MUTED }))
                            .child(hotkey),
                    ),
            )
            .child(div().flex_1().min_h_0().overflow_hidden().map(|el| match body {
                Some(view) => el.child(view),
                None => el
                    .p_4()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .child("No plugin here. Turn one on or move one here with `sol --sol plugin/<id>/...`."),
            }))
            .children(handles)
    }
}
