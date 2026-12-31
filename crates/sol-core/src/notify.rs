//! Notifications: a tool says what happened, and the host shows it the way
//! settings say.

use std::rc::Rc;

use gpui_kit::{App, Global, SharedString};

use crate::Sound;

#[derive(Clone, Debug)]
pub struct Notification {
    /// The id of the tool that sends it. A new one replaces the tool's last
    /// instead of piling up.
    pub id: SharedString,
    pub title: SharedString,
    pub body: SharedString,
    /// None: silent.
    pub sound: Option<Sound>,
}

type Show = dyn Fn(Notification, &mut App);

#[derive(Clone)]
struct Notifier(Rc<Show>);

impl Global for Notifier {}

/// Sets what shows the notifications.
pub fn set_notifier(show: impl Fn(Notification, &mut App) + 'static, cx: &mut App) {
    cx.set_global(Notifier(Rc::new(show)));
}

/// Shows a notification, with its sound.
pub fn notify(notification: Notification, cx: &mut App) {
    if let Some(notifier) = cx.try_global::<Notifier>().cloned() {
        (notifier.0)(notification, cx);
    }
}
