//! The Settings page: a list of sections (General, Panels, one per tool) and
//! the picked section. Every change is a `Command` for the host, which applies
//! and saves it.

use std::{collections::HashMap, rc::Rc, time::Duration};

use gpui_kit::{
    AnyElement, AnyView, App, ClickEvent, Context, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, Modifiers, ModifiersChangedEvent,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px, rgb, rgba,
};
use sol_core::{
    Notification, Place, SampleNotification, Sound, WindowType, notify,
    ui::{
        OnChange, Steps, button, disabled_segment, fixed_button, group, nested, segment,
        setting_row, stepper, theme, toggle,
    },
};

use crate::host::{
    Command, Panel, Shared, ToolInfo,
    files::setting::{NotificationSettings, NotificationType},
    limits, settings_path,
    update::{CURRENT, UpdateStatus},
};
use crate::platform::{startup::AtSignIn, win::Chord};

const SECTION_WIDTH: f32 = 720.;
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
    /// The General page, scrolled to one of its parts.
    General(GeneralPart),
    /// A tool's page, by id.
    Tool(String),
}

/// The General page's parts, in the order they appear.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GeneralPart {
    Startup,
    Privacy,
    Notifications,
    Panels,
    About,
}

impl GeneralPart {
    const ALL: [Self; 5] = [
        Self::Startup,
        Self::Privacy,
        Self::Notifications,
        Self::Panels,
        Self::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Startup => "Startup",
            Self::Privacy => "Privacy",
            Self::Notifications => "Notifications",
            Self::Panels => "Panels",
            Self::About => "About",
        }
    }

    /// Where the page scrolls to for it, among the page's children: its title
    /// comes first, and shows with the first part.
    fn child_index(self) -> usize {
        match self {
            Self::Startup => 0,
            part => part as usize + 1,
        }
    }
}

/// What Settings shows of a tool that sends notifications.
pub struct Notifier {
    pub sample: SampleNotification,
    pub enabled: Rc<dyn Fn() -> bool>,
    pub view: AnyView,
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
    /// The tools' own settings rows under their title, by tool id.
    own_settings: HashMap<String, (&'static str, AnyView)>,
    /// By tool id, for the tools that send notifications.
    notifiers: HashMap<String, Notifier>,
    /// The page's scroll position.
    scroll: ScrollHandle,
}

impl SettingsView {
    pub fn new(
        state: Shared,
        own_settings: HashMap<String, (&'static str, AnyView)>,
        notifiers: HashMap<String, Notifier>,
        cx: &mut Context<Self>,
    ) -> Self {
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
        // Closing the main window mid-recording must not leave the hotkeys paused.
        cx.on_release(|this, _| {
            if this.recording.is_some() {
                this.state.borrow_mut().push(Command::PauseHotkeys(false));
            }
        })
        .detach();
        Self {
            state,
            section: Section::General(GeneralPart::Startup),
            panel: Place::Left,
            recording: None,
            held: Modifiers::default(),
            recorder: cx.focus_handle(),
            blur: None,
            own_settings,
            notifiers,
            scroll: ScrollHandle::new(),
        }
    }

    fn start_recording(
        &mut self,
        target: HotkeyTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let Some(target) = self.recording.clone() else {
            return;
        };
        cx.stop_propagation();
        let keystroke = &event.keystroke;
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            self.stop_recording(cx);
            return;
        }
        let Some(label) = chord_label(&keystroke.modifiers, &keystroke.key) else {
            return;
        };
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
            let held = held_label(&self.held);
            if held.is_empty() {
                "Press a chord…".into()
            } else {
                held
            }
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
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            this.record_key(event, cx)
                        }))
                        .on_modifiers_changed(cx.listener(
                            |this, event: &ModifiersChangedEvent, _, cx| {
                                this.held = event.modifiers;
                                cx.notify();
                            },
                        ))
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
            fixed_button(format!("hotkey-change-{key}"), "Change", true).on_click(cx.listener(
                move |this, _, window, cx| this.start_recording(target.clone(), window, cx),
            ))
        };
        let (clear_label, clear_command) = clear;
        let clear = match clear_command.filter(|_| !recording) {
            Some(command) => fixed_button(format!("hotkey-clear-{key}"), clear_label, true)
                .on_click(send(&self.state, command)),
            None => fixed_button(format!("hotkey-clear-{key}"), clear_label, false),
        };
        div()
            .flex()
            .flex_none()
            .gap(px(8.))
            .items_center()
            .child(field)
            .child(change)
            .child(clear)
            .into_any_element()
    }

    fn tool_hotkey_row(&self, t: &ToolInfo, cx: &mut Context<Self>) -> AnyElement {
        let (detail, failed) = hotkey_detail(
            &t.hotkey_rejected,
            &t.hotkey,
            &t.hotkey_error,
            "Shows and hides it.",
        );
        let clear = t
            .hotkey_setting
            .is_some()
            .then(|| Command::SetToolHotkey(t.id.clone(), None));
        let control = self.hotkey_control(
            HotkeyTarget::Tool(t.id.clone()),
            t.hotkey.clone(),
            ("Clear", clear),
            cx,
        );
        setting_row("Hotkey", Some(&detail), control, failed)
    }

    fn panel_hotkey_row(&self, p: &Panel, cx: &mut Context<Self>) -> AnyElement {
        let (detail, failed) = hotkey_detail(
            &p.hotkey_rejected,
            &p.hotkey,
            &p.hotkey_error,
            "Shows and hides it.",
        );
        let reset = p
            .hotkey_setting
            .is_some()
            .then_some(Command::SetPanelHotkey(p.place, None));
        let control = self.hotkey_control(
            HotkeyTarget::Panel(p.place),
            p.hotkey.clone(),
            ("Default", reset),
            cx,
        );
        setting_row("Hotkey", Some(&detail), control, failed)
    }
}

