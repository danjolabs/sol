//! The hourly chime: a notification with a sound on the hour, while the tool
//! is on and within its days and hours. It has no view, only rows in Settings.

use std::{cell::RefCell, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::{
    App, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, Task,
    Window, div, px,
};
use jiff::{Timestamp, ZonedDateTime};
use serde_json::{Map, Value, json};
use sol_core::{
    Entry, Notification, Notifies, OwnSettings, PageFactory, Place, Revision, Sound, Tool,
    WindowType, notify,
    ui::{Steps, button, dropdown, nested, segment, setting_row, stepper, toggle},
};

const ID: &str = "hourly-chime";
const NAME: &str = "Hourly chime";

/// The longest wait between looks at the clock: a timer set for the whole hour
/// would be off after the computer sleeps or its clock is changed.
const MAX_WAIT: Duration = Duration::from_secs(20);

/// Each weekday, Monday first: its name in `settings.json` and in Settings.
const DAYS: [(&str, &str); 7] = [
    ("mon", "Mon"),
    ("tue", "Tue"),
    ("wed", "Wed"),
    ("thu", "Thu"),
    ("fri", "Fri"),
    ("sat", "Sat"),
    ("sun", "Sun"),
];
const DAYS_KEY: &str = "days";
const FROM_KEY: &str = "from_hour";
const UNTIL_KEY: &str = "until_hour";
const SOUND_ENABLED_KEY: &str = "sound_enabled";
const SOUND_KEY: &str = "sound";
const LAST_HOUR: u8 = 23;
const SOUNDS: [(Sound, &str); 2] = [
    (Sound::Westminster, "Westminster"),
    (Sound::Strike, "Strike"),
];

/// When it rings, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Schedule {
    /// Monday first.
    days: [bool; 7],
    /// The first and the last hour it rings, both included; `from` is never
    /// after `until`.
    from: u8,
    until: u8,
    sound_enabled: bool,
    sound: Sound,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            days: [true, true, true, true, true, false, false],
            from: 9,
            until: 18,
            sound_enabled: true,
            sound: Sound::Westminster,
        }
    }
}

impl Schedule {
    fn includes(&self, now: &ZonedDateTime) -> bool {
        let day = now.weekday().to_monday_zero_offset() as usize;
        let hour = now.hour() as u8;
        self.days[day] && (self.from..=self.until).contains(&hour)
    }

    /// Moves `until` along if it would be earlier.
    fn set_from(&mut self, hour: u8) {
        self.from = hour.min(LAST_HOUR);
        self.until = self.until.max(self.from);
    }

    /// Moves `from` along if it would be later.
    fn set_until(&mut self, hour: u8) {
        self.until = hour.min(LAST_HOUR);
        self.from = self.from.min(self.until);
    }

    fn load(&mut self, values: &Map<String, Value>) {
        if let Some(days) = values.get(DAYS_KEY).and_then(Value::as_array) {
            self.days = DAYS.map(|(key, _)| days.iter().any(|day| day == key));
        }
        let hour = |key| {
            let hour = values.get(key).and_then(Value::as_u64)?;
            Some(u8::try_from(hour).unwrap_or(LAST_HOUR))
        };
        if let Some(from) = hour(FROM_KEY) {
            self.set_from(from);
        }
        if let Some(until) = hour(UNTIL_KEY) {
            self.set_until(until);
        }
        if let Some(enabled) = values.get(SOUND_ENABLED_KEY).and_then(Value::as_bool) {
            self.sound_enabled = enabled;
        }
        if let Some(value) = values.get(SOUND_KEY)
            && let Some((sound, _)) = SOUNDS.iter().find(|(sound, _)| json!(sound) == *value)
        {
            self.sound = *sound;
        }
    }

    fn played_sound(&self) -> Option<Sound> {
        self.sound_enabled.then_some(self.sound)
    }

