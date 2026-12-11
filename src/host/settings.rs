//! The Settings page: a list of sections (General, Panels, one per tool) and
//! the picked section. Every change is a `Command` for the host, which applies
//! and saves it.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
    px, rgb, rgba,
};

use super::{Command, Kind, Panel, Place, Shared, ToolInfo, theme};

/// The panels column, and the map in it (16:9).
const PANELS_WIDTH: f32 = 470.;
const MAP_HEIGHT: f32 = PANELS_WIDTH * 9. / 16.;
/// Room around the panels on the map, where margins are written.
const MAP_INSET: f32 = 16.;
/// Panels are drawn at fixed sizes, big enough to carry their size, not to scale.
const MAP_SIDE_WIDTH: f32 = 94.;
const MAP_CENTER_HEIGHT: f32 = 70.;
const MAP_SPACING: f32 = 8.;

#[derive(Clone, PartialEq, Eq)]
enum Section {
    General,
    Panels,
    /// A tool's page, by id.
    Tool(String),
}

pub struct SettingsView {
    state: Shared,
    section: Section,
    /// The panel whose size and margins show in the Panels section.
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
        Self { state, section: Section::General, panel: Place::Left }
    }
}

/// A click handler that queues `command`.
fn send(state: &Shared, command: Command) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let state = state.clone();
    move |_, _, _| state.borrow_mut().push(command.clone())
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tools = self.state.borrow().tools.clone();
        if let Section::Tool(id) = &self.section
            && !tools.iter().any(|t| &t.id == id)
        {
            self.section = Section::General;
        }
        let page = match self.section.clone() {
            Section::General => self.general().into_any_element(),
            Section::Panels => self.panels_section(cx).into_any_element(),
            Section::Tool(id) => match tools.iter().find(|t| t.id == id) {
                Some(tool) => self.tool_section(tool).into_any_element(),
                None => div().into_any_element(),
            },
        };
        div()
            .size_full()
            .flex()
            .child(self.section_list(&tools, cx))
            .child(
                div()
                    .id("settings-section")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .px(px(32.))
                    .py(px(24.))
                    .child(page),
            )
    }
}

