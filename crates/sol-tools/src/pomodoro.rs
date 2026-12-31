//! The pomodoro: a timer that ends phases on time, with a notification, even
//! with every panel hidden; and its view, in a panel and as a page.

use std::{
    cell::RefCell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::{
    App, AppContext as _, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window, div, prelude::FluentBuilder as _, px, relative, rgb,
};

use serde_json::{Map, Value, json};
use sol_core::{
    Entry, Notification, Notifies, OwnSettings, Page, PageFactory, Place, Revision, Sound, Tool,
    ToolView, WindowType, notify,
    ui::{Steps, button, nested, setting_row, stepper, toggle},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Work,
    ShortBreak,
    LongBreak,
}

impl Phase {
    /// The phase's color: the label and the start button.
    fn accent(self) -> u32 {
        match self {
            Phase::Work => 0xe5484d,
            Phase::ShortBreak => 0x30a46c,
            Phase::LongBreak => 0x0090ff,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Phase::Work => "Focus",
            Phase::ShortBreak => "Short break",
            Phase::LongBreak => "Long break",
        }
    }
}

#[derive(Clone)]
struct Config {
    work: Duration,
    short_break: Duration,
    long_break: Duration,
    rounds_before_long: u32,
    chime: bool,
    /// Whether each phase starts with its sound, in the order of [`PHASES`].
    sounds: [bool; 3],
}

impl Default for Config {
    fn default() -> Self {
        let mut config = Self {
            work: Duration::ZERO,
            short_break: Duration::ZERO,
            long_break: Duration::ZERO,
            rounds_before_long: 0,
            chime: true,
            sounds: [true; 3],
        };
        for number in NUMBERS {
            config.set(number, number.default);
        }
        config
    }
}

/// One of the pomodoro's number settings: its key in `settings.json`, its
/// name in Settings, and its range, step and default.
#[derive(Clone, Copy)]
struct Number {
    key: &'static str,
    name: &'static str,
    min: u32,
    max: u32,
    step: u32,
    default: u32,
}

const NUMBERS: [Number; 4] = [
    Number {
        key: "work_minutes",
        name: "Focus (minutes)",
        min: 5,
        max: 90,
        step: 5,
        default: 25,
    },
    Number {
        key: "short_break_minutes",
        name: "Short break (minutes)",
        min: 1,
        max: 30,
        step: 1,
        default: 5,
    },
    Number {
        key: "long_break_minutes",
        name: "Long break (minutes)",
        min: 5,
        max: 60,
        step: 5,
        default: 15,
    },
    Number {
        key: "rounds_before_long_break",
        name: "Rounds before a long break",
        min: 2,
        max: 8,
        step: 1,
        default: 4,
    },
];

const ID: &str = "pomodoro";
const CHIME_KEY: &str = "chime";

/// Each phase with its sound, and that setting's key in `settings.json` and
/// name in Settings.
const PHASES: [(Phase, Sound, &str, &str); 3] = [
    (
        Phase::Work,
        Sound::Focus,
        "focus_sound",
        "Sound as focus starts",
    ),
    (
        Phase::ShortBreak,
        Sound::ShortBreak,
        "short_break_sound",
        "Sound as a short break starts",
    ),
    (
        Phase::LongBreak,
        Sound::LongBreak,
        "long_break_sound",
        "Sound as a long break starts",
    ),
];

impl Config {
    fn get(&self, number: Number) -> u32 {
        let minutes = |d: Duration| (d.as_secs() / 60) as u32;
        match number.key {
            "work_minutes" => minutes(self.work),
            "short_break_minutes" => minutes(self.short_break),
            "long_break_minutes" => minutes(self.long_break),
            _ => self.rounds_before_long,
        }
    }

    fn set(&mut self, number: Number, value: u32) {
        let value = value.clamp(number.min, number.max);
        let minutes = Duration::from_secs(u64::from(value) * 60);
        match number.key {
            "work_minutes" => self.work = minutes,
            "short_break_minutes" => self.short_break = minutes,
            "long_break_minutes" => self.long_break = minutes,
            _ => self.rounds_before_long = value,
        }
    }

    fn load(&mut self, values: &Map<String, Value>) {
        for number in NUMBERS {
            if let Some(value) = values.get(number.key).and_then(Value::as_u64) {
                self.set(number, u32::try_from(value).unwrap_or(u32::MAX));
            }
        }
        if let Some(chime) = values.get(CHIME_KEY).and_then(Value::as_bool) {
            self.chime = chime;
        }
        for (on, (_, _, key, _)) in self.sounds.iter_mut().zip(PHASES) {
            if let Some(value) = values.get(key).and_then(Value::as_bool) {
                *on = value;
            }
        }
    }

    /// The sound a phase starts with, if it is on.
    fn sound(&self, phase: Phase) -> Option<Sound> {
        let index = PHASES.iter().position(|(other, ..)| *other == phase)?;
        self.sounds[index].then_some(PHASES[index].1)
    }

    fn values(&self) -> Map<String, Value> {
        let mut values: Map<String, Value> = NUMBERS
            .iter()
            .map(|&n| (n.key.to_string(), json!(self.get(n))))
            .collect();
        values.insert(CHIME_KEY.into(), json!(self.chime));
        for (on, (_, _, key, _)) in self.sounds.iter().zip(PHASES) {
            values.insert(key.into(), json!(on));
        }
        values
    }

    fn schema() -> Value {
        let mut keys: Map<String, Value> = NUMBERS
            .iter()
            .map(|n| {
                let schema = json!({
                    "type": "integer", "minimum": n.min, "maximum": n.max, "default": n.default, "description": n.name
                });
                (n.key.to_string(), schema)
            })
            .collect();
        keys.insert(
            CHIME_KEY.into(),
            json!({ "type": "boolean", "default": true, "description": "Notify when a phase ends" }),
        );
        for (_, _, key, name) in PHASES {
            keys.insert(
                key.into(),
                json!({ "type": "boolean", "default": true, "description": name }),
            );
        }
        Value::Object(keys)
    }
}

enum Clock {
    Paused(Duration),
    Running(Instant),
}

struct Pomodoro {
    config: Config,
    phase: Phase,
    round: u32,
    clock: Clock,
}

impl Pomodoro {
    fn new(config: Config) -> Self {
        let clock = Clock::Paused(config.work);
        Self {
            config,
            phase: Phase::Work,
            round: 1,
            clock,
        }
    }

    fn duration(&self, phase: Phase) -> Duration {
        match phase {
            Phase::Work => self.config.work,
            Phase::ShortBreak => self.config.short_break,
            Phase::LongBreak => self.config.long_break,
        }
    }

    fn remaining(&self) -> Duration {
        match self.clock {
            Clock::Paused(left) => left,
            Clock::Running(ends) => ends.saturating_duration_since(Instant::now()),
        }
    }

    fn is_running(&self) -> bool {
        matches!(self.clock, Clock::Running(_))
    }

    fn toggle(&mut self) {
        self.clock = match self.clock {
            Clock::Paused(left) => Clock::Running(Instant::now() + left),
            Clock::Running(_) => Clock::Paused(self.remaining()),
        };
    }

    fn pause(&mut self) {
        self.clock = Clock::Paused(self.remaining());
    }

    /// Says which phase has started: "Short break", "5 min · Round 2 of 4".
    fn announcement(&self) -> Notification {
        let rounds = self.config.rounds_before_long;
        let round = (self.round - 1) % rounds + 1;
        let minutes = self.duration(self.phase).as_secs() / 60;
        Notification {
            id: ID.into(),
            title: self.phase.label().into(),
            body: format!("{minutes} min · Round {round} of {rounds}").into(),
            sound: self.config.sound(self.phase),
        }
    }

    /// Moves to the next phase, keeping the clock running or paused as it was.
    fn advance(&mut self) {
        self.phase = match self.phase {
            Phase::Work if self.round.is_multiple_of(self.config.rounds_before_long) => {
                Phase::LongBreak
            }
            Phase::Work => Phase::ShortBreak,
            _ => {
                self.round += 1;
                Phase::Work
            }
        };
        let full = self.duration(self.phase);
        self.clock = match self.clock {
            Clock::Running(_) => Clock::Running(Instant::now() + full),
            Clock::Paused(_) => Clock::Paused(full),
        };
    }

    fn reset(&mut self) {
        *self = Self::new(self.config.clone());
    }

    /// Takes new durations; a phase not started yet gets its new length.
    fn set_config(&mut self, config: Config) {
        let untouched =
            matches!(self.clock, Clock::Paused(left) if left == self.duration(self.phase));
        self.config = config;
        if untouched {
            self.clock = Clock::Paused(self.duration(self.phase));
        }
    }

    /// Returns true when a phase just ended.
    fn poll(&mut self) -> bool {
        if self.is_running() && self.remaining().is_zero() {
            self.advance();
            true
        } else {
            false
        }
    }
}

struct Timer {
    pomodoro: Pomodoro,
    /// The clocks that are going: none while the tool is off, and two for a
    /// moment when it is turned off and on again.
    clocks: u32,
    revision: Arc<Revision>,
}

type Shared = Rc<RefCell<Timer>>;

/// The pomodoro tool.
pub fn tool() -> Tool {
    let timer: Shared = Rc::new(RefCell::new(Timer {
        pomodoro: Pomodoro::new(Config::default()),
        clocks: 0,
        revision: Arc::default(),
    }));
    let view_timer = timer.clone();
    let page_timer = timer.clone();
    let (sample_timer, enabled_timer) = (timer.clone(), timer.clone());
    let changed: Arc<Revision> = Arc::default();
    let (load_timer, values_timer, settings_timer, settings_changed) =
        (timer.clone(), timer.clone(), timer.clone(), changed.clone());
    let view = |part| -> PageFactory {
        let (timer, changed) = (settings_timer.clone(), settings_changed.clone());
        Box::new(move |_, cx| {
            cx.new(|cx| PomodoroSettings::new(part, timer.clone(), changed.clone(), cx))
                .into()
        })
    };
    Tool {
        entry: Entry {
            id: ID,
            name: "Pomodoro",
            place: Place::Top,
            // A short bar.
            places: &[Place::Top, Place::Bottom],
            window_type: WindowType::Popup,
        },
        view: Some(Box::new(move |_, cx| {
            Rc::new(PomodoroHandle(
                cx.new(|cx| PomodoroView::new(view_timer.clone(), false, cx)),
            ))
        })),
        page: Some(Page {
            label: "Pomodoro",
            make: Box::new(move |_, cx| {
                cx.new(|cx| PomodoroView::new(page_timer.clone(), true, cx))
                    .into()
            }),
        }),
        start: None,
        while_on: Some(Box::new(move |cx| spawn_clock(timer.clone(), cx))),
        notifies: Some(Notifies {
            sample: Rc::new(move || sample_timer.borrow().pomodoro.announcement()),
            enabled: Rc::new(move || enabled_timer.borrow().pomodoro.config.chime),
            view: view(Part::Notifications),
        }),
        save: None,
        state: None,
        settings: Some(OwnSettings {
            title: "Timer",
            load: Box::new(move |values| {
                let mut timer = load_timer.borrow_mut();
                let mut config = timer.pomodoro.config.clone();
                config.load(values);
                timer.pomodoro.set_config(config);
            }),
            values: Box::new(move || values_timer.borrow().pomodoro.config.values()),
            schema: Config::schema(),
            changed,
            view: view(Part::Timer),
        }),
    }
}

/// Counts a clock for as long as it goes, and pauses the pomodoro with the last.
struct Clocked(Shared);

impl Clocked {
    fn new(shared: Shared) -> Self {
        {
            let mut timer = shared.borrow_mut();
            timer.clocks += 1;
            timer.revision.bump();
        }
        Self(shared)
    }
}

impl Drop for Clocked {
    fn drop(&mut self) {
        let mut timer = self.0.borrow_mut();
        timer.clocks -= 1;
        if timer.clocks == 0 {
            timer.pomodoro.pause();
        }
        timer.revision.bump();
    }
}

/// Ends phases on time even when no panel is shown (with a notification), and
/// bumps the revision whenever the displayed second changes.
fn spawn_clock(shared: Shared, cx: &mut App) -> Task<()> {
    let clocked = Clocked::new(shared);
    cx.spawn(async move |cx| {
        let mut shown_secs = None;
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let mut timer = clocked.0.borrow_mut();
            let ended = timer.pomodoro.poll();
            let announcement =
                (ended && timer.pomodoro.config.chime).then(|| timer.pomodoro.announcement());
            let secs = timer.pomodoro.remaining().as_secs_f64().ceil() as u64;
            if ended || shown_secs != Some(secs) {
                shown_secs = Some(secs);
                timer.revision.bump();
            }
            drop(timer);
            if let Some(announcement) = announcement {
                cx.update(|cx| notify(announcement, cx));
            }
        }
    })
}

