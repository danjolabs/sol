//! The Settings page: a list of sections (General, Panels, one per tool) and
//! the picked section. Every change is a `Command` for the host, which applies
//! and saves it.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, ClickEvent, Context, FocusHandle, FontWeight, KeyDownEvent, Modifiers,
    ModifiersChangedEvent, Subscription, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
    px, rgb, rgba,
};

use super::{Command, Panel, Place, Shared, ToolInfo, WindowType, settings_path, theme};
use crate::win::Chord;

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

/// Whose hotkey a recorder sets.
#[derive(Clone, PartialEq, Eq)]
enum HotkeyTarget {
    Panel(Place),
    Tool(String),
}

pub struct SettingsView {
    state: Shared,
    section: Section,
    /// The panel whose size and margins show in the Panels section.
    panel: Place,
    /// The hotkey being recorded; Sol's hotkeys are paused meanwhile.
    recording: Option<HotkeyTarget>,
    /// The modifiers held while recording, shown as they are pressed.
    held: Modifiers,
    recorder: FocusHandle,
    /// Ends a recording when the recorder loses focus.
    blur: Option<Subscription>,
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
        Self {
            state,
            section: Section::General,
            panel: Place::Left,
            recording: None,
            held: Modifiers::default(),
            recorder: cx.focus_handle(),
            blur: None,
        }
    }

    fn start_recording(&mut self, target: HotkeyTarget, window: &mut Window, cx: &mut Context<Self>) {
        if self.recording.is_none() {
            self.state.borrow_mut().push(Command::PauseHotkeys(true));
        }
        self.recording = Some(target);
        self.held = Modifiers::default();
        window.focus(&self.recorder, cx);
        cx.notify();
    }

    fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording.take().is_some() {
            self.state.borrow_mut().push(Command::PauseHotkeys(false));
            cx.notify();
        }
    }

    /// Takes the first chord pressed with Ctrl, Alt or Win; Escape alone cancels.
    fn record_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(target) = self.recording.clone() else { return };
        cx.stop_propagation();
        let keystroke = &event.keystroke;
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            self.stop_recording(cx);
            return;
        }
        let Some(label) = chord_label(&keystroke.modifiers, &keystroke.key) else { return };
        if Chord::parse(&label).is_err() {
            return;
        }
        self.stop_recording(cx);
        self.state.borrow_mut().push(match target {
            HotkeyTarget::Panel(place) => Command::SetPanelHotkey(place, Some(label)),
            HotkeyTarget::Tool(id) => Command::SetToolHotkey(id, Some(label)),
        });
    }

    /// The chord box, then Change (Cancel while recording) and `clear`, each
    /// the same size in every state.
    fn hotkey_control(
        &self,
        target: HotkeyTarget,
        chord: Option<String>,
        clear: (&'static str, Option<Command>),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = match &target {
            HotkeyTarget::Panel(place) => format!("panel-{}", place.as_str()),
            HotkeyTarget::Tool(id) => format!("tool-{id}"),
        };
        let recording = self.recording.as_ref() == Some(&target);
        let text = if recording {
            format!("Press a chord… {}", held_label(&self.held))
        } else {
            chord.unwrap_or_else(|| "None".into())
        };
        let field = div()
            .id(SharedString::from(format!("hotkey-{key}")))
            .w(px(170.))
            .h(px(28.))
            .px(px(10.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(6.))
            .border_2()
            .text_size(px(12.))
            .truncate()
            .map(|el| {
                if recording {
                    el.border_color(rgb(theme::FOCUS))
                        .text_color(rgb(theme::FOCUS))
                        .track_focus(&self.recorder)
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.record_key(event, cx)))
                        .on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, _, cx| {
                            this.held = event.modifiers;
                            cx.notify();
                        }))
                } else {
                    el.border_color(rgb(theme::BORDER))
                }
            })
            .child(text);
        let change = if recording {
            fixed_button(format!("hotkey-cancel-{key}"), "Cancel", true)
                .on_click(cx.listener(|this, _, _, cx| this.stop_recording(cx)))
        } else {
            let target = target.clone();
            fixed_button(format!("hotkey-change-{key}"), "Change", true)
                .on_click(cx.listener(move |this, _, window, cx| this.start_recording(target.clone(), window, cx)))
        };
        let (clear_label, clear_command) = clear;
        let clear = match clear_command.filter(|_| !recording) {
            Some(command) => fixed_button(format!("hotkey-clear-{key}"), clear_label, true).on_click(send(&self.state, command)),
            None => fixed_button(format!("hotkey-clear-{key}"), clear_label, false),
        };
        div().flex().flex_none().gap(px(8.)).items_center().child(field).child(change).child(clear).into_any_element()
    }

    fn tool_hotkey_row(&self, t: &ToolInfo, cx: &mut Context<Self>) -> AnyElement {
        let (detail, failed) = hotkey_detail(&t.hotkey_rejected, &t.hotkey, &t.hotkey_error, "Shows and hides it.");
        let clear = t.hotkey_setting.is_some().then(|| Command::SetToolHotkey(t.id.clone(), None));
        let control = self.hotkey_control(HotkeyTarget::Tool(t.id.clone()), t.hotkey.clone(), ("Clear", clear), cx);
        setting_row("Hotkey", Some(&detail), control, failed)
    }

    fn panel_hotkey_row(&self, p: &Panel, cx: &mut Context<Self>) -> AnyElement {
        let (detail, failed) = hotkey_detail(&p.hotkey_rejected, &p.hotkey, &p.hotkey_error, "Shows and hides it.");
        let reset = p.hotkey_setting.is_some().then_some(Command::SetPanelHotkey(p.place, None));
        let control = self.hotkey_control(HotkeyTarget::Panel(p.place), p.hotkey.clone(), ("Default", reset), cx);
        setting_row("Hotkey", Some(&detail), control, failed)
    }
}

