//! Controls shared by Sol's Settings page, the tools' own settings and the
//! action bars: rows, groups, switches, steppers, sliders, segments, dropdowns
//! and buttons; and `theme.rs`, Sol's colours.

pub mod theme;

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    Anchor, AnyElement, AnyView, App, AppContext as _, Bounds, ClickEvent, Context, CursorStyle,
    DragMoveEvent, EmptyView, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
    base::{Button, Popover},
    canvas, div,
    prelude::FluentBuilder as _,
    px, relative, rgb, rgba,
};

const DROPDOWN_WIDTH: f32 = 132.;
/// Every control in a row is this high, so that they line up.
const CONTROL_HEIGHT: f32 = 28.;
/// Fits a row with a control, so that rows are equally high.
const ROW_HEIGHT: f32 = 48.;
const ICONS: &str = "Segoe Fluent Icons";

/// Rows in a rounded box, under an optional title and hint.
pub fn group(
    title: Option<&str>,
    hint: Option<&'static str>,
    rows: Vec<AnyElement>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .when_some(title, |el, title| {
            el.child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(title.to_string())),
            )
        })
        .when_some(hint, |el, hint| {
            el.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(theme::MUTED))
                    .pb(px(6.))
                    .child(hint),
            )
        })
        .child(
            div()
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .child(rows_with_lines(rows)),
        )
}

/// Rows with a line between each two. A tool's view that is one row of a group
/// holds its own rows this way.
pub fn rows_with_lines(rows: Vec<AnyElement>) -> gpui_kit::Div {
    div()
        .flex()
        .flex_col()
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .flex()
                .flex_col()
                .when(index > 0, |el| {
                    el.border_t_1().border_color(rgb(theme::BORDER))
                })
                .child(row)
        }))
}

pub fn setting_row(
    name: &str,
    detail: Option<&str>,
    control: AnyElement,
    warn: bool,
) -> AnyElement {
    div()
        .min_h(px(ROW_HEIGHT))
        .px(px(12.))
        .py(px(8.))
        .flex()
        .gap(px(12.))
        .justify_between()
        .items_center()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(13.))
                        .child(SharedString::from(name.to_string())),
                )
                .when_some(detail, |el, detail| {
                    el.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(if warn { theme::ERROR } else { theme::MUTED }))
                            .child(SharedString::from(detail.to_string())),
                    )
                }),
        )
        .child(control)
        .into_any_element()
}

/// A row that depends on the one above it, set in under it.
pub fn nested(row: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .pl(px(20.))
        .child(row)
        .into_any_element()
}

pub fn toggle(
    id: String,
    on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .w(px(40.))
        .h(px(22.))
        .p(px(3.))
        .rounded(px(11.))
        .flex()
        .flex_none()
        .items_center()
        .map(|el| {
            if on {
                el.justify_end().bg(rgb(theme::ON))
            } else {
                el.justify_start().bg(rgba(0x0000000f))
            }
        })
        .on_click(on_click)
        .child(
            div()
                .size(px(16.))
                .rounded(px(8.))
                .bg(rgb(0xffffff))
                .shadow_sm(),
        )
        .into_any_element()
}

/// A row whose switch is off and can't be turned on: shown, greyed out.
pub fn disabled_toggle_row(name: &str) -> AnyElement {
    let switch = toggle(format!("disabled-{name}"), false, |_, _, _| {});
    div()
        .flex()
        .flex_col()
        .opacity(0.5)
        .child(setting_row(name, None, switch, false))
        .into_any_element()
}

#[derive(Clone, Copy)]
pub struct Steps {
    pub min: f32,
    pub max: f32,
    pub step: f32,
    /// The default, which the reset button goes back to.
    pub reset: f32,
}

/// What a stepper calls with its new value.
pub type OnChange = Rc<dyn Fn(f32, &mut App)>;