    fn values(&self) -> Map<String, Value> {
        let days: Vec<&str> = DAYS
            .iter()
            .zip(self.days)
            .filter_map(|((key, _), on)| on.then_some(*key))
            .collect();
        Map::from_iter([
            (DAYS_KEY.into(), json!(days)),
            (FROM_KEY.into(), json!(self.from)),
            (UNTIL_KEY.into(), json!(self.until)),
            (SOUND_ENABLED_KEY.into(), json!(self.sound_enabled)),
            (SOUND_KEY.into(), json!(self.sound)),
        ])
    }

    fn schema() -> Value {
        let default = Self::default();
        let hour = |default: u8, description: &str| {
            json!({
                "type": "integer", "minimum": 0, "maximum": LAST_HOUR, "default": default, "description": description
            })
        };
        json!({
            DAYS_KEY: {
                "type": "array",
                "items": { "enum": DAYS.map(|(key, _)| key) },
                "default": default.values()[DAYS_KEY],
                "description": "The days it rings"
            },
            FROM_KEY: hour(default.from, "The first hour it rings"),
            UNTIL_KEY: hour(default.until, "The last hour it rings, included"),
            SOUND_ENABLED_KEY: {
                "type": "boolean", "default": default.sound_enabled, "description": "Ring with a sound"
            },
            SOUND_KEY: {
                "enum": SOUNDS.map(|(sound, _)| sound),
                "default": default.sound,
                "description": "The sound"
            },
        })
    }
}

type Shared = Rc<RefCell<Schedule>>;

/// The hourly chime tool.
pub fn tool() -> Tool {
    let schedule = Shared::default();
    let changed: Arc<Revision> = Arc::default();
    let (clock_schedule, sample_schedule, load_schedule, values_schedule, view_changed) = (
        schedule.clone(),
        schedule.clone(),
        schedule.clone(),
        schedule.clone(),
        changed.clone(),
    );
    let view = |part| -> PageFactory {
        let (schedule, changed) = (schedule.clone(), view_changed.clone());
        Box::new(move |_, cx| {
            let (schedule, changed) = (schedule.clone(), changed.clone());
            cx.new(|_| ChimeSettings {
                part,
                schedule,
                changed,
            })
            .into()
        })
    };
    Tool {
        entry: Entry {
            id: ID,
            name: NAME,
            place: Place::Top,
            places: &[],
            window_type: WindowType::Popup,
        },
        view: None,
        page: None,
        start: None,
        while_on: Some(Box::new(move |cx| spawn_clock(clock_schedule.clone(), cx))),
        notifies: Some(Notifies {
            sample: Rc::new(move || {
                announcement(
                    &ZonedDateTime::now(),
                    sample_schedule.borrow().played_sound(),
                )
            }),
            enabled: Rc::new(|| true),
            view: view(Part::Sound),
        }),
        save: None,
        state: None,
        settings: Some(OwnSettings {
            title: "Schedule",
            load: Box::new(move |values| load_schedule.borrow_mut().load(values)),
            values: Box::new(move || values_schedule.borrow().values()),
            schema: Schedule::schema(),
            changed,
            view: view(Part::Schedule),
        }),
    }
}

fn spawn_clock(schedule: Shared, cx: &mut App) -> Task<()> {
    cx.spawn(async move |cx| {
        let mut now = ZonedDateTime::now();
        let mut hour = hour_of(&now);
        loop {
            cx.background_executor()
                .timer(until_next_hour(&now).min(MAX_WAIT))
                .await;
            now = ZonedDateTime::now();
            if strikes(&mut hour, &now) && schedule.borrow().includes(&now) {
                let announcement = announcement(&now, schedule.borrow().played_sound());
                cx.update(|cx| notify(announcement, cx));
            }
        }
    })
}

/// When the local hour `now` is in began. Not a multiple of 3600 seconds in
/// every time zone.
fn hour_of(now: &ZonedDateTime) -> Timestamp {
    let into_hour = jiff::SignedDuration::new(
        i64::from(now.minute()) * 60 + i64::from(now.second()),
        now.subsec_nanosecond(),
    );
    now.timestamp() - into_hour
}

fn until_next_hour(now: &ZonedDateTime) -> Duration {
    let into_hour = Duration::new(
        now.minute() as u64 * 60 + now.second() as u64,
        now.subsec_nanosecond() as u32,
    );
    Duration::from_secs(60 * 60).saturating_sub(into_hour)
}

