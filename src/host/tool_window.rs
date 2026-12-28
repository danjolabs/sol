//! A `normal` tool's own window: its root view, where it opens, and what of
//! it `state.json` keeps.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Context, DisplayId, Div, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, Render, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, point, prelude::FluentBuilder as _, px, rgb, rgba, size,
};

use sol_core::{
    ToolView, WindowType,
    ui::{self, theme},
};

use super::{
    Command, Panel, Shared,
    files::state::{WindowMode, WindowState},
    main_window::title_bar,
};
use crate::platform::win;

pub struct ToolRoot {
    state: Shared,
    id: String,
    title: SharedString,
    pub view: Option<Rc<dyn ToolView>>,
    focus: FocusHandle,
}

impl ToolRoot {
    pub fn new(state: Shared, id: String, title: SharedString, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            id,
            title,
            view: None,
            focus: cx.focus_handle(),
        }
    }

    /// Under the tool: the pin, on the right.
    fn bottom_bar(&self) -> impl IntoElement {
        let pinned = self.state.borrow().tool(&self.id).is_some_and(|t| t.pinned);
        let state = self.state.clone();
        let id = self.id.clone();
        action_bar(
            [],
            cfg!(windows).then(|| {
                pin_button(pinned, move |_, _, _| {
                    state
                        .borrow_mut()
                        .push(Command::SetToolPinned(id.clone(), !pinned))
                })
            }),
        )
    }

    pub fn focus_tool(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.view.clone() {
            Some(view) => view.focus(window, cx),
            None => window.focus(&self.focus, cx),
        }
    }
}

impl Render for ToolRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BACKGROUND))
            .text_color(rgb(theme::FOREGROUND))
            .child(title_bar(self.title.clone()))
            .child(div().flex_1().min_h_0().overflow_hidden().map(|el| {
                match &self.view {
                    Some(view) => el.child(view.view()),
                    None => el
                        .p_4()
                        .text_sm()
                        .text_color(rgb(theme::DIM))
                        .child("This tool is off. Turn it on in Sol's Settings."),
                }
            }))
            .child(self.bottom_bar())
    }
}

/// The strip under a tool, in its own window or a panel, with controls at
/// its start and actions at its end.
pub(super) fn action_bar(
    start: impl IntoIterator<Item = AnyElement>,
    end: impl IntoIterator<Item = AnyElement>,
) -> impl IntoElement {
    div()
        .h(px(24.))
        .flex_none()
        .flex()
        .pl(px(6.))
        .bg(rgb(theme::CHROME))
        .border_t_1()
        .border_color(rgb(theme::BORDER))
        .children(start)
        .child(div().flex_1())
        .children(end)
}

/// An action bar button showing a Segoe Fluent Icons glyph; `on` draws it
/// as a switch that is on.
pub(super) fn icon_button(id: &'static str, glyph: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(28.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .font_family("Segoe Fluent Icons")
        .text_size(px(12.))
        .text_color(rgb(if on { theme::FOREGROUND } else { theme::MUTED }))
        .hover(|style| {
            style
                .bg(rgba(theme::HOVER))
                .text_color(rgb(theme::FOREGROUND))
        })
        .child(ui::icon(glyph))
}

/// The action bar's pin; `on_click` flips `pinned`.
pub(super) fn pin_button(
    pinned: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    // Segoe Fluent Icons: Unpin while pinned, Pin otherwise.
    let glyph = if pinned { "\u{E77A}" } else { "\u{E718}" };
    icon_button("pin", glyph, pinned)
        .on_click(on_click)
        .into_any_element()
}

