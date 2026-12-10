//! The pomodoro: a timer that ends phases on time (and chimes) with every
//! panel hidden, and its view. The main window's page reads the same timer
//! through the `pomodoro` JS module.

use std::{
    cell::RefCell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_shell::{
    HostModule, HostObject, HostValue,
    gpui::{
        App, AppContext as _, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
        ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
        prelude::FluentBuilder as _, px, relative, rgb,
    },
};

use super::{Entry, Tool, ToolView};
use crate::{host::Place, native, revision::Revision};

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

    fn id(self) -> &'static str {
        match self {
            Phase::Work => "work",
            Phase::ShortBreak => "short",
            Phase::LongBreak => "long",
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
}

impl Default for Config {
    fn default() -> Self {
        Self {
            work: Duration::from_secs(25 * 60),
            short_break: Duration::from_secs(5 * 60),
            long_break: Duration::from_secs(15 * 60),
            rounds_before_long: 4,
        }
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
        Self { config, phase: Phase::Work, round: 1, clock }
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

    /// Moves to the next phase, keeping the clock running or paused as it was.
    fn advance(&mut self) {
        self.phase = match self.phase {
            Phase::Work if self.round.is_multiple_of(self.config.rounds_before_long) => Phase::LongBreak,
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
    revision: Arc<Revision>,
}

type Shared = Rc<RefCell<Timer>>;

/// The pomodoro: its view, the `pomodoro` JS module (the main window's
/// page), and the clock that ends phases on time.
pub fn tool() -> Tool {
    let timer: Shared =
        Rc::new(RefCell::new(Timer { pomodoro: Pomodoro::new(Config::default()), revision: Arc::default() }));
    let view_timer = timer.clone();
    Tool {
        entry: Entry {
            id: "pomodoro",
            name: "Pomodoro",
            place: Place::Top,
            // A short bar.
            places: &[Place::Top, Place::Bottom],
            // Glanced at; the keyboard stays with the app underneath.
            needs_focus: false,
        },
        modules: vec![module(&timer)],
        view: Box::new(move |_, cx| Rc::new(cx.new(|cx| PomodoroView::new(view_timer.clone(), false, cx)))),
        start: Some(Box::new(move |cx| spawn_clock(timer, cx))),
        save: None,
    }
}

impl Timer {
    fn snapshot(&self) -> HostValue {
        let p = &self.pomodoro;
        let secs = p.remaining().as_secs_f64().ceil() as u64;
        HostObject::new()
            .field("phase", p.phase.id())
            .field("label", p.phase.label())
            .field("round", p.round as f64)
            .field("remaining", secs as f64)
            .field("clock", format!("{:02}:{:02}", secs / 60, secs % 60))
            .field("running", p.is_running())
            .field("revision", self.revision.get() as f64)
            .into()
    }
}

const DECLARATIONS: &str = r#"
  export type Phase = "work" | "short" | "long";
  export interface PomodoroState {
    phase: Phase;
    label: string;
    round: number;
    /** Whole seconds left in the phase. */
    remaining: number;
    /** `remaining` as mm:ss. */
    clock: string;
    running: boolean;
    /** Bumped on every change; pass it to `changed`. */
    revision: number;
  }
  export function state(): PomodoroState;
  export function toggle(): PomodoroState;
  export function skip(): PomodoroState;
  export function reset(): PomodoroState;
  /** Resolves with the new revision as soon as it differs from `seen`. */
  export function changed(seen: number): Promise<number>;
"#;

/// The `pomodoro` JS module.
fn module(shared: &Shared) -> HostModule {
    let act = |f: fn(&mut Pomodoro)| {
        let shared = shared.clone();
        move |_: &gpui_shell::HostArguments| {
            let mut timer = shared.borrow_mut();
            f(&mut timer.pomodoro);
            timer.revision.bump();
            Ok(timer.snapshot())
        }
    };
    let revision = shared.borrow().revision.clone();
    let state = shared.clone();

    HostModule::new("pomodoro")
        .function("state", move |_| Ok(state.borrow().snapshot()))
        .function("toggle", act(Pomodoro::toggle))
        .function("skip", act(Pomodoro::advance))
        .function("reset", act(Pomodoro::reset))
        .async_function("changed", move |args| {
            let seen = args.number(0)? as u64;
            let revision = revision.clone();
            Ok(async move { Ok((revision.changed(seen).await as f64).into()) })
        })
        .declarations(DECLARATIONS)
}

/// Ends phases on time even when no panel is shown (with a chime), and bumps
/// the revision whenever the displayed second changes.
fn spawn_clock(shared: Shared, cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut shown_secs = None;
        loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let mut timer = shared.borrow_mut();
            let ended = timer.pomodoro.poll();
            if ended {
                native::chime();
            }
            let secs = timer.pomodoro.remaining().as_secs_f64().ceil() as u64;
            if ended || shown_secs != Some(secs) {
                shown_secs = Some(secs);
                timer.revision.bump();
            }
        }
    })
    .detach();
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
        Self { timer, large, focus: cx.focus_handle() }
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
        let (phase, round, clock, running) = {
            let timer = self.timer.borrow();
            let p = &timer.pomodoro;
            let secs = p.remaining().as_secs_f64().ceil() as u64;
            (p.phase, p.round, format!("{:02}:{:02}", secs / 60, secs % 60), p.is_running())
        };
        let accent = phase.accent();
        let (caption, digits, button_h, gap) = if self.large { (14., 80., 34., 16.) } else { (13., 56., 30., 12.) };
        let button = |id: &'static str, label: &'static str, primary: bool, f: fn(&mut Pomodoro)| {
            div()
                .id(SharedString::from(id))
                .flex()
                .items_center()
                .justify_center()
                .h(px(button_h))
                .px(px(if self.large { 20. } else { 16. }))
                .rounded(px(button_h / 2.))
                .text_size(px(caption))
                .map(|el| if primary { el.bg(rgb(accent)).text_color(rgb(0xffffff)) } else { el.bg(rgb(0xeeeeee)).text_color(rgb(0x18181b)) })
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
                    .child(div().text_color(rgb(0x71717a)).child(format!("Round {round}"))),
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
                    .child(button("toggle", if running { "Pause" } else { "Start" }, true, Pomodoro::toggle))
                    .child(button("skip", "Skip", false, Pomodoro::advance))
                    .child(button("reset", "Reset", false, Pomodoro::reset)),
            )
    }
}

impl ToolView for gpui_shell::gpui::Entity<PomodoroView> {
    fn view(&self) -> gpui_shell::gpui::AnyView {
        self.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.read(cx).focus.clone()
    }
}