/// Moves `hour` to the one `now` is in. True if that is a new one that has only
/// just begun: waking the computer at 11:40 must not ring for 11:00.
fn strikes(hour: &mut Timestamp, now: &ZonedDateTime) -> bool {
    let current = hour_of(now);
    std::mem::replace(hour, current) != current && now.minute() == 0
}

fn announcement(now: &ZonedDateTime, sound: Option<Sound>) -> Notification {
    Notification {
        id: ID.into(),
        title: time_label(now).into(),
        body: NAME.into(),
        sound,
    }
}

/// `3:00 PM`.
fn time_label(now: &ZonedDateTime) -> String {
    now.strftime("%-I:%M %p").to_string()
}

#[derive(Clone, Copy)]
enum Part {
    Schedule,
    Sound,
}

/// A part of the chime's own rows in Settings.
struct ChimeSettings {
    part: Part,
    schedule: Shared,
    changed: Arc<Revision>,
}

impl ChimeSettings {
    fn change(&mut self, f: impl FnOnce(&mut Schedule), cx: &mut Context<Self>) {
        f(&mut self.schedule.borrow_mut());
        self.changed.bump();
        cx.notify();
    }

    fn hour(
        &self,
        key: &str,
        hour: u8,
        reset: u8,
        set: fn(&mut Schedule, u8),
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let view = cx.entity();
        let steps = Steps {
            min: 0.,
            max: f32::from(LAST_HOUR),
            step: 1.,
            reset: f32::from(reset),
        };
        stepper(
            format!("{ID}-{key}"),
            f32::from(hour),
            steps,
            Rc::new(move |value, cx| {
                view.update(cx, |this, cx| {
                    this.change(|schedule| set(schedule, value.round() as u8), cx)
                })
            }),
        )
    }
}

impl ChimeSettings {
    fn schedule_rows(&self, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let schedule = self.schedule.borrow().clone();
        let default = Schedule::default();
        let days = div()
            .flex()
            .flex_none()
            .gap(px(4.))
            .children(DAYS.iter().enumerate().map(|(index, (key, label))| {
                segment(
                    format!("{ID}-{key}"),
                    label,
                    schedule.days[index],
                    cx.listener(move |this, _, _, cx| {
                        this.change(|schedule| schedule.days[index] = !schedule.days[index], cx)
                    }),
                )
            }));
        let from = self.hour(
            FROM_KEY,
            schedule.from,
            default.from,
            Schedule::set_from,
            cx,
        );
        let until = self.hour(
            UNTIL_KEY,
            schedule.until,
            default.until,
            Schedule::set_until,
            cx,
        );
        vec![
            setting_row("Days", None, days.into_any_element(), false),
            setting_row(
                "From",
                Some("The first hour it rings, on a 24-hour clock."),
                from,
                false,
            ),
            setting_row(
                "Until",
                Some("The last hour it rings: 18 includes 6 PM."),
                until,
                false,
            ),
        ]
    }

    fn sound_rows(&self, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let schedule = self.schedule.borrow().clone();
        let sound = toggle(
            format!("{ID}-{SOUND_ENABLED_KEY}"),
            schedule.sound_enabled,
            cx.listener(|this, _, _, cx| {
                this.change(
                    |schedule| schedule.sound_enabled = !schedule.sound_enabled,
                    cx,
                )
            }),
        );
        let mut rows = vec![setting_row("Sound", None, sound, false)];
        if schedule.sound_enabled {
            let view = cx.entity();
            let picked = schedule.sound;
            let choice = div()
                .flex()
                .flex_none()
                .gap(px(4.))
                .child(button(
                    format!("{ID}-{SOUND_KEY}-play"),
                    "Play",
                    false,
                    move |_, _, _| picked.play(),
                ))
                .child(dropdown(
                    &format!("{ID}-{SOUND_KEY}"),
                    &SOUNDS,
                    picked,
                    move |sound, cx| {
                        view.update(cx, |this, cx| {
                            this.change(|schedule| schedule.sound = sound, cx)
                        })
                    },
                ));
            rows.push(nested(setting_row(
                "Chime",
                None,
                choice.into_any_element(),
                false,
            )));
        }
        rows
    }
}