/// A hotkey row's description: why the last change was refused, else why no
/// chord is registered, else `normal`. True when it is a failure.
fn hotkey_detail(
    rejected: &Option<String>,
    chord: &Option<String>,
    error: &Option<String>,
    normal: &str,
) -> (String, bool) {
    match (rejected, chord, error) {
        (Some(why), _, _) => (format!("Not changed: {why}"), true),
        (None, None, Some(why)) => (format!("Not registered: {why}"), true),
        _ => (normal.to_string(), false),
    }
}

/// `Ctrl+Shift+Alt+Win+` as far as they are held.
fn held_label(m: &Modifiers) -> String {
    [
        (m.control, "Ctrl+"),
        (m.shift, "Shift+"),
        (m.alt, "Alt+"),
        (m.platform, "Win+"),
    ]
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
    let key = if key.len() == 1
        || key
            .strip_prefix('f')
            .is_some_and(|n| n.parse::<u32>().is_ok())
    {
        key.to_uppercase()
    } else {
        let mut chars = key.chars();
        chars
            .next()
            .map(|c| c.to_uppercase().chain(chars).collect())
            .unwrap_or_default()
    };
    Some(format!("{}{key}", held_label(m)))
}

/// A stepper's callback that queues the command `command` makes of its value.
fn push(state: &Shared, command: impl Fn(f32) -> Command + 'static) -> OnChange {
    let state = state.clone();
    Rc::new(move |value, _| state.borrow_mut().push(command(value)))
}

/// A click handler that queues `command`.
fn send(state: &Shared, command: Command) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let state = state.clone();
    move |_, _, _| state.borrow_mut().push(command.clone())
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.blur.is_none() {
            self.blur = Some(cx.on_blur(&self.recorder, window, |this, _, cx| {
                this.stop_recording(cx)
            }));
        }
        let tools = self.state.borrow().tools.clone();
        if let Section::Tool(id) = &self.section
            && !tools.iter().any(|t| &t.id == id)
        {
            self.section = Section::General(GeneralPart::Startup);
        }
        // General's parts are direct children of the scrolling page, so the
        // list can scroll to each by index.
        let parts = match self.section.clone() {
            Section::General(_) => vec![
                heading("General", Some("Applies to all of Sol."), None).into_any_element(),
                self.startup().into_any_element(),
                self.privacy().into_any_element(),
                self.notifications().into_any_element(),
                self.panels(cx).into_any_element(),
                self.about().into_any_element(),
            ],
            Section::Tool(id) => match tools.iter().find(|t| t.id == id) {
                Some(tool) => vec![self.tool_section(tool, cx).into_any_element()],
                None => Vec::new(),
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
                    .track_scroll(&self.scroll)
                    .px(px(32.))
                    .py(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(32.))
                    .children(parts),
            )
    }
}

