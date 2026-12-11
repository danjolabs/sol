//! Settings (PRD H6): each tool on or off and where it goes among the places
//! it allows; each panel on or off, its size and margins, its hotkey
//! (read-only here: set in settings.json, applied on restart). The panels
//! share one section: pick one on a small map of the screen, and its
//! settings show beside it. Every change
//! is a `Command`, so the host applies it and saves `%APPDATA%\sol\settings.json`.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
    px, rgb, rgba,
};

use super::{Command, Panel, Place, Shared, ToolInfo, theme};

pub struct SettingsView {
    state: Shared,
    /// The panel whose settings show in the Panels section.
    panel: Place,
}

impl SettingsView {
    pub fn new(state: Shared, cx: &mut Context<Self>) -> Self {
        let revision = state.borrow().revision.clone();
        cx.spawn(async move |this, cx| {
            let mut seen = revision.get();
            loop {
                seen = revision.changed(seen).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { state, panel: Place::Left }
    }
}

/// A click handler that queues `command`.
fn send(state: &Shared, command: Command) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let state = state.clone();
    move |_, _, _| state.borrow_mut().push(command.clone())
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (tools, panels) = {
            let s = self.state.borrow();
            (s.tools.clone(), s.panels.clone())
        };
        let state = &self.state;
        let panel = &panels[self.panel.index()];
        div()
            .id("settings-page")
            .size_full()
            .overflow_y_scroll()
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child("Settings"))
            .child(group(
                "Tools",
                Some("Off takes a tool out of its panel. Greyed-out places are ones the tool doesn't allow."),
                tools.iter().map(|t| tool_row(state, t)).collect(),
            ))
            .child(group(
                "Panels",
                Some("Pick a panel on the screen to change it. Dimmed: turned off."),
                vec![
                    div()
                        .p(px(12.))
                        .flex()
                        .gap(px(20.))
                        .items_start()
                        .child(self.panel_map(&panels, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .max_w(px(560.))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .pb(px(4.))
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(panel.place.label_title()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(rgb(theme::BORDER))
                                        .children(panel_rows(state, panel)),
                                ),
                        )
                        .into_any_element(),
                ],
            ))
            .child(group(
                "Sol",
                None,
                vec![setting_row(
                    "Quit Sol",
                    "Closing this window keeps Sol running in the tray. Quitting stops the hotkeys and panels.",
                    div()
                        .id("quit")
                        .h(px(28.))
                        .px(px(14.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .bg(rgb(theme::CHROME))
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .text_color(rgb(theme::ERROR))
                        .hover(|style| style.bg(rgb(theme::RAISED)))
                        .on_click(send(state, Command::Quit))
                        .child("Quit")
                        .into_any_element(),
                    false,
                )],
            ))
    }
}

impl SettingsView {
    /// The screen as a square with a button on each edge where a panel sits:
    /// side panels full height, center panels short and centered.
    fn panel_map(&self, panels: &[Panel], cx: &mut Context<Self>) -> impl IntoElement {
        const SIZE: f32 = 120.;
        const INSET: f32 = 6.;
        const THICK: f32 = 18.;
        div()
            .relative()
            .flex_none()
            .size(px(SIZE))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::BACKGROUND))
            .children(Place::ALL.map(|place| {
                let on = place == self.panel;
                let enabled = panels[place.index()].enabled;
                let button = div()
                    .id(SharedString::from(format!("panel-map-{}", place.as_str())))
                    .absolute()
                    .rounded(px(4.))
                    .bg(rgb(if on { theme::SOLID } else { theme::RAISED }))
                    .when(!enabled, |el| el.opacity(0.4))
                    .when(!on, |el| el.hover(|style| style.bg(rgb(theme::BORDER))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.panel = place;
                        cx.notify();
                    }));
                let edge = px(INSET);
                // Center panels stop short of the side panels.
                let span = px(INSET + THICK + 6.);
                match place {
                    Place::Left => button.left(edge).top(edge).bottom(edge).w(px(THICK)),
                    Place::Right => button.right(edge).top(edge).bottom(edge).w(px(THICK)),
                    Place::Top => button.top(edge).left(span).right(span).h(px(THICK)),
                    Place::Bottom => button.bottom(edge).left(span).right(span).h(px(THICK)),
                }
            }))
    }
}

fn tool_row(state: &Shared, t: &ToolInfo) -> AnyElement {
    let detail = if t.needs_focus { "Takes the keyboard" } else { "Leaves the keyboard to the app underneath" };
    let places = div().flex().gap(px(4.)).children(Place::ALL.map(|place| {
        let id = format!("place-{}-{}", t.id, place.as_str());
        if t.places.contains(&place) {
            segment(id, place.short_label(), t.place == place, send(state, Command::SetToolPlace(t.id.clone(), place)))
        } else {
            disabled_segment(id, place.short_label())
        }
    }));
    let control = div()
        .flex()
        .gap(px(12.))
        .items_center()
        .child(places)
        .child(toggle(format!("tool-{}", t.id), t.enabled, send(state, Command::SetTool(t.id.clone(), !t.enabled))))
        .into_any_element();
    setting_row(&t.name, detail, control, false)
}

