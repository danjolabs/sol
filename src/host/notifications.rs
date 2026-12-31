//! Shows the tools' notifications the way settings say: through Windows, or as
//! a card of Sol's own at the bottom right that never takes the focus and lets
//! clicks through to the app under it, except on its close button.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, FontWeight, IntoElement,
    ParentElement as _, Pixels, Render, StatefulInteractiveElement as _, Styled as _, Window,
    WindowOptions, canvas, div, px, rgb,
};
use sol_core::{Notification, chime, set_notifier, ui::theme};

use super::{
    Shared, files::setting::NotificationType, panel_options, pointer_over, tool_window::icon_button,
};
use crate::platform::{
    native::{self, NativeHandle},
    toast, win,
};

/// The card's size and its distance from the work area's edges, logical px.
const WIDTH: f32 = 340.;
const HEIGHT: f32 = 76.;
const MARGIN: f32 = 16.;

/// How long a card stays, not counting the time the pointer is on its close button.
const SHOWN_FOR: Duration = Duration::from_secs(6);
/// Short enough that the close button takes a click as the pointer gets there.
const TICK: Duration = Duration::from_millis(30);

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
    let close_button = CloseButton::default();
    let card = Card {
        notification,
        close_button: close_button.clone(),
    };
    let opening = cx.open_window(options, move |_, cx| cx.new(|_| card));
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
        let mut last = Instant::now();
        while shown < SHOWN_FOR {
            cx.background_executor().timer(TICK).await;
            let open = cx.update(|cx| window.update(cx, |_, _, _| ()).is_ok());
            if !open {
                return;
            }
            let now = Instant::now();
            let closable = pointer_over(hwnd, close_button.get());
            win::set_click_through(hwnd, !closable);
            if !closable {
                shown += now - last;
            }
            last = now;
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
    // Clicks go through a window only while it is drawn at an alpha.
    win::set_alpha(hwnd, Some(u8::MAX));
    win::set_click_through(hwnd, true);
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

/// Where a card's close button was last drawn, logical px in its window.
type CloseButton = Rc<Cell<Option<Bounds<Pixels>>>>;

struct Card {
    notification: Notification,
    close_button: CloseButton,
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
    }
}
