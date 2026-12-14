//! Controls shared by Sol's Settings page and the tools' own settings: rows,
//! groups, switches, steppers, segments and buttons; and `theme.rs`, Sol's colours.

pub mod theme;

use std::rc::Rc;

use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, ClickEvent, Context, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgb, rgba,
};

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
                .flex()
                .flex_col()
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .children(rows),
        )
}

pub fn setting_row(
    name: &str,
    detail: Option<&str>,
    control: AnyElement,
    warn: bool,
) -> AnyElement {
    div()
        .px(px(12.))
        .py(px(10.))
        .flex()
        .gap(px(12.))
        .justify_between()
        .items_center()
        .border_b_1()
        .border_color(rgb(theme::BORDER))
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
    let button = |key: &str, glyph: &'static str, icon: bool, to: f32, enabled: bool| {
        let to = to.clamp(steps.min, steps.max);
        div()
            .id(SharedString::from(format!("{id}-{key}")))
            .w(px(26.))
            .h(px(26.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .text_size(px(if icon { 12. } else { 14. }))
            .when(icon, |el| el.font_family("Segoe Fluent Icons"))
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
                    "−",
                    false,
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
                    "+",
                    false,
                    value + steps.step,
                    value < steps.max,
                )),
        )
        .child(
            // Segoe Fluent Icons: Undo.
            button("reset", "\u{E7A7}", true, steps.reset, value != steps.reset)
                .tooltip(tip(reset)),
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

pub fn segment(
    id: String,
    caption: &'static str,
    on: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .h(px(26.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(px(12.))
        .bg(rgb(if on { theme::SOLID } else { theme::CHROME }))
        .text_color(rgb(if on {
            theme::SOLID_FOREGROUND
        } else {
            theme::FOREGROUND
        }))
        .on_click(on_click)
        .child(caption)
        .into_any_element()
}

/// A place the tool doesn't allow: shown, greyed out, not clickable.
pub fn disabled_segment(id: String, caption: &'static str) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .h(px(26.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(px(12.))
        .bg(rgb(theme::CHROME))
        .text_color(rgb(theme::DIM))
        .opacity(0.5)
        .child(caption)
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
        .h(px(28.))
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
        .h(px(28.))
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
