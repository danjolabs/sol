//! The sounds a notification can make. `tones.rs` makes them from sine waves.

mod tones;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sound {
    /// Four notes of the Westminster chimes.
    Westminster,
    /// One low strike of a clock.
    Strike,
    /// Three falling notes: back to work.
    Focus,
    /// Three rising notes.
    ShortBreak,
    /// The short break's, and a fourth.
    LongBreak,
    /// Two short, high notes.
    Ping,
}

impl Sound {
    /// Plays it and returns at once. Sounds can overlap.
    pub fn play(self) {
        // The audio device stays open only while something plays.
        std::thread::spawn(move || {
            if let Err(error) = play_samples(tones::samples(self)) {
                eprintln!("sol: {self:?} not played: {error}");
            }
        });
    }
}

fn play_samples(samples: Vec<f32>) -> Result<(), rodio::DeviceSinkError> {
    use std::{num::NonZero, time::Duration};
    let mut device = rodio::DeviceSinkBuilder::open_default_sink()?;
    device.log_on_drop(false);
    let player = rodio::Player::connect_new(device.mixer());
    player.append(rodio::buffer::SamplesBuffer::new(
        NonZero::<u16>::MIN,
        tones::RATE,
        samples,
    ));
    player.sleep_until_end();
    // The last samples are handed over by then, but not all heard yet.
    std::thread::sleep(Duration::from_millis(200));
    Ok(())
}