/// The timer's face: phase, round, the clock, and Start / Skip / Reset.
/// `large` for the main window's page.
pub struct PomodoroView {
    timer: Shared,
    large: bool,
    focus: FocusHandle,
}

impl PomodoroView {
    fn new(timer: Shared, large: bool, cx: &mut Context<Self>) -> Self {
        let revision = timer.borrow().revision.clone();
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
            timer,
            large,
            focus: cx.focus_handle(),
        }
    }

    fn act(&self, f: fn(&mut Pomodoro), cx: &mut Context<Self>) {
        let mut timer = self.timer.borrow_mut();
        f(&mut timer.pomodoro);
        timer.revision.bump();
        cx.notify();
    }
}

impl Render for PomodoroView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.timer.borrow().clocks == 0 {
            return div()
                .track_focus(&self.focus)
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(rgb(0x71717a))
                .child("The pomodoro is off. Turn it on in Settings.");
        }
        let (phase, round, clock, running) = {
            let timer = self.timer.borrow();
            let p = &timer.pomodoro;
            let secs = p.remaining().as_secs_f64().ceil() as u64;
            (
                p.phase,
                p.round,
                format!("{:02}:{:02}", secs / 60, secs % 60),
                p.is_running(),
            )
        };
        let accent = phase.accent();
        let (caption, digits, button_h, gap) = if self.large {
            (14., 80., 34., 16.)
        } else {
            (13., 56., 30., 12.)
        };
        let button =
            |id: &'static str, label: &'static str, primary: bool, f: fn(&mut Pomodoro)| {
                div()
                    .id(SharedString::from(id))
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(button_h))
                    .px(px(if self.large { 20. } else { 16. }))
                    .rounded(px(button_h / 2.))
                    .text_size(px(caption))
                    .map(|el| {
                        if primary {
                            el.bg(rgb(accent)).text_color(rgb(0xffffff))
                        } else {
                            el.bg(rgb(0xeeeeee)).text_color(rgb(0x18181b))
                        }
                    })
                    .hover(|style| style.opacity(0.85))
                    .on_click(cx.listener(move |this, _, _, cx| this.act(f, cx)))
                    .child(label)
            };

        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(gap))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .text_size(px(caption))
                    .child(div().text_color(rgb(accent)).child(phase.label()))
                    .child(
                        div()
                            .text_color(rgb(0x71717a))
                            .child(format!("Round {round}")),
                    ),
            )
            .child(
                div()
                    .text_size(px(digits))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(relative(1.))
                    .text_color(rgb(0x18181b))
                    .child(clock),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(button(
                        "toggle",
                        if running { "Pause" } else { "Start" },
                        true,
                        Pomodoro::toggle,
                    ))
                    .child(button("skip", "Skip", false, Pomodoro::advance))
                    .child(button("reset", "Reset", false, Pomodoro::reset)),
            )
    }
}