/// Enabled and hotkey, size, margins. A side panel is full height, sized by
/// width; a center panel is sized by width and height, and centered.
fn panel_rows(state: &Shared, p: &Panel) -> Vec<AnyElement> {
    let place = p.place;
    let side = place.is_side();
    let (width, height, margin_x, margin_y) = (p.width, p.height, p.margin_x, p.margin_y);
    let hotkey = match (&p.hotkey, &p.hotkey_error) {
        (Some(chord), _) => format!("{chord} shows and hides it. Off: the hotkey does nothing."),
        (None, error) => format!(
            "No hotkey: {}. Set \"hotkey\" for this panel in settings.json and restart Sol.",
            error.as_deref().unwrap_or("not registered")
        ),
    };
    let size = move |w: f32, h: f32| Command::SetSize { place, width: w, height: h };
    let margins = move |x: f32, y: f32| Command::SetMargins { place, margin_x: x, margin_y: y };

    let mut rows = vec![
        setting_row(
            "Enabled",
            &hotkey,
            toggle(format!("panel-{}", place.as_str()), p.enabled, send(state, Command::SetPanel(place, !p.enabled))),
            p.hotkey.is_none(),
        ),
        setting_row(
            "Width",
            if side {
                if place == Place::Left {
                    "Also drag the panel's right edge (px)."
                } else {
                    "Also drag the panel's left edge (px)."
                }
            } else {
                "Also drag the panel's left or right edge (px)."
            },
            stepper(
                state,
                format!("{}-width", place.as_str()),
                width,
                Steps { min: 240., max: 1600., step: 20., reset: if side { 380. } else { 420. } },
                Rc::new(move |w| size(w, height)),
            ),
            false,
        ),
    ];
    if !side {
        rows.push(setting_row(
            "Height",
            if place == Place::Top {
                "Also drag the panel's bottom edge (px)."
            } else {
                "Also drag the panel's top edge (px)."
            },
            stepper(
                state,
                format!("{}-height", place.as_str()),
                height,
                Steps { min: 120., max: 1000., step: 20., reset: 220. },
                Rc::new(move |h| size(width, h)),
            ),
            false,
        ));
    }
    let (y_name, y_detail) = match place {
        Place::Left | Place::Right => ("Margin top & bottom", "Gap to the top and bottom of the work area (px)."),
        Place::Top => ("Margin top", "Gap to the top of the work area (px)."),
        Place::Bottom => ("Margin bottom", "Gap to the bottom of the work area (px)."),
    };
    rows.push(setting_row(
        y_name,
        y_detail,
        stepper(
            state,
            format!("{}-margin-y", place.as_str()),
            margin_y,
            Steps::MARGIN,
            Rc::new(move |y| margins(margin_x, y)),
        ),
        false,
    ));
    if side {
        let (x_name, x_detail) = if place == Place::Left {
            ("Margin left", "Gap to the left edge of the screen (px).")
        } else {
            ("Margin right", "Gap to the right edge of the screen (px).")
        };
        rows.push(setting_row(
            x_name,
            x_detail,
            stepper(
                state,
                format!("{}-margin-x", place.as_str()),
                margin_x,
                Steps::MARGIN,
                Rc::new(move |x| margins(x, margin_y)),
            ),
            false,
        ));
    }
    rows
}

fn group(title: &'static str, hint: Option<&'static str>, rows: Vec<AnyElement>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(title))
        .when_some(hint, |el, hint| {
            el.child(div().text_size(px(12.)).text_color(rgb(theme::MUTED)).pb(px(6.)).child(hint))
        })
        .child(div().flex().flex_col().rounded(px(8.)).border_1().border_color(rgb(theme::BORDER)).children(rows))
}

fn setting_row(name: &str, detail: &str, control: AnyElement, warn: bool) -> AnyElement {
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
                .child(div().text_size(px(13.)).child(SharedString::from(name.to_string())))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(if warn { theme::ERROR } else { theme::MUTED }))
                        .child(SharedString::from(detail.to_string())),
                ),
        )
        .child(control)
        .into_any_element()
}

fn toggle(id: String, on: bool, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .w(px(40.))
        .h(px(22.))
        .p(px(3.))
        .rounded(px(11.))
        .flex()
        .flex_none()
        .items_center()
        .map(|el| if on { el.justify_end().bg(rgb(theme::ON)) } else { el.justify_start().bg(rgba(0x0000000f)) })
        .on_click(on_click)
        .child(div().size(px(16.)).rounded(px(8.)).bg(rgb(0xffffff)).shadow_sm())
        .into_any_element()
}

#[derive(Clone, Copy)]
struct Steps {
    min: f32,
    max: f32,
    step: f32,
    reset: f32,
}

impl Steps {
    const MARGIN: Steps = Steps { min: 0., max: 400., step: 8., reset: 0. };
}

/// −/+ buttons around a number, and a reset button.
fn stepper(state: &Shared, id: String, value: f32, steps: Steps, command: Rc<dyn Fn(f32) -> Command>) -> AnyElement {
    let button = |key: &str, glyph: &'static str, to: f32| {
        let to = to.clamp(steps.min, steps.max);
        div()
            .id(SharedString::from(format!("{id}-{key}")))
            .w(px(26.))
            .h(px(26.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .text_size(px(14.))
            .bg(rgb(theme::CHROME))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .hover(|style| style.bg(rgb(theme::RAISED)))
            .on_click(send(state, command(to)))
            .child(glyph)
    };
    div()
        .flex()
        .gap(px(4.))
        .items_center()
        .child(button("minus", "−", value - steps.step))
        .child(div().w(px(40.)).text_size(px(12.)).text_center().child(format!("{}", value.round())))
        .child(button("plus", "+", value + steps.step))
        .child(button("reset", if steps.reset == 0. { "0" } else { "↺" }, steps.reset))
        .into_any_element()
}

fn segment(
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
        .text_color(rgb(if on { theme::SOLID_FOREGROUND } else { theme::FOREGROUND }))
        .on_click(on_click)
        .child(caption)
        .into_any_element()
}

/// A place the tool doesn't allow: shown, greyed out, not clickable.
fn disabled_segment(id: String, caption: &'static str) -> AnyElement {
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
