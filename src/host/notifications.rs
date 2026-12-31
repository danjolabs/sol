//! Shows the tools' notifications the way settings say: through Windows, or as
//! a card of Sol's own at the bottom right that never takes the focus and lets
//! clicks through to the app under it, except on its close button. Cards of
//! several tools stack upwards.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Context, FontWeight, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, WindowOptions, canvas, div, px, relative, rgb,
};
use sol_core::{Notification, Sound, set_notifier, ui::theme};

use super::{
    Shared, files::setting::NotificationType, panel_options, pointer_over, tool_window::icon_button,
};
use crate::platform::{
    native::{self, NativeHandle},
    toast, win,
};

/// A card's size, its distance from the work area's edges, and the gap to the
/// card under it, logical px.
const WIDTH: f32 = 340.;
const HEIGHT: f32 = 76.;
const MARGIN: f32 = 16.;
const GAP: f32 = 8.;

/// How long a card stays, not counting the time the pointer is on its close button.
const SHOWN_FOR: Duration = Duration::from_secs(6);
/// Short enough that the close button takes a click as the pointer gets there.
const TICK: Duration = Duration::from_millis(30);

/// The cards that are up, the lowest first: whose each is, and its number.
#[derive(Default)]
struct Cards {
    up: RefCell<Vec<(SharedString, u64)>>,
    last_number: Cell<u64>,
}

impl Cards {
    /// Adds a card on top, in place of the last one with the same id, whose
    /// window closes once it finds itself gone. Returns the card's number.
    fn add(&self, id: SharedString) -> u64 {
        let number = self.last_number.get() + 1;
        self.last_number.set(number);
        let mut up = self.up.borrow_mut();
        up.retain(|(other, _)| *other != id);
        up.push((id, number));
        number
    }

    fn remove(&self, number: u64) {
        self.up.borrow_mut().retain(|(_, other)| *other != number);
    }

    /// How many cards are under it; none once it is gone.
    fn level(&self, number: u64) -> Option<usize> {
        self.up
            .borrow()
            .iter()
            .position(|(_, other)| *other == number)
    }
}

/// Makes `sol_core::notify` show notifications.
pub fn install(state: Shared, cx: &mut App) {
    let cards = Rc::new(Cards::default());
    set_notifier(
        move |notification, cx| {
            let settings = {
                let s = state.borrow();
                s.tool(&notification.id)
                    .and_then(|tool| tool.notifications)
                    .unwrap_or(s.notifications)
            };
            match settings.kind {
                NotificationType::System => show_system(&state, notification, cx),
                NotificationType::Sol if !settings.over_full_screen && win::full_screen() => state
                    .borrow_mut()
                    .log(format!("{} not shown over full screen", notification.id)),
                NotificationType::Sol if settings.during_do_not_disturb => {
                    show_card(&state, &cards, notification, cx)
                }
                NotificationType::Sol => {
                    let asking = cx
                        .background_executor()
                        .spawn(async { toast::do_not_disturb() });
                    let (state, cards) = (state.clone(), cards.clone());
                    cx.spawn(async move |cx| {
                        if asking.await {
                            state.borrow_mut().log(format!(
                                "{} not shown during Do Not Disturb",
                                notification.id
                            ));
                            return;
                        }
                        cx.update(|cx| show_card(&state, &cards, notification, cx));
                    })
                    .detach();
                }
            }
        },
        cx,
    );
}

fn show_system(state: &Shared, notification: Notification, cx: &mut App) {
    let sending = cx.background_executor().spawn(async move {
        // Windows takes only its own sounds from an app that isn't packaged.
        let silent = notification.sound != Sound::System;
        toast::show(
            &notification.id,
            &notification.title,
            &notification.body,
            silent,
        )?;
        if silent && !toast::do_not_disturb() {
            notification.sound.play();
        }
        Ok::<(), String>(())
    });
    let state = state.clone();
    cx.spawn(async move |_| {
        if let Err(error) = sending.await {
            state
                .borrow_mut()
                .log(format!("notification not shown: {error}"));
        }
    })
    .detach();
}

fn show_card(state: &Shared, cards: &Rc<Cards>, notification: Notification, cx: &mut App) {
    let number = cards.add(notification.id.clone());
    notification.sound.play();
    let options = WindowOptions {
        app_id: Some(sol_identity::APP_ID.into()),
        ..panel_options(cx)
    };
    let close_button = CloseButton::default();
    let time_left = Rc::new(Cell::new(1.));
    let card = Card {
        notification,
        close_button: close_button.clone(),
        time_left: time_left.clone(),
    };
    let opening = cx.open_window(options, move |_, cx| cx.new(|_| card));
    let (state, cards) = (state.clone(), cards.clone());
    cx.spawn(async move |cx| {
        let window: AnyWindowHandle = match opening.await {
            Ok(window) => window.into(),
            Err(error) => {
                cards.remove(number);
                state
                    .borrow_mut()
                    .log(format!("notification not shown: {error:#}"));
                return;
            }
        };
        let hwnd = cx.update(|cx| {
            window
                .update(cx, |_, window, _| native::native_handle(window))
                .ok()
                .flatten()
        });
        if let Some(hwnd) = hwnd {
            let hide_from_capture = state.borrow().hide_from_capture;
            prepare(hwnd, hide_from_capture);
            run_card(window, hwnd, number, &cards, &close_button, &time_left, cx).await;
        }
        cards.remove(number);
        cx.update(|cx| {
            // Fails for a card that a click has closed.
            let _ = window.update(cx, |_, window, _| window.remove_window());
        });
    })
    .detach();
}