/// −/+ around a number, then reset. Every part keeps its size whatever the
/// value, so nothing moves; a part that would do nothing is greyed out. The
/// range and the default show only on hover. `on_change` gets the new value.
pub fn stepper(id: String, value: f32, steps: Steps, on_change: OnChange) -> AnyElement {
    let button = |key: &str, glyph: &'static str, to: f32, enabled: bool| {
        let to = to.clamp(steps.min, steps.max);
        div()
            .id(SharedString::from(format!("{id}-{key}")))
            .size(px(CONTROL_HEIGHT))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .font_family(ICONS)
            .text_size(px(12.))
            .line_height(relative(1.))
            .map(|el| {
                if enabled {
                    el.bg(rgb(theme::CHROME))
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .hover(|style| style.bg(rgb(theme::RAISED)))
                        .on_click({
                            let on_change = on_change.clone();
                            move |_, _, cx| on_change(to, cx)
                        })
                } else {
                    el.text_color(rgb(theme::BORDER))
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                }
            })
            .child(glyph)
    };
    let range = format!("{}–{}", steps.min, steps.max);
    let reset = format!("Reset to {}", steps.reset);
    div()
        .flex()
        .flex_none()
        .gap(px(4.))
        .items_center()
        .child(
            div()
                .id(SharedString::from(format!("{id}-value")))
                .flex()
                .gap(px(4.))
                .items_center()
                .tooltip(tip(range))
                .child(button(
                    "minus",
                    // Remove.
                    "\u{E738}",
                    value - steps.step,
                    value > steps.min,
                ))
                .child(
                    div()
                        .w(px(48.))
                        .text_size(px(12.))
                        .text_center()
                        .child(format!("{}", value.round())),
                )
                .child(button(
                    "plus",
                    // Add.
                    "\u{E710}",
                    value + steps.step,
                    value < steps.max,
                )),
        )
        .child(
            // Undo.
            button("reset", "\u{E7A7}", steps.reset, value != steps.reset).tooltip(tip(reset)),
        )
        .into_any_element()
}

/// Length of a slider's track, logical px.
const SLIDER_WIDTH: f32 = 80.;
const THUMB: f32 = 10.;

/// What a slider's drag carries: the slider's id, so that only it follows.
struct SliderDrag(SharedString);

/// A horizontal slider over 0–1 in steps of `step`: a press sets the value
/// where it lands, and a drag from there follows the pointer, both snapped
/// to a step. `on_change` gets the new value, and
/// `on_release` is called on any release of the left button, held or not.
pub fn slider(
    id: impl Into<SharedString>,
    value: f32,
    step: f32,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
    on_release: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let id = id.into();
    let value = value.clamp(0., 1.);
    let on_change = Rc::new(on_change);
    let on_release = Rc::new(on_release);
    let track = Rc::new(Cell::new(Bounds::<Pixels>::default()));
    let at = move |track: &Cell<Bounds<Pixels>>, x: Pixels| {
        let b = track.get();
        let value = f32::from(x - b.origin.x) / f32::from(b.size.width).max(1.);
        ((value / step).round() * step).clamp(0., 1.)
    };
    div()
        .id(id.clone())
        .w(px(SLIDER_WIDTH + THUMB))
        .h_full()
        .px(px(THUMB / 2.))
        .flex()
        .flex_none()
        .items_center()
        .cursor(CursorStyle::PointingHand)
        .on_mouse_down(MouseButton::Left, {
            let (on_change, track) = (on_change.clone(), track.clone());
            move |event: &MouseDownEvent, window, cx| {
                on_change(at(&track, event.position.x), window, cx);
                cx.stop_propagation();
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let on_release = on_release.clone();
            move |_, window, cx| on_release(window, cx)
        })
        .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
            on_release(window, cx)
        })
        .on_drag(SliderDrag(id.clone()), |_, _, _, cx| cx.new(|_| EmptyView))
        .on_drag_move({
            let (id, track) = (id.clone(), track.clone());
            move |event: &DragMoveEvent<SliderDrag>, window, cx| {
                if event.drag(cx).0 == id {
                    on_change(at(&track, event.event.position.x), window, cx);
                }
            }
        })
        .child(
            div()
                .relative()
                .w(px(SLIDER_WIDTH))
                .h(px(4.))
                .rounded(px(2.))
                .bg(rgb(theme::BORDER))
                .child(
                    canvas(move |bounds, _, _| track.set(bounds), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(px(SLIDER_WIDTH * value))
                        .rounded(px(2.))
                        .bg(rgb(theme::MUTED)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(2. - THUMB / 2.))
                        .left(px(SLIDER_WIDTH * value - THUMB / 2.))
                        .size(px(THUMB))
                        .rounded(px(THUMB / 2.))
                        .bg(rgb(theme::BACKGROUND))
                        .border_1()
                        .border_color(rgb(theme::MUTED)),
                ),
        )
        .into_any_element()
}

/// A hover tooltip with one line of text.
pub fn tip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = SharedString::from(text);
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

pub struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(rgb(theme::SOLID))
            .text_color(rgb(theme::SOLID_FOREGROUND))
            .text_size(px(11.))
            .child(self.0.clone())
    }
}

