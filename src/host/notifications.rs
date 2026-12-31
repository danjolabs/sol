//! Shows the tools' notifications the way settings say: through Windows, or as
//! a card of Sol's own at the bottom right that never takes the focus.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window,
    WindowOptions, div, px, rgb,
};
use sol_core::{Notification, chime, set_notifier, ui::theme};

use super::{Shared, files::setting::NotificationType, panel_options};
use crate::platform::{
    native::{self, NativeHandle},
    toast, win,
};

/// The card's size and its distance from the work area's edges, logical px.
const WIDTH: f32 = 340.;
const HEIGHT: f32 = 76.;
const MARGIN: f32 = 16.;

/// How long a card stays, not counting the time the pointer is on it.
const SHOWN_FOR: Duration = Duration::from_secs(6);
const TICK: Duration = Duration::from_millis(200);

/// Sol's cards: one at a time.
#[derive(Default)]
struct Cards {
    /// Goes up with every card, so that one still opening knows it was replaced.
    latest: Cell<u64>,
    window: RefCell<Option<AnyWindowHandle>>,
}

impl Cards {
    fn close(&self, cx: &mut App) {
        if let Some(window) = self.window.take() {
            // Fails for a card that a click has closed.
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }
}

/// Makes `sol_core::notify` show notifications.
pub fn install(state: Shared, cx: &mut App) {
    let cards = Rc::new(Cards::default());
    set_notifier(
        move |notification, cx| {
            let settings = state.borrow().notifications;
            match settings.kind {
                NotificationType::System => show_system(&state, notification, cx),
                NotificationType::Sol if !settings.over_full_screen && win::full_screen() => state
                    .borrow_mut()
                    .log(format!("{} not shown over full screen", notification.id)),
                NotificationType::Sol => show_card(&state, &cards, notification, cx),
            }
        },
        cx,
    );
}

fn show_system(state: &Shared, notification: Notification, cx: &mut App) {
    let sending = cx.background_executor().spawn(async move {
        toast::show(notification.id, &notification.title, &notification.body)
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
    let number = cards.latest.get() + 1;
    cards.latest.set(number);
    cards.close(cx);
    chime();
    let options = WindowOptions {
        app_id: Some(sol_identity::APP_ID.into()),
        ..panel_options(cx)
    };
    let opening = cx.open_window(options, move |_, cx| cx.new(|_| Card(notification)));
    let (state, cards) = (state.clone(), cards.clone());
    cx.spawn(async move |cx| {
        let window: AnyWindowHandle = match opening.await {
            Ok(window) => window.into(),
            Err(error) => {
                state
                    .borrow_mut()
                    .log(format!("notification not shown: {error:#}"));
                return;
            }
        };
        let hide_from_capture = state.borrow().hide_from_capture;
        let hwnd = cx.update(|cx| {
            window
                .update(cx, |_, window, _| {
                    if cards.latest.get() != number {
                        window.remove_window();
                        return None;
                    }
                    let hwnd = native::native_handle(window)?;
                    place(hwnd, hide_from_capture);
                    // Shown without focus, it would wait for its next
                    // invalidation to paint.
                    window.refresh();
                    *cards.window.borrow_mut() = Some(window.window_handle());
                    Some(hwnd)
                })
                .ok()
                .flatten()
        });
        let Some(hwnd) = hwnd else { return };
        let mut shown = Duration::ZERO;
        while shown < SHOWN_FOR {
            cx.background_executor().timer(TICK).await;
            let open = cx.update(|cx| window.update(cx, |_, _, _| ()).is_ok());
            if !open {
                return;
            }
            if !pointer_on(hwnd) {
                shown += TICK;
            }
        }
        if cards.latest.get() == number {
            cx.update(|cx| cards.close(cx));
        }
    })
    .detach();
}

/// Puts a card's window at the bottom right of the work area and shows it.
fn place(hwnd: NativeHandle, hide_from_capture: bool) {
    native::make_borderless(hwnd);
    win::never_activate(hwnd);
    if hide_from_capture {
        native::set_hidden_from_capture(hwnd, true);
    }
    if let Some((area, scale)) = win::work_area(hwnd) {
        let px = |v: f32| (v * scale).round() as i32;
        let (right, bottom) = (area.right - px(MARGIN), area.bottom - px(MARGIN));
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
    win::show(hwnd, false);
}

fn pointer_on(hwnd: NativeHandle) -> bool {
    match (win::cursor_pos(), win::rect(hwnd)) {
        (Some((x, y)), Some(r)) => (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y),
        _ => false,
    }
}

struct Card(Notification);

impl Render for Card {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("notification")
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(2.))
            .px(px(16.))
            .bg(rgb(theme::BACKGROUND))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .text_color(rgb(theme::FOREGROUND))
            .hover(|style| style.bg(rgb(theme::CHROME)))
            .on_click(|_, window, _| window.remove_window())
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(self.0.title.clone()),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(theme::MUTED))
                    .truncate()
                    .child(self.0.body.clone()),
            )
    }
}