/// The panel view as the host holds it.
struct PomodoroHandle(gpui_kit::Entity<PomodoroView>);

impl ToolView for PomodoroHandle {
    fn view(&self) -> gpui_kit::AnyView {
        self.0.clone().into()
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        self.0.read(cx).focus.clone().focus(window, cx);
    }
}

#[derive(Clone, Copy)]
enum Part {
    /// The durations and rounds.
    Timer,
    /// Whether a phase's end notifies, and the sounds.
    Notifications,
}

/// A part of the pomodoro's own rows in Settings.
struct PomodoroSettings {
    part: Part,
    timer: Shared,
    changed: Arc<Revision>,
}

impl PomodoroSettings {
    fn new(part: Part, timer: Shared, changed: Arc<Revision>, cx: &mut Context<Self>) -> Self {
        let revision = timer.borrow().revision.clone();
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
            part,
            timer,
            changed,
        }
    }

    /// Changes the timer's settings, redraws its views and has them saved.
    fn change(timer: &Shared, changed: &Revision, f: impl FnOnce(&mut Config)) {
        let mut timer = timer.borrow_mut();
        let mut config = timer.pomodoro.config.clone();
        f(&mut config);
        timer.pomodoro.set_config(config);
        timer.revision.bump();
        changed.bump();
    }
}