impl SettingsView {
    fn section_list(&self, tools: &[ToolInfo], cx: &mut Context<Self>) -> impl IntoElement {
        // An entry that opens `section`; `on` highlights it, `indent` puts it
        // under the page above it.
        let item = |key: String,
                    section: Section,
                    label: String,
                    indent: bool,
                    on: bool,
                    cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(format!("section-{key}")))
                .pl(px(if indent { 20. } else { 8. }))
                .pr(px(8.))
                .py(px(5.))
                .rounded(px(5.))
                .text_size(px(13.))
                .truncate()
                .map(|el| if on { el.bg(rgba(theme::SELECTED)) } else { el })
                .text_color(rgb(if on { theme::FOREGROUND } else { theme::MUTED }))
                .hover(|s| s.bg(rgba(theme::HOVER)).text_color(rgb(theme::FOREGROUND)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.stop_recording(cx);
                    match &section {
                        Section::General(part) => {
                            this.scroll.scroll_to_top_of_item(part.child_index())
                        }
                        Section::Tool(_) => this.scroll.set_offset(Default::default()),
                    }
                    this.section = section.clone();
                    cx.notify();
                }))
                .child(label)
        };
        let general = matches!(self.section, Section::General(_));
        let part = |part: GeneralPart, cx: &mut Context<Self>| {
            let section = Section::General(part);
            let on = self.section == section;
            item(
                format!("general-{}", part.label()),
                section,
                part.label().into(),
                true,
                on,
                cx,
            )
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
            .child(
                item(
                    "general".into(),
                    Section::General(GeneralPart::Startup),
                    "General".into(),
                    false,
                    false,
                    cx,
                )
                .when(general, |el| el.text_color(rgb(theme::FOREGROUND))),
            )
            .children(GeneralPart::ALL.map(|general| part(general, cx)))
            .child(
                div()
                    .px(px(8.))
                    .pt(px(12.))
                    .pb(px(4.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Tools"),
            )
            .children(tools.iter().map(|t| {
                let section = Section::Tool(t.id.clone());
                let on = self.section == section;
                item(
                    format!("tool-{}", t.id),
                    section,
                    t.name.clone(),
                    false,
                    on,
                    cx,
                )
            }))
    }

    fn privacy(&self) -> impl IntoElement {
        let state = &self.state;
        let hidden = self.state.borrow().hide_from_capture;
        let capture = setting_row(
            "Hide from screen capture",
            Some(
                "Screen sharing in calls, recorders and screenshots show what is behind Sol's panels and tool windows.",
            ),
            toggle(
                "hide-from-capture".into(),
                hidden,
                send(state, Command::SetHideFromCapture(!hidden)),
            ),
            false,
        );
        part(
            GeneralPart::Privacy.label(),
            None,
            vec![group(None, None, vec![capture]).into_any_element()],
        )
    }

    fn startup(&self) -> impl IntoElement {
        let state = &self.state;
        let at_sign_in = self.state.borrow().at_sign_in;
        let mut rows = vec![setting_row(
            "Start Sol when you sign in",
            Some("Sol starts with Windows, ready for its hotkeys."),
            toggle(
                "start-at-sign-in".into(),
                at_sign_in.starts(),
                send(
                    state,
                    Command::SetAtSignIn(if at_sign_in.starts() {
                        AtSignIn::Nothing
                    } else {
                        AtSignIn::Start
                    }),
                ),
            ),
            false,
        )];
        if at_sign_in.starts() {
            rows.push(nested(setting_row(
                "Start minimized",
                Some("Signing in starts Sol in the tray, without this window."),
                toggle(
                    "start-minimized".into(),
                    at_sign_in.starts_minimized(),
                    send(
                        state,
                        Command::SetAtSignIn(if at_sign_in.starts_minimized() {
                            AtSignIn::Start
                        } else {
                            AtSignIn::StartMinimized
                        }),
                    ),
                ),
                false,
            )));
        }
        part(
            GeneralPart::Startup.label(),
            None,
            vec![group(None, None, rows).into_any_element()],
        )
    }

    fn about(&self) -> impl IntoElement {
        let state = &self.state;
        let file = setting_row(
            "Settings file",
            Some(&settings_path().display().to_string()),
            button(
                "open-folder",
                "Open folder",
                false,
                send(state, Command::OpenDataFolder),
            ),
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
            Some(
                "Closing this window keeps Sol running in the tray. Quitting stops the hotkeys and panels.",
            ),
            button("quit", "Quit", true, send(state, Command::Quit)),
            false,
        );
        let version = setting_row(
            "Version",
            None,
            div()
                .text_size(px(13.))
                .text_color(rgb(theme::MUTED))
                .child(SharedString::new_static(CURRENT))
                .into_any_element(),
            false,
        );
        let update = update_row(state);
        part(
            GeneralPart::About.label(),
            None,
            vec![
                group(None, None, vec![version, update]).into_any_element(),
                group(None, None, vec![file, restart, quit]).into_any_element(),
            ],
        )
    }

    fn notifications(&self) -> impl IntoElement {
        let settings = self.state.borrow().notifications;
        let mut rows = notification_rows(&self.state, "sol", settings, Command::SetNotifications);
        let sample = || Notification {
            id: "sol".into(),
            title: sol_identity::NAME.into(),
            body: "This is how its tools' notifications show.".into(),
            sound: Some(Sound::Ping),
        };
        rows.push(try_notification_row("sol", Rc::new(sample)));
        part(
            GeneralPart::Notifications.label(),
            Some("How Sol's tools reach you, unless a tool has settings of its own for it."),
            vec![group(None, None, rows).into_any_element()],
        )
    }

    fn panels(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panels = self.state.borrow().panels.clone();
        let panel = &panels[self.panel.index()];
        part(
            GeneralPart::Panels.label(),
            Some(
                "Docked to the screen edges, for popup tools. Pick a panel on the map or in the \
                 list; drag a panel's inner edge to resize it.",
            ),
            vec![
                self.panel_map(&panels, cx).into_any_element(),
                panel_editor(&self.state, panel, self.panel_hotkey_row(panel, cx))
                    .into_any_element(),
                self.panel_list(&panels, cx).into_any_element(),
            ],
        )
        .w(px(PANELS_WIDTH))
    }

    /// A tool's page: its switch, and while it is on, its own settings, then
    /// Sol's for it.
    fn tool_section(&self, tool: &ToolInfo, cx: &mut Context<Self>) -> impl IntoElement {
        let id = &tool.id;
        let description = match (tool.enabled, tool.has_view) {
            (true, true) => "Off takes it out of its panel or hides its window.",
            (true, false) => "Works in the background, without a panel or window. Off stops it.",
            (false, _) => "Off. Turn it on to use it and see its settings.",
        };
        let switch = toggle(
            format!("tool-{id}"),
            tool.enabled,
            send(&self.state, Command::SetTool(id.clone(), !tool.enabled)),
        );
        let page = div()
            .max_w(px(SECTION_WIDTH))
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(heading(&tool.name, Some(description), Some(switch)));
        if !tool.enabled {
            return page;
        }
        page.children(
            (tool.window_type_setting != tool.window_type)
                .then(|| restart_banner(&self.state, tool)),
        )
        .children(
            self.own_settings.get(id).map(|(title, view)| {
                group(Some(title), None, vec![view.clone().into_any_element()])
            }),
        )
        .children(self.notifiers.get(id).map(|notifier| {
            let rows = tool_notification_rows(&self.state, tool, notifier);
            group(Some("Notifications"), None, rows)
        }))
        .children(tool.has_view.then(|| {
            let rows = tool_rows(&self.state, tool, self.tool_hotkey_row(tool, cx));
            group(Some("Panel"), None, rows)
        }))
    }

    /// The screen, with each panel's size and each margin in the gap it makes.
    /// Not to scale, so every number has room.
    fn panel_map(&self, panels: &[Panel], cx: &mut Context<Self>) -> impl IntoElement {
        let (w, h, inset, side, center, spacing) = (
            PANELS_WIDTH,
            MAP_HEIGHT,
            MAP_INSET,
            MAP_SIDE_WIDTH,
            MAP_CENTER_HEIGHT,
            MAP_SPACING,
        );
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
                    .text_color(rgb(if on {
                        theme::SOLID_FOREGROUND
                    } else {
                        theme::MUTED
                    }))
                    .when(!p.enabled, |el| el.opacity(0.4))
                    .when(!on, |el| el.hover(|style| style.bg(rgb(theme::BORDER))))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.panel = place;
                        cx.notify();
                    }))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(size))
                    .when(!p.enabled, |el| {
                        el.child(div().text_size(px(11.)).child("off"))
                    }),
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
                map = map.child(label(
                    format!("{}", p.margin_x),
                    (x, inset, inset, h - 2. * inset),
                ));
            }
        }
        map
    }

    /// Every panel's hotkey, so all of them show at once. A row also picks the
    /// panel, like the map.
    fn panel_list(&self, panels: &[Panel], cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .children(panels.iter().map(|p| {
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
                    (None, error) => div()
                        .text_size(px(11.))
                        .text_color(rgb(theme::ERROR))
                        .truncate()
                        .child(SharedString::from(format!(
                            "No hotkey: {}",
                            error.as_deref().unwrap_or("not registered")
                        ))),
                };
                div()
                    .id(SharedString::from(format!("panel-row-{}", place.as_str())))
                    .px(px(12.))
                    .py(px(7.))
                    .flex()
                    .gap(px(10.))
                    .items_center()
                    .when(place != Place::Bottom, |el| {
                        el.border_b_1().border_color(rgb(theme::BORDER))
                    })
                    .when(place == self.panel, |el| el.bg(rgba(theme::SELECTED)))
                    .hover(|style| style.bg(rgba(theme::HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.panel = place;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .child(place.label_title()),
                    )
                    .child(hotkey)
            }))
    }
}