impl SettingsView {
    fn section_list(&self, tools: &[ToolInfo], cx: &mut Context<Self>) -> impl IntoElement {
        let item = |section: Section, label: String, cx: &mut Context<Self>| {
            let on = self.section == section;
            let id = match &section {
                Section::General => "section-general".to_string(),
                Section::Panels => "section-panels".to_string(),
                Section::Tool(id) => format!("section-tool-{id}"),
            };
            div()
                .id(SharedString::from(id))
                .px(px(8.))
                .py(px(5.))
                .rounded(px(5.))
                .text_size(px(13.))
                .truncate()
                .map(|el| if on { el.bg(rgba(theme::SELECTED)) } else { el })
                .text_color(rgb(if on { theme::FOREGROUND } else { theme::MUTED }))
                .hover(|s| s.bg(rgba(theme::HOVER)).text_color(rgb(theme::FOREGROUND)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.section = section.clone();
                    cx.notify();
                }))
                .child(label)
        };
        div()
            .id("settings-sections")
            .w(px(190.))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(8.))
            .py(px(12.))
            .border_r_1()
            .border_color(rgb(theme::BORDER))
            .child(item(Section::General, "General".into(), cx))
            .child(item(Section::Panels, "Panels".into(), cx))
            .child(
                div()
                    .px(px(8.))
                    .pt(px(12.))
                    .pb(px(4.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::MUTED))
                    .child("TOOLS"),
            )
            .children(tools.iter().map(|t| item(Section::Tool(t.id.clone()), t.name.clone(), cx)))
    }

    fn general(&self) -> impl IntoElement {
        let state = &self.state;
        let hidden = self.state.borrow().hide_from_capture;
        let capture = setting_row(
            "Hide from screen capture",
            "Screen sharing in calls, recorders and screenshots show what is behind Sol's panels and tool windows.",
            toggle("hide-from-capture".into(), hidden, send(state, Command::SetHideFromCapture(!hidden))),
            false,
        );
        let quit = setting_row(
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
        );
        section(
            "General",
            "Applies to all of Sol.",
            vec![group(None, None, vec![capture, quit]).into_any_element()],
        )
    }

    fn panels_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panels = self.state.borrow().panels.clone();
        let panel = &panels[self.panel.index()];
        section(
            "Panels",
            "Docked to the screen edges, for popup tools. Pick a panel on the map or in the list. \
             Hotkeys are set in settings.json.",
            vec![
                self.panel_map(&panels, cx).into_any_element(),
                panel_editor(&self.state, panel).into_any_element(),
                self.panel_list(&panels, cx).into_any_element(),
            ],
        )
        .w(px(PANELS_WIDTH))
    }

    fn tool_section(&self, tool: &ToolInfo) -> impl IntoElement {
        section(
            &tool.name,
            "Off takes it out of its panel or hides its window. Greyed-out places are ones it doesn't allow. \
             Window type and hotkey are set in settings.json and applied on restart.",
            vec![group(None, None, vec![tool_row(&self.state, tool)]).into_any_element()],
        )
    }

    /// The screen, with each panel's size and each margin in the gap it makes.
    /// Not to scale, so every number has room.
    fn panel_map(&self, panels: &[Panel], cx: &mut Context<Self>) -> impl IntoElement {
        let (w, h, inset, side, center, spacing) =
            (PANELS_WIDTH, MAP_HEIGHT, MAP_INSET, MAP_SIDE_WIDTH, MAP_CENTER_HEIGHT, MAP_SPACING);
        let center_left = inset + side + spacing;
        let center_width = w - 2. * center_left;
        // (left, top, width, height) of each panel.
        let rect = |place: Place| match place {
            Place::Left => (inset, inset, side, h - 2. * inset),
            Place::Right => (w - inset - side, inset, side, h - 2. * inset),
            Place::Top => (center_left, inset, center_width, center),
            Place::Bottom => (center_left, h - inset - center, center_width, center),
        };
        let label = |text: String, (left, top, width, height): (f32, f32, f32, f32)| {
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .h(px(height))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.))
                .text_color(rgb(theme::DIM))
                .child(text)
        };

        let mut map = div()
            .relative()
            .flex_none()
            .w(px(w))
            .h(px(h))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(0xfafafa));
        for p in panels {
            let place = p.place;
            let (left, top, width, height) = rect(place);
            let on = place == self.panel;
            let size = if place.is_side() {
                format!("{} × full", p.width)
            } else {
                format!("{} × {}", p.width, p.height)
            };
            map = map.child(
                div()
                    .id(SharedString::from(format!("panel-map-{}", place.as_str())))
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(width))
                    .h(px(height))
                    .rounded(px(5.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .bg(rgb(if on { theme::SOLID } else { theme::RAISED }))
                    .text_color(rgb(if on { theme::SOLID_FOREGROUND } else { theme::MUTED }))
                    .when(!p.enabled, |el| el.opacity(0.4))
                    .when(!on, |el| el.hover(|style| style.bg(rgb(theme::BORDER))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.panel = place;
                        cx.notify();
                    }))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(size))
                    .when(!p.enabled, |el| el.child(div().text_size(px(11.)).child("off"))),
            );
            // Margins, in the gaps around the panel, zero included. A side
            // panel's top and bottom margin is one setting, shown on both ends.
            let top = (left, 0., width, inset);
            let bottom = (left, h - inset, width, inset);
            let ends: &[_] = match place {
                Place::Left | Place::Right => &[top, bottom],
                Place::Top => &[top],
                Place::Bottom => &[bottom],
            };
            for &at in ends {
                map = map.child(label(format!("{}", p.margin_y), at));
            }
            if place.is_side() {
                let x = if place == Place::Left { 0. } else { w - inset };
                map = map.child(label(format!("{}", p.margin_x), (x, inset, inset, h - 2. * inset)));
            }
        }
        map
    }

    /// Every panel's switch and hotkey, so all of them show at once. A row
    /// also picks the panel, like the map.
    fn panel_list(&self, panels: &[Panel], cx: &mut Context<Self>) -> impl IntoElement {
        let state = &self.state;
        div().flex().flex_col().rounded(px(8.)).border_1().border_color(rgb(theme::BORDER)).children(
            panels.iter().map(|p| {
                let place = p.place;
                let hotkey = match (&p.hotkey, &p.hotkey_error) {
                    (Some(chord), _) => div()
                        .px(px(5.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .bg(rgb(theme::CHROME))
                        .font_family("Consolas")
                        .text_size(px(11.))
                        .child(SharedString::from(chord.clone())),
                    (None, error) => div().text_size(px(11.)).text_color(rgb(theme::ERROR)).truncate().child(
                        SharedString::from(format!("No hotkey: {}", error.as_deref().unwrap_or("not registered"))),
                    ),
                };
                div()
                    .id(SharedString::from(format!("panel-row-{}", place.as_str())))
                    .px(px(12.))
                    .py(px(7.))
                    .flex()
                    .gap(px(10.))
                    .items_center()
                    .when(place != Place::Bottom, |el| el.border_b_1().border_color(rgb(theme::BORDER)))
                    .when(place == self.panel, |el| el.bg(rgba(theme::SELECTED)))
                    .hover(|style| style.bg(rgba(theme::HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.panel = place;
                        cx.notify();
                    }))
                    .child(div().flex_1().min_w_0().text_size(px(13.)).child(place.label_title()))
                    .child(hotkey)
                    .child(toggle(
                        format!("panel-{}", place.as_str()),
                        p.enabled,
                        send(state, Command::SetPanel(place, !p.enabled)),
                    ))
            }),
        )
    }
}

fn tool_row(state: &Shared, t: &ToolInfo) -> AnyElement {
    let kind = match t.kind {
        Kind::Popup => "In a panel",
        Kind::Normal => "Own window, opening at the place picked",
    };
    let focus = if t.takes_focus { "takes the keyboard" } else { "leaves the keyboard to the app underneath" };
    let hotkey = match (&t.hotkey, &t.hotkey_error) {
        (Some(chord), _) => format!("; {chord}"),
        (None, Some(error)) => format!("; no hotkey: {error}"),
        (None, None) => String::new(),
    };
    let detail = format!("{kind}; {focus}{hotkey}");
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
        .child(segment(
            format!("focus-{}", t.id),
            "Focus",
            t.takes_focus,
            send(state, Command::SetToolFocus(t.id.clone(), !t.takes_focus)),
        ))
        .child(toggle(format!("tool-{}", t.id), t.enabled, send(state, Command::SetTool(t.id.clone(), !t.enabled))))
        .into_any_element();
    setting_row(&t.name, &detail, control, t.hotkey_error.is_some())
}

/// The picked panel's size and margins.
fn panel_editor(state: &Shared, p: &Panel) -> impl IntoElement {
    let place = p.place;
    let limits = place.limits();
    let (width, height, margin_x, margin_y) = (p.width, p.height, p.margin_x, p.margin_y);
    let size = move |w: f32, h: f32| Command::SetSize { place, width: w, height: h };
    let margins = move |x: f32, y: f32| Command::SetMargins { place, margin_x: x, margin_y: y };
    let field = |name: &'static str, control: AnyElement| {
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().text_size(px(11.)).text_color(rgb(theme::MUTED)).child(name))
            .child(control)
    };
    let id = |what: &str| format!("{}-{what}", place.as_str());

    let mut fields = vec![field(
        "Width",
        stepper(
            state,
            id("width"),
            width,
            Steps { min: limits.width.0, max: limits.width.1, step: 20., reset: limits.default_width },
            Rc::new(move |w| size(w, height)),
        ),
    )];
    if let Some((min, max)) = limits.height {
        fields.push(field(
            "Height",
            stepper(
                state,
                id("height"),
                height,
                Steps { min, max, step: 20., reset: limits.default_height },
                Rc::new(move |h| size(width, h)),
            ),
        ));
    }
    let y_name = match place {
        Place::Left | Place::Right => "Margin top & bottom",
        Place::Top => "Margin top",
        Place::Bottom => "Margin bottom",
    };
    let y_step = if limits.margin_y > 32. { 8. } else { 4. };
    fields.push(field(
        y_name,
        stepper(
            state,
            id("margin-y"),
            margin_y,
            Steps { min: 0., max: limits.margin_y, step: y_step, reset: 0. },
            Rc::new(move |y| margins(margin_x, y)),
        ),
    ));
    if place.is_side() {
        fields.push(field(
            if place == Place::Left { "Margin left" } else { "Margin right" },
            stepper(
                state,
                id("margin-x"),
                margin_x,
                Steps { min: 0., max: limits.margin_x, step: 4., reset: 0. },
                Rc::new(move |x| margins(x, margin_y)),
            ),
        ));
    }

    let range = match limits.height {
        Some((min, max)) => {
            format!("{}–{} × {}–{}; also drag its edges", limits.width.0, limits.width.1, min, max)
        }
        None => format!("{}–{} wide; also drag its inner edge", limits.width.0, limits.width.1),
    };
    div()
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(place.label_title()))
                .child(div().text_size(px(11.)).text_color(rgb(theme::DIM)).child(range)),
        )
        .child(div().flex().flex_wrap().gap_x(px(20.)).gap_y(px(10.)).children(fields))
}

/// A section's heading, its one-line description, then its parts.
fn section(title: &str, description: &str, parts: Vec<AnyElement>) -> gpui_kit::Div {
    div()
        .max_w(px(720.))
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SharedString::from(title.to_string())),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(theme::MUTED))
                        .child(SharedString::from(description.to_string())),
                ),
        )
        .children(parts)
}

fn group(title: Option<&'static str>, hint: Option<&'static str>, rows: Vec<AnyElement>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .when_some(title, |el, title| el.child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(title)))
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