/// Choices side by side in one box, made with [`segment`]: a box sets them
/// apart from buttons, which do something.
pub fn segments(choices: impl IntoIterator<Item = AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .h(px(CONTROL_HEIGHT))
        .p(px(2.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::CHROME))
        .children(choices)
        .into_any_element()
}

fn segment_box(id: String, caption: &'static str) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(SharedString::from(id))
        .h_full()
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .text_size(px(12.))
        .child(caption)
}

pub fn segment(
    id: String,
    caption: &'static str,
    on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    segment_box(id, caption)
        .map(|el| {
            if on {
                el.bg(rgb(theme::SOLID))
                    .text_color(rgb(theme::SOLID_FOREGROUND))
            } else {
                el.text_color(rgb(theme::FOREGROUND))
                    .hover(|style| style.bg(rgb(theme::BORDER)))
            }
        })
        .on_click(on_click)
        .into_any_element()
}

/// A button that shows the picked choice and opens the list of them.
pub fn dropdown<T: Copy + PartialEq + 'static>(
    id: &str,
    choices: &'static [(T, &'static str)],
    picked: T,
    on_pick: impl Fn(T, &mut App) + 'static,
) -> AnyElement {
    let caption = choices
        .iter()
        .find(|(choice, _)| *choice == picked)
        .map_or("", |(_, label)| label);
    let trigger = Button::new(SharedString::from(format!("{id}-button")))
        .w(px(DROPDOWN_WIDTH))
        .h(px(CONTROL_HEIGHT))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_between()
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::BACKGROUND))
        .text_size(px(12.))
        .text_color(rgb(theme::FOREGROUND))
        .child(caption)
        .child(
            div()
                .font_family(ICONS)
                .text_size(px(10.))
                .line_height(relative(1.))
                .text_color(rgb(theme::DIM))
                // ChevronDown.
                .child("\u{E70D}"),
        );
    let on_pick = Rc::new(on_pick);
    let item_id = id.to_string();
    Popover::new(SharedString::from(id.to_string()))
        .anchor(Anchor::TopRight)
        .offset(px(4.))
        .trigger(trigger)
        .content(move |_, _, cx| {
            let popover = cx.entity();
            div()
                .w(px(DROPDOWN_WIDTH))
                .p(px(4.))
                .flex()
                .flex_col()
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .bg(rgb(theme::BACKGROUND))
                .shadow_md()
                .children(choices.iter().enumerate().map(|(index, &(choice, label))| {
                    let (popover, on_pick) = (popover.clone(), on_pick.clone());
                    div()
                        .id(SharedString::from(format!("{item_id}-{index}")))
                        .h(px(26.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .rounded(px(5.))
                        .text_size(px(12.))
                        .text_color(rgb(theme::FOREGROUND))
                        .when(choice == picked, |el| el.bg(rgba(theme::SELECTED)))
                        .hover(|style| style.bg(rgb(theme::RAISED)))
                        .on_click(move |_, window, cx| {
                            popover.update(cx, |popover, cx| popover.dismiss(window, cx));
                            on_pick(choice, cx);
                        })
                        .child(label)
                }))
        })
        .into_any_element()
}

/// A place the tool doesn't allow: shown, greyed out, not clickable.
pub fn disabled_segment(id: String, caption: &'static str) -> AnyElement {
    segment_box(id, caption)
        .text_color(rgb(theme::DIM))
        .opacity(0.5)
        .into_any_element()
}

/// A button whose size doesn't change with its label or state.
pub fn fixed_button(
    id: String,
    label: &'static str,
    enabled: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(SharedString::from(id))
        .w(px(64.))
        .h(px(CONTROL_HEIGHT))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_size(px(12.))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .map(|el| {
            if enabled {
                el.bg(rgb(theme::CHROME))
                    .text_color(rgb(theme::FOREGROUND))
                    .hover(|style| style.bg(rgb(theme::RAISED)))
            } else {
                el.text_color(rgb(theme::BORDER))
            }
        })
        .child(label)
}

/// A plain text button; `danger` for one that stops something.
pub fn button(
    id: impl Into<SharedString>,
    label: &'static str,
    danger: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id.into())
        .flex_none()
        .h(px(CONTROL_HEIGHT))
        .px(px(14.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(px(12.))
        .bg(rgb(theme::CHROME))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .text_color(rgb(if danger {
            theme::ERROR
        } else {
            theme::FOREGROUND
        }))
        .hover(|style| style.bg(rgb(theme::RAISED)))
        .on_click(on_click)
        .child(label)
        .into_any_element()
}