/// A tool's settings that belong to Sol: how and where it shows, and its hotkey.
fn tool_rows(state: &Shared, t: &ToolInfo, hotkey_row: AnyElement) -> Vec<AnyElement> {
    let id = &t.id;
    let window_types =
        div()
            .flex()
            .gap(px(4.))
            .children([WindowType::Popup, WindowType::Normal].map(|window_type| {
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
            segment(
                key,
                place.short_label(),
                t.place == place,
                send(state, Command::SetToolPlace(id.clone(), place)),
            )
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
        setting_row(
            "Place",
            Some(place_detail),
            places.into_any_element(),
            false,
        ),
        setting_row(
            "Takes the keyboard",
            Some("When it shows. Off: the app underneath keeps it until you click in."),
            toggle(
                format!("focus-{id}"),
                t.takes_focus,
                send(state, Command::SetToolFocus(id.clone(), !t.takes_focus)),
            ),
            false,
        ),
        hotkey_row,
    ]
}

/// A tool's own rows about its notifications; then, if it sends any, the choice
/// between Sol's settings for how they show and its own.
fn tool_notification_rows(state: &Shared, t: &ToolInfo, notifier: &Notifier) -> Vec<AnyElement> {
    let mut rows = vec![notifier.view.clone().into_any_element()];
    if !(notifier.enabled)() {
        return rows;
    }
    let id = &t.id;
    let sols = state.borrow().notifications;
    let choices = [
        ("default", "Default", None),
        ("custom", "Custom", Some(t.notifications.unwrap_or(sols))),
    ]
    .map(|(key, label, settings)| {
        segment(
            format!("notifications-{id}-{key}"),
            label,
            t.notifications.is_some() == settings.is_some(),
            send(state, Command::SetToolNotifications(id.clone(), settings)),
        )
    });
    rows.push(setting_row(
        "How they show",
        Some(if t.notifications.is_some() {
            "For this tool only."
        } else {
            "As in General, under Notifications."
        }),
        div()
            .flex()
            .flex_none()
            .gap(px(4.))
            .children(choices)
            .into_any_element(),
        false,
    ));
    if let Some(settings) = t.notifications {
        let custom = notification_rows(state, id, settings, |settings| {
            Command::SetToolNotifications(id.clone(), Some(settings))
        });
        rows.extend(custom.into_iter().map(nested));
    }
    rows.push(try_notification_row(id, notifier.sample.clone()));
    rows
}

/// How notifications show, one row per setting; `command` applies a change.
fn notification_rows(
    state: &Shared,
    key: &str,
    settings: NotificationSettings,
    command: impl Fn(NotificationSettings) -> Command,
) -> Vec<AnyElement> {
    let kinds = [
        (NotificationType::System, "Windows"),
        (NotificationType::Sol, "Sol"),
    ]
    .map(|(kind, label)| {
        segment(
            format!("notifications-{key}-{label}"),
            label,
            settings.kind == kind,
            send(state, command(NotificationSettings { kind, ..settings })),
        )
    });
    let mut rows = vec![setting_row(
        "Shown by",
        Some(match settings.kind {
            NotificationType::System => {
                "Windows applies Do Not Disturb and its full-screen rules, and keeps missed ones."
            }
            NotificationType::Sol => {
                "A card at the bottom right for 6 seconds. Missed ones aren't kept."
            }
        }),
        div()
            .flex()
            .flex_none()
            .gap(px(4.))
            .children(kinds)
            .into_any_element(),
        false,
    )];
    if settings.kind == NotificationType::Sol {
        rows.push(nested(setting_row(
            "Show over full screen",
            Some("Off: skipped, sound included, while an app, a game or a presentation is full screen."),
            toggle(
                format!("notifications-{key}-over-full-screen"),
                settings.over_full_screen,
                send(
                    state,
                    command(NotificationSettings {
                        over_full_screen: !settings.over_full_screen,
                        ..settings
                    }),
                ),
            ),
            false,
        )));
        rows.push(nested(setting_row(
            "Show during Do Not Disturb",
            Some("Off: skipped, sound included. Windows can turn Do Not Disturb on by itself for full-screen apps."),
            toggle(
                format!("notifications-{key}-during-do-not-disturb"),
                settings.during_do_not_disturb,
                send(
                    state,
                    command(NotificationSettings {
                        during_do_not_disturb: !settings.during_do_not_disturb,
                        ..settings
                    }),
                ),
            ),
            false,
        )));
    }
    rows
}

/// Sends the notification `sample` makes, at once or after a while.
fn try_notification_row(id: &str, sample: SampleNotification) -> AnyElement {
    let send = |key: &str, label: &'static str, wait: Duration| {
        let sample = sample.clone();
        button(
            format!("notifications-{id}-try-{key}"),
            label,
            false,
            move |_, _, cx| {
                let sample = sample.clone();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(wait).await;
                    cx.update(|cx| notify(sample(), cx));
                })
                .detach();
            },
        )
    };
    let buttons = div()
        .flex()
        .flex_none()
        .gap(px(4.))
        .child(send("now", "Now", Duration::ZERO))
        .child(send("later", "After 5s", Duration::from_secs(5)));
    setting_row(
        "Try it",
        Some("After 5s leaves time to switch to a full-screen app."),
        buttons.into_any_element(),
        false,
    )
}