/// A hotkey row's description: why the last change was refused, else why no
/// chord is registered, else `normal`. True when it is a failure.
fn hotkey_detail(rejected: &Option<String>, chord: &Option<String>, error: &Option<String>, normal: &str) -> (String, bool) {
    match (rejected, chord, error) {
        (Some(why), _, _) => (format!("Not changed: {why}"), true),
        (None, None, Some(why)) => (format!("Not registered: {why}"), true),
        _ => (normal.to_string(), false),
    }
}

/// `Ctrl+Shift+Alt+Win+` as far as they are held.
fn held_label(m: &Modifiers) -> String {
    [(m.control, "Ctrl+"), (m.shift, "Shift+"), (m.alt, "Alt+"), (m.platform, "Win+")]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect()
}

/// A chord as settings write it, e.g. `Ctrl+Alt+S`. None without Ctrl, Alt or
/// Win: a chord with Shift alone would take a capital letter from every app.
fn chord_label(m: &Modifiers, key: &str) -> Option<String> {
    if !(m.control || m.alt || m.platform) {
        return None;
    }
    let key = if key.len() == 1 || key.strip_prefix('f').is_some_and(|n| n.parse::<u32>().is_ok()) {
        key.to_uppercase()
    } else {
        let mut chars = key.chars();
        chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
    };
    Some(format!("{}{key}", held_label(m)))
}

/// A button whose size doesn't change with its label or state.
fn fixed_button(id: String, label: &'static str, enabled: bool) -> gpui_kit::Stateful<gpui_kit::Div> {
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
                el.bg(rgb(theme::CHROME)).text_color(rgb(theme::FOREGROUND)).hover(|style| style.bg(rgb(theme::RAISED)))
            } else {
                el.text_color(rgb(theme::BORDER))
            }
        })
        .child(label)
}