/// Shows a card's window until its time is over, a click has closed it or
/// another card replaces it, moving it down as cards under it go.
async fn run_card(
    window: AnyWindowHandle,
    hwnd: NativeHandle,
    number: u64,
    cards: &Cards,
    close_button: &CloseButton,
    time_left: &Cell<f32>,
    cx: &mut AsyncApp,
) {
    let mut placed = None;
    let mut shown = Duration::ZERO;
    let mut last = Instant::now();
    while shown < SHOWN_FOR {
        let Some(level) = cards.level(number) else {
            return;
        };
        if placed != Some(level) {
            place(hwnd, level);
            if placed.is_none() {
                win::show(hwnd, false);
            }
            placed = Some(level);
        }
        time_left.set(1. - shown.as_secs_f32() / SHOWN_FOR.as_secs_f32());
        if cx
            .update(|cx| window.update(cx, |_, window, _| window.refresh()))
            .is_err()
        {
            return;
        }
        cx.background_executor().timer(TICK).await;
        let now = Instant::now();
        let closable = pointer_over(hwnd, close_button.get());
        win::set_click_through(hwnd, !closable);
        if !closable {
            shown += now - last;
        }
        last = now;
    }
}

/// Makes a card's window a frameless one that takes neither clicks nor focus.
fn prepare(hwnd: NativeHandle, hide_from_capture: bool) {
    native::make_borderless(hwnd);
    win::never_activate(hwnd);
    if hide_from_capture {
        native::set_hidden_from_capture(hwnd, true);
    }
    // Clicks go through a window only while it is drawn at an alpha.
    win::set_alpha(hwnd, Some(u8::MAX));
    win::set_click_through(hwnd, true);
}

/// Puts a card's window at the bottom right of the work area, above `level`
/// other cards.
fn place(hwnd: NativeHandle, level: usize) {
    let Some((area, scale)) = win::work_area(hwnd) else {
        return;
    };
    let px = |v: f32| (v * scale).round() as i32;
    let right = area.right - px(MARGIN);
    let bottom = area.bottom - px(MARGIN + level as f32 * (HEIGHT + GAP));
    win::set_rect(
        hwnd,
        win::Rect {
            left: right - px(WIDTH),
            top: bottom - px(HEIGHT),
            right,
            bottom,
        },
    );
}

/// Where a card's close button was last drawn, logical px in its window.
type CloseButton = Rc<Cell<Option<Bounds<Pixels>>>>;

struct Card {
    notification: Notification,
    close_button: CloseButton,
    /// From 1 down to 0, the bar at the bottom.
    time_left: Rc<Cell<f32>>,
}

impl Render for Card {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let drawn = self.close_button.clone();
        // Segoe Fluent Icons: ChromeClose.
        let close = icon_button("close", "\u{E8BB}", false)
            .relative()
            .rounded(px(6.))
            .on_click(|_, window, _| window.remove_window())
            .child(
                canvas(move |bounds, _, _| drawn.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            );
        div()
            .relative()
            .size_full()
            .flex()
            .gap(px(8.))
            .pl(px(16.))
            .pr(px(8.))
            .py(px(8.))
            .bg(rgb(theme::BACKGROUND))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .text_color(rgb(theme::FOREGROUND))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(self.notification.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(theme::MUTED))
                            .truncate()
                            .child(self.notification.body.clone()),
                    ),
            )
            .child(div().flex_none().h(px(28.)).child(close))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .h(px(3.))
                    .w(relative(self.time_left.get()))
                    .bg(rgb(theme::FOCUS)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_stack_and_move_down_as_others_go() {
        let cards = Cards::default();
        let chime = cards.add("hourly-chime".into());
        let pomodoro = cards.add("pomodoro".into());
        assert_eq!(
            (cards.level(chime), cards.level(pomodoro)),
            (Some(0), Some(1))
        );
        cards.remove(chime);
        assert_eq!((cards.level(chime), cards.level(pomodoro)), (None, Some(0)));
    }

    #[test]
    fn a_tools_new_card_replaces_its_last() {
        let cards = Cards::default();
        let first = cards.add("pomodoro".into());
        let second = cards.add("pomodoro".into());
        assert_eq!((cards.level(first), cards.level(second)), (None, Some(0)));
    }
}
