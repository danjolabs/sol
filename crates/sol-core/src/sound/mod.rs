//! The sounds a notification can make: Windows' own, or one of Sol's, which
//! `tones.rs` makes from sine waves.

mod tones;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sound {
    None,
    /// The system's notification sound.
    System,
    /// Four notes of the Westminster chimes.
    Westminster,
    /// One low strike of a clock.
    Strike,
    /// Three rising notes.
    Focus,
    /// Three falling notes.
    Break,
    /// Two short, high notes.
    Ping,
}

impl Sound {
    /// As Settings shows it.
    pub fn label(self) -> &'static str {
        match self {
            Sound::None => "None",
            Sound::System => "Windows",
            Sound::Westminster => "Westminster",
            Sound::Strike => "Strike",
            Sound::Focus => "Focus",
            Sound::Break => "Break",
            Sound::Ping => "Ping",
        }
    }

    /// Plays it and returns at once. Sounds can overlap.
    pub fn play(self) {
        match self {
            Sound::None => {}
            Sound::System => play_system(),
            sound => {
                // The audio device stays open only while something plays.
                std::thread::spawn(move || {
                    if let Some(samples) = tones::samples(sound)
                        && let Err(error) = play_samples(samples)
                    {
                        eprintln!("sol: {} not played: {error}", sound.label());
                    }
                });
            }
        }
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

/// Silent off Windows.
fn play_system() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC};
        let name: Vec<u16> = "Notification.Default\0".encode_utf16().collect();
        unsafe {
            PlaySoundW(name.as_ptr(), std::ptr::null_mut(), SND_ALIAS | SND_ASYNC);
        }
    }
}