/// The latest release, and a button to look for it or install it.
fn update_row(state: &Shared) -> AnyElement {
    let status = state.borrow().update.clone();
    let check = || {
        button(
            "check-update",
            "Check now",
            false,
            send(state, Command::CheckForUpdate),
        )
    };
    let (detail, control, warn) = match &status {
        UpdateStatus::Unchecked => (
            "From the GitHub releases, through the GitHub CLI (gh).".to_string(),
            check(),
            false,
        ),
        UpdateStatus::Checking => ("Checking…".to_string(), div().into_any_element(), false),
        UpdateStatus::UpToDate => ("Sol is up to date.".to_string(), check(), false),
        UpdateStatus::Available(release) if !sol_identity::PRODUCTION => (
            format!(
                "{} is out, for the installed Sol; a development build doesn't install it.",
                release.version
            ),
            check(),
            false,
        ),
        UpdateStatus::Available(release) => (
            format!("{} is out. Sol restarts to install it.", release.version),
            button(
                "install-update",
                "Update",
                false,
                send(state, Command::InstallUpdate),
            ),
            false,
        ),
        UpdateStatus::Installing(version) => (
            format!("Downloading {version}; Sol restarts when it is installed."),
            div().into_any_element(),
            false,
        ),
        UpdateStatus::Failed(error) => (error.clone(), check(), true),
    };
    setting_row("Updates", Some(&detail), control, warn)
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
        .child(format!(
            "Window type changes to {} when Sol restarts.",
            t.window_type_setting.label()
        ))
        .child(button(
            format!("restart-{}", t.id),
            "Restart now",
            false,
            send(state, Command::Restart),
        ))
        .into_any_element()
}