/// Opened hidden where the system can; `ToolRoot` draws the title bar. Maximized and fullscreen are
/// applied when it is first shown: GPUI applies them to a hidden window only
/// through `activate_window`, which also sends a synthetic Alt press.
pub fn options(
    title: &str,
    bounds: Bounds<Pixels>,
    display_id: Option<DisplayId>,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title.to_string().into()),
            appears_transparent: cfg!(any(windows, target_os = "macos")),
            traffic_light_position: cfg!(target_os = "macos").then(|| point(px(12.), px(12.))),
        }),
        kind: WindowType::Normal.into(),
        focus: false,
        show: false,
        display_id,
        window_min_size: Some(size(px(320.), px(200.))),
        app_id: Some("danjolabs-sol".into()),
        ..Default::default()
    }
}

/// Where a tool's window opens: where it was, moved onto the nearest display
/// if no display shows any of it; else where its place's panel would be.
/// The display matters: GPUI moves bounds that aren't on the display it is
/// given to that display's default spot.
pub fn placement(
    saved: Option<&WindowState>,
    panel: &Panel,
    cx: &App,
) -> (Bounds<Pixels>, Option<DisplayId>) {
    let displays = cx.displays();
    if let Some(saved) = saved {
        let bounds = Bounds::new(
            point(px(saved.x), px(saved.y)),
            size(px(saved.width), px(saved.height)),
        );
        if let Some(display) = displays.iter().find(|d| d.bounds().intersects(&bounds)) {
            return (bounds, Some(display.id()));
        }
        let center = bounds.center();
        let nearest = displays
            .iter()
            .min_by(|a, b| distance(center, a.bounds()).total_cmp(&distance(center, b.bounds())));
        if let Some(display) = nearest {
            return (clamp(bounds, display.visible_bounds()), Some(display.id()));
        }
    }
    let Some(display) = cx.primary_display() else {
        return (
            Bounds::centered(None, size(px(panel.width), px(600.)), cx),
            None,
        );
    };
    let area = display.visible_bounds();
    let logical = win::Rect {
        left: f32::from(area.origin.x) as i32,
        top: f32::from(area.origin.y) as i32,
        right: f32::from(area.origin.x + area.size.width) as i32,
        bottom: f32::from(area.origin.y + area.size.height) as i32,
    };
    let r = panel.rect(logical, 1.);
    let bounds = Bounds::new(
        point(px(r.left as f32), px(r.top as f32)),
        size(px((r.right - r.left) as f32), px((r.bottom - r.top) as f32)),
    );
    (bounds, Some(display.id()))
}

/// Squared distance from a point to a rectangle (0 inside it).
fn distance(p: Point<Pixels>, r: Bounds<Pixels>) -> f32 {
    let (x, y) = (f32::from(p.x), f32::from(p.y));
    let (left, top) = (f32::from(r.origin.x), f32::from(r.origin.y));
    let (right, bottom) = (
        left + f32::from(r.size.width),
        top + f32::from(r.size.height),
    );
    let dx = (left - x).max(0.).max(x - right);
    let dy = (top - y).max(0.).max(y - bottom);
    dx * dx + dy * dy
}

/// Moves (and shrinks, if it must) `b` into `area`.
fn clamp(b: Bounds<Pixels>, area: Bounds<Pixels>) -> Bounds<Pixels> {
    let width = b.size.width.min(area.size.width);
    let height = b.size.height.min(area.size.height);
    let x = b
        .origin
        .x
        .max(area.origin.x)
        .min(area.origin.x + area.size.width - width);
    let y = b
        .origin
        .y
        .max(area.origin.y)
        .min(area.origin.y + area.size.height - height);
    Bounds::new(point(x, y), size(width, height))
}

pub fn window_state(bounds: WindowBounds) -> WindowState {
    let (mode, b) = match bounds {
        WindowBounds::Windowed(b) => (WindowMode::Windowed, b),
        WindowBounds::Maximized(b) => (WindowMode::Maximized, b),
        WindowBounds::Fullscreen(b) => (WindowMode::Fullscreen, b),
    };
    WindowState {
        mode,
        pinned: false,
        x: f32::from(b.origin.x),
        y: f32::from(b.origin.y),
        width: f32::from(b.size.width),
        height: f32::from(b.size.height),
    }
}