/// A click handler that queues `command`.
fn send(state: &Shared, command: Command) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let state = state.clone();
    move |_, _, _| state.borrow_mut().push(command.clone())
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.blur.is_none() {
            self.blur = Some(cx.on_blur(&self.recorder, window, |this, _, cx| this.stop_recording(cx)));
        }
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
                Some(tool) => self.tool_section(tool, cx).into_any_element(),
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
                    this.stop_recording(cx);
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
            Some("Screen sharing in calls, recorders and screenshots show what is behind Sol's panels and tool windows."),
            toggle("hide-from-capture".into(), hidden, send(state, Command::SetHideFromCapture(!hidden))),
            false,
        );
        let file = setting_row(
            "Settings file",
            Some(&settings_path().display().to_string()),
            button("open-folder", "Open folder", false, send(state, Command::OpenDataFolder)),
            false,
        );
        let restart = setting_row(
            "Restart Sol",
            Some("Applies what waits for a restart, such as a tool's window type."),
            button("restart", "Restart", false, send(state, Command::Restart)),
            false,
        );
        let quit = setting_row(
            "Quit Sol",
            Some("Closing this window keeps Sol running in the tray. Quitting stops the hotkeys and panels."),
            button("quit", "Quit", true, send(state, Command::Quit)),
            false,
        );
        section(
            "General",
            "Applies to all of Sol.",
            None,
            vec![
                group(None, None, vec![capture]).into_any_element(),
                group(None, None, vec![file, restart, quit]).into_any_element(),
            ],
        )
    }

    fn panels_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panels = self.state.borrow().panels.clone();
        let panel = &panels[self.panel.index()];
        section(
            "Panels",
            "Docked to the screen edges, for popup tools. Pick a panel on the map or in the list; \
             drag a panel's inner edge to resize it.",
            None,
            vec![
                self.panel_map(&panels, cx).into_any_element(),
                panel_editor(&self.state, panel, self.panel_hotkey_row(panel, cx)).into_any_element(),
                self.panel_list(&panels, cx).into_any_element(),
            ],
        )
        .w(px(PANELS_WIDTH))
    }

    fn tool_section(&self, tool: &ToolInfo, cx: &mut Context<Self>) -> impl IntoElement {
        let id = &tool.id;
        section(
            &tool.name,
            "Off takes it out of its panel or hides its window.",
            Some(toggle(format!("tool-{id}"), tool.enabled, send(&self.state, Command::SetTool(id.clone(), !tool.enabled)))),
            [
                (tool.window_type_setting != tool.window_type).then(|| restart_banner(&self.state, tool)),
                Some(group(Some("In Sol"), None, tool_rows(&self.state, tool, self.tool_hotkey_row(tool, cx))).into_any_element()),
            ]
            .into_iter()
            .flatten()
            .collect(),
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

    /// Every panel's hotkey, so all of them show at once. A row also picks the
    /// panel, like the map.
    fn panel_list(&self, panels: &[Panel], cx: &mut Context<Self>) -> impl IntoElement {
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
            }),
        )
    }
}

/// A tool's settings that belong to Sol: how and where it shows, and its hotkey.
fn tool_rows(state: &Shared, t: &ToolInfo, hotkey_row: AnyElement) -> Vec<AnyElement> {
    let id = &t.id;
    let window_types = div().flex().gap(px(4.)).children([WindowType::Popup, WindowType::Normal].map(|window_type| {
        segment(
            format!("window-type-{id}-{}", window_type.as_str()),
            window_type.label(),
            t.window_type_setting == window_type,
            send(state, Command::SetToolWindowType(id.clone(), window_type)),
        )
    }));
    let places = div().flex().gap(px(4.)).children(Place::ALL.map(|place| {
        let key = format!("place-{id}-{}", place.as_str());
        if t.places.contains(&place) {
            segment(key, place.short_label(), t.place == place, send(state, Command::SetToolPlace(id.clone(), place)))
        } else {
            disabled_segment(key, place.short_label())
        }
    }));
    let place_detail = match t.window_type {
        WindowType::Popup => "The panel it shows in.",
        WindowType::Normal => "Where its own window first opens.",
    };
    vec![
        setting_row(
            "Window type",
            Some("In a panel with other tools, or a window of its own. Applies on restart."),
            window_types.into_any_element(),
            false,
        ),
        setting_row("Place", Some(place_detail), places.into_any_element(), false),
        setting_row(
            "Takes the keyboard",
            Some("When it shows. Off: the app underneath keeps it until you click in."),
            toggle(format!("focus-{id}"), t.takes_focus, send(state, Command::SetToolFocus(id.clone(), !t.takes_focus))),
            false,
        ),
        hotkey_row,
    ]
}