impl Render for ChimeSettings {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().flex().flex_col().children(match self.part {
            Part::Schedule => self.schedule_rows(cx),
            Part::Sound => self.sound_rows(cx),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(time: &str) -> ZonedDateTime {
        at_in(time, "+09:00[+09:00]")
    }

    fn at_in(time: &str, zone: &str) -> ZonedDateTime {
        format!("2026-12-31T{time}{zone}").parse().unwrap()
    }

    #[test]
    fn strikes_once_as_an_hour_begins() {
        let mut hour = hour_of(&at("10:59:40"));
        assert!(!strikes(&mut hour, &at("10:59:59.9")));
        assert!(strikes(&mut hour, &at("11:00:00.01")));
        assert!(!strikes(&mut hour, &at("11:00:20")));
        assert!(!strikes(&mut hour, &at("11:59:59")));
        assert!(strikes(&mut hour, &at("12:00:00")));
    }

    #[test]
    fn stays_quiet_for_an_hour_slept_through() {
        let mut hour = hour_of(&at("10:50:00"));
        assert!(!strikes(&mut hour, &at("11:40:00")));
        assert!(strikes(&mut hour, &at("12:00:00")));
    }

    #[test]
    fn follows_the_local_hour_in_a_half_hour_time_zone() {
        let zone = "+05:30[+05:30]";
        let mut hour = hour_of(&at_in("10:59:00", zone));
        assert!(strikes(&mut hour, &at_in("11:00:00", zone)));
        assert!(!strikes(&mut hour, &at_in("11:30:00", zone)));
    }

    #[test]
    fn waits_for_the_rest_of_the_hour() {
        assert_eq!(until_next_hour(&at("10:59:59.5")).as_millis(), 500);
        assert_eq!(until_next_hour(&at("11:00:00")).as_secs(), 3600);
    }

    #[test]
    fn writes_the_time_on_a_12_hour_clock() {
        assert_eq!(time_label(&at("15:00:00")), "3:00 PM");
        assert_eq!(time_label(&at("00:00:00")), "12:00 AM");
    }

    #[test]
    fn rings_on_its_days_from_the_first_to_the_last_hour() {
        // A Thursday.
        let mut schedule = Schedule::default();
        assert!(!schedule.includes(&at("08:00:00")));
        assert!(schedule.includes(&at("09:00:00")));
        assert!(schedule.includes(&at("18:00:00")));
        assert!(!schedule.includes(&at("19:00:00")));
        schedule.days[3] = false;
        assert!(!schedule.includes(&at("12:00:00")));
    }

    #[test]
    fn keeps_from_at_or_before_until() {
        let mut schedule = Schedule::default();
        schedule.set_from(20);
        assert_eq!((schedule.from, schedule.until), (20, 20));
        schedule.set_until(7);
        assert_eq!((schedule.from, schedule.until), (7, 7));
        schedule.set_until(200);
        assert_eq!(schedule.until, LAST_HOUR);
    }

    #[test]
    fn settings_round_trip() {
        let schedule = Schedule {
            days: [false, true, false, false, false, false, true],
            from: 20,
            until: 22,
            sound_enabled: false,
            sound: Sound::Strike,
        };
        let mut loaded = Schedule::default();
        loaded.load(&schedule.values());
        assert_eq!(loaded, schedule);
        let mut untouched = Schedule::default();
        untouched.load(&Map::new());
        assert_eq!(untouched, Schedule::default());
    }

    #[test]
    fn keeps_its_sound_if_settings_name_another() {
        let mut schedule = Schedule::default();
        schedule.load(&Map::from_iter([(SOUND_KEY.into(), json!("ping"))]));
        assert_eq!(schedule.sound, Sound::Westminster);
        schedule.load(&Map::from_iter([(SOUND_KEY.into(), json!("strike"))]));
        assert_eq!(schedule.sound, Sound::Strike);
    }
}