/// The picked panel's size and margins, one row each.
fn panel_editor(state: &Shared, p: &Panel, hotkey_row: AnyElement) -> impl IntoElement {
    let place = p.place;
    let limits = limits(place);
    let (width, height, margin_x, margin_y) = (p.width, p.height, p.margin_x, p.margin_y);
    let size = move |w: f32, h: f32| Command::SetSize {
        place,
        width: w,
        height: h,
    };
    let margins = move |x: f32, y: f32| Command::SetMargins {
        place,
        margin_x: x,
        margin_y: y,
    };
    let id = |what: &str| format!("{}-{what}", place.as_str());

    let mut rows = vec![
        setting_row(
            "On",
            Some("Off: its hotkey does nothing and it stays hidden."),
            toggle(
                format!("panel-on-{}", place.as_str()),
                p.enabled,
                send(state, Command::SetPanel(place, !p.enabled)),
            ),
            false,
        ),
        hotkey_row,
        setting_row(
            "Width",
            None,
            stepper(
                id("width"),
                width,
                Steps {
                    min: limits.width.0,
                    max: limits.width.1,
                    step: 20.,
                    reset: limits.default_width,
                },
                push(state, move |w| size(w, height)),
            ),
            false,
        ),
    ];
    if let Some((min, max)) = limits.height {
        rows.push(setting_row(
            "Height",
            None,
            stepper(
                id("height"),
                height,
                Steps {
                    min,
                    max,
                    step: 20.,
                    reset: limits.default_height,
                },
                push(state, move |h| size(width, h)),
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
            id("margin-y"),
            margin_y,
            Steps {
                min: 0.,
                max: limits.margin_y,
                step: y_step,
                reset: 0.,
            },
            push(state, move |y| margins(margin_x, y)),
        ),
        false,
    ));
    if place.is_side() {
        rows.push(setting_row(
            if place == Place::Left {
                "Margin left"
            } else {
                "Margin right"
            },
            None,
            stepper(
                id("margin-x"),
                margin_x,
                Steps {
                    min: 0.,
                    max: limits.margin_x,
                    step: 4.,
                    reset: 0.,
                },
                push(state, move |x| margins(x, margin_y)),
            ),
            false,
        ));
    }
    group(None, None, rows)
}

/// A page's title and one-line description, with `control` beside them.
fn heading(title: &str, description: Option<&str>, control: Option<AnyElement>) -> gpui_kit::Div {
    titled(20., title, description)
        .max_w(px(SECTION_WIDTH))
        .children(control)
}

/// A part of the General page: a title smaller than the page's, then its groups.
fn part(title: &str, description: Option<&str>, groups: Vec<AnyElement>) -> gpui_kit::Div {
    div()
        .max_w(px(SECTION_WIDTH))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(titled(15., title, description))
        .children(groups)
}

fn titled(size: f32, title: &str, description: Option<&str>) -> gpui_kit::Div {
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
                        .text_size(px(size))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SharedString::from(title.to_string())),
                )
                .children(description.map(|description| {
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(theme::MUTED))
                        .child(SharedString::from(description.to_string()))
                })),
        )
}