/// Says a tool's window type changes on restart, with a button for it.
fn restart_banner(state: &Shared, t: &ToolInfo) -> AnyElement {
    div()
        .px(px(14.))
        .py(px(10.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(theme::NOTICE_BORDER))
        .bg(rgb(theme::NOTICE))
        .text_size(px(13.))
        .text_color(rgb(theme::NOTICE_FOREGROUND))
        .child(format!("Window type changes to {} when Sol restarts.", t.window_type_setting.label()))
        .child(button(format!("restart-{}", t.id), "Restart now", false, send(state, Command::Restart)))
        .into_any_element()
}

/// A plain text button; `danger` for one that stops something.
fn button(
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
        .text_color(rgb(if danger { theme::ERROR } else { theme::FOREGROUND }))
        .hover(|style| style.bg(rgb(theme::RAISED)))
        .on_click(on_click)
        .child(label)
        .into_any_element()
}

/// The picked panel's size and margins, one row each.
fn panel_editor(state: &Shared, p: &Panel, hotkey_row: AnyElement) -> impl IntoElement {
    let place = p.place;
    let limits = place.limits();
    let (width, height, margin_x, margin_y) = (p.width, p.height, p.margin_x, p.margin_y);
    let size = move |w: f32, h: f32| Command::SetSize { place, width: w, height: h };
    let margins = move |x: f32, y: f32| Command::SetMargins { place, margin_x: x, margin_y: y };
    let id = |what: &str| format!("{}-{what}", place.as_str());

    let mut rows = vec![
        setting_row(
            "On",
            Some("Off: its hotkey does nothing and it stays hidden."),
            toggle(format!("panel-on-{}", place.as_str()), p.enabled, send(state, Command::SetPanel(place, !p.enabled))),
            false,
        ),
        hotkey_row,
        setting_row(
            "Width",
            None,
            stepper(
                state,
                id("width"),
                width,
                Steps { min: limits.width.0, max: limits.width.1, step: 20., reset: limits.default_width },
                Rc::new(move |w| size(w, height)),
            ),
            false,
        ),
    ];
    if let Some((min, max)) = limits.height {
        rows.push(setting_row(
            "Height",
            None,
            stepper(
                state,
                id("height"),
                height,
                Steps { min, max, step: 20., reset: limits.default_height },
                Rc::new(move |h| size(width, h)),
            ),
            false,
        ));
    }
    let y_name = match place {
        Place::Left | Place::Right => "Margin top & bottom",
        Place::Top => "Margin top",
        Place::Bottom => "Margin bottom",
    };
    let y_step = if limits.margin_y > 32. { 8. } else { 4. };
    rows.push(setting_row(
        y_name,
        None,
        stepper(
            state,
            id("margin-y"),
            margin_y,
            Steps { min: 0., max: limits.margin_y, step: y_step, reset: 0. },
            Rc::new(move |y| margins(margin_x, y)),
        ),
        false,
    ));
    if place.is_side() {
        rows.push(setting_row(
            if place == Place::Left { "Margin left" } else { "Margin right" },
            None,
            stepper(
                state,
                id("margin-x"),
                margin_x,
                Steps { min: 0., max: limits.margin_x, step: 4., reset: 0. },
                Rc::new(move |x| margins(x, margin_y)),
            ),
            false,
        ));
    }
    group(None, None, rows)
}

/// A section's heading and one-line description, with `control` beside them,
/// then its parts.
fn section(title: &str, description: &str, control: Option<AnyElement>, parts: Vec<AnyElement>) -> gpui_kit::Div {
    div()
        .max_w(px(720.))
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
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
                .children(control),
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

fn setting_row(name: &str, detail: Option<&str>, control: AnyElement, warn: bool) -> AnyElement {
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
    /// The default, which the reset button goes back to.
    reset: f32,
}

/// −/+ around a number, then reset. Every part keeps its size whatever the
/// value, so nothing moves; a part that would do nothing is greyed out. The
/// range and the default show only on hover.
fn stepper(state: &Shared, id: String, value: f32, steps: Steps, command: Rc<dyn Fn(f32) -> Command>) -> AnyElement {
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
                        .on_click(send(state, command(to)))
                } else {
                    el.text_color(rgb(theme::BORDER)).border_1().border_color(rgb(theme::BORDER))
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
                .child(button("minus", "−", false, value - steps.step, value > steps.min))
                .child(div().w(px(48.)).text_size(px(12.)).text_center().child(format!("{}", value.round())))
                .child(button("plus", "+", false, value + steps.step, value < steps.max)),
        )
        .child(
            // Segoe Fluent Icons: Undo.
            button("reset", "\u{E7A7}", true, steps.reset, value != steps.reset).tooltip(tip(reset)),
        )
        .into_any_element()
}

/// A hover tooltip with one line of text.
fn tip(text: String) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = SharedString::from(text);
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

struct Tip(SharedString);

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