impl PomodoroSettings {
    fn timer_rows(&self) -> Vec<gpui_kit::AnyElement> {
        let config = self.timer.borrow().pomodoro.config.clone();
        NUMBERS
            .iter()
            .map(|&number| {
                let (timer, changed) = (self.timer.clone(), self.changed.clone());
                let steps = Steps {
                    min: number.min as f32,
                    max: number.max as f32,
                    step: number.step as f32,
                    reset: number.default as f32,
                };
                let control = stepper(
                    format!("pomodoro-{}", number.key),
                    config.get(number) as f32,
                    steps,
                    Rc::new(move |value, _| {
                        Self::change(&timer, &changed, |config| {
                            config.set(number, value.round() as u32)
                        })
                    }),
                );
                setting_row(number.name, None, control, false)
            })
            .collect()
    }

    fn notification_rows(&self) -> Vec<gpui_kit::AnyElement> {
        let config = self.timer.borrow().pomodoro.config.clone();
        let (timer, changed) = (self.timer.clone(), self.changed.clone());
        let mut rows = vec![setting_row(
            "Notify when a phase ends",
            Some("With the phase that starts and the round."),
            toggle("pomodoro-chime".into(), config.chime, move |_, _, _| {
                Self::change(&timer, &changed, |config| config.chime = !config.chime)
            }),
            false,
        )];
        if config.chime {
            for (index, (_, sound, key, name)) in PHASES.into_iter().enumerate() {
                let (timer, changed) = (self.timer.clone(), self.changed.clone());
                let control = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .child(button(
                        format!("pomodoro-{key}-play"),
                        "Play",
                        false,
                        move |_, _, _| sound.play(),
                    ))
                    .child(toggle(
                        format!("pomodoro-{key}"),
                        config.sounds[index],
                        move |_, _, _| {
                            Self::change(&timer, &changed, |config| {
                                config.sounds[index] = !config.sounds[index]
                            })
                        },
                    ));
                let row = setting_row(name, None, control.into_any_element(), false);
                rows.push(nested(row));
            }
        }
        rows
    }
}

impl Render for PomodoroSettings {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().flex().flex_col().children(match self.part {
            Part::Timer => self.timer_rows(),
            Part::Notifications => self.notification_rows(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pomodoro() -> Pomodoro {
        Pomodoro::new(Config::default())
    }

    #[test]
    fn announces_the_phase_that_starts_and_the_round() {
        let mut pomodoro = pomodoro();
        pomodoro.advance();
        let announcement = pomodoro.announcement();
        assert_eq!(announcement.title.as_ref(), "Short break");
        assert_eq!(announcement.body.as_ref(), "5 min · Round 1 of 4");
        assert_eq!(announcement.sound, Some(Sound::ShortBreak));
        pomodoro.advance();
        let announcement = pomodoro.announcement();
        assert_eq!(announcement.title.as_ref(), "Focus");
        assert_eq!(announcement.body.as_ref(), "25 min · Round 2 of 4");
        assert_eq!(announcement.sound, Some(Sound::Focus));
    }

    #[test]
    fn sound_settings_round_trip() {
        let config = Config {
            sounds: [true, false, true],
            ..Config::default()
        };
        let mut loaded = Config::default();
        loaded.load(&config.values());
        assert_eq!(loaded.sound(Phase::Work), Some(Sound::Focus));
        assert_eq!(loaded.sound(Phase::ShortBreak), None);
        assert_eq!(loaded.sound(Phase::LongBreak), Some(Sound::LongBreak));
    }

    #[test]
    fn counts_rounds_from_1_again_after_a_long_break() {
        let mut pomodoro = pomodoro();
        for _ in 0..7 {
            pomodoro.advance();
        }
        let announcement = pomodoro.announcement();
        assert_eq!(announcement.title.as_ref(), "Long break");
        assert_eq!(announcement.body.as_ref(), "15 min · Round 4 of 4");
        pomodoro.advance();
        assert_eq!(
            pomodoro.announcement().body.as_ref(),
            "25 min · Round 1 of 4"
        );
    }

    #[test]
    fn pauses_when_its_last_clock_stops() {
        let shared: Shared = Rc::new(RefCell::new(Timer {
            pomodoro: pomodoro(),
            clocks: 0,
            revision: Arc::default(),
        }));
        let first = Clocked::new(shared.clone());
        shared.borrow_mut().pomodoro.toggle();
        let second = Clocked::new(shared.clone());
        drop(first);
        assert!(shared.borrow().pomodoro.is_running());
        drop(second);
        assert!(!shared.borrow().pomodoro.is_running());
        assert!(shared.borrow().pomodoro.remaining() > Duration::from_secs(24 * 60));
    }
}
