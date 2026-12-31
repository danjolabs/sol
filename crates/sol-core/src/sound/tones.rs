//! Sol's sounds: struck notes, each a few sine waves that fade out.

use std::{f32::consts::TAU, num::NonZero};

use super::Sound;

pub const RATE: NonZero<u32> = NonZero::new(44_100).unwrap();

/// What is struck: how its sine waves relate, and how a note begins and ends.
struct Voice {
    /// Each wave as (multiple of the pitch, loudness, how long it rings
    /// beside the pitch). High ones ring shorter, or it would sound beeped
    /// rather than struck.
    waves: &'static [(f32, f32, f32)],
    /// Seconds to full loudness: starting there would click.
    attack: f32,
    /// Seconds before a note's end in which it goes down to silence, at most
    /// the whole note.
    release: f32,
    volume: f32,
}

/// A soft bell: whole multiples sound clean.
const BELL: Voice = Voice {
    waves: &[(1., 1., 1.), (2., 0.35, 1. / 2.), (3., 0.12, 1. / 3.)],
    attack: 0.006,
    release: f32::INFINITY,
    volume: 0.4,
};

/// A clock's metal rod. The multiples are a little off, as in metal, and the
/// two close to 1 drift against each other: the slow waver of a gong.
const ROD: Voice = Voice {
    waves: &[
        (1.000, 1.00, 1.00),
        (1.004, 0.45, 0.90),
        (2.005, 0.55, 0.60),
        (3.010, 0.32, 0.38),
        (4.170, 0.22, 0.22),
        (5.430, 0.14, 0.13),
        (8.210, 0.08, 0.05),
    ],
    attack: 0.003,
    release: 0.4,
    volume: 0.5,
};

struct Note {
    hz: f32,
    /// Seconds from the sound's start.
    at: f32,
    length: f32,
    /// Seconds until it has faded to about a third.
    ring: f32,
}

const E3: f32 = 164.81;
const B3: f32 = 246.94;
const E4: f32 = 329.63;
const F4_SHARP: f32 = 369.99;
const G4_SHARP: f32 = 415.30;
const C5: f32 = 523.25;
const E5: f32 = 659.25;
const G5: f32 = 783.99;
const A5: f32 = 880.;
const C6: f32 = 1046.5;

/// A sound's samples, one channel at [`RATE`].
pub fn samples(sound: Sound) -> Vec<f32> {
    let bell = |hz, at, length| Note {
        hz,
        at,
        length,
        ring: length / 5.,
    };
    // A rod rings on until the sound ends at `end`.
    let rod = |hz, at, ring, end: f32| Note {
        hz,
        at,
        length: end - at,
        ring,
    };
    let (voice, notes) = match sound {
        Sound::Westminster => (
            ROD,
            vec![
                rod(B3, 0., 0.5, 3.),
                rod(F4_SHARP, 0.45, 0.5, 3.),
                rod(G4_SHARP, 0.9, 0.5, 3.),
                rod(E4, 1.35, 0.6, 3.),
            ],
        ),
        Sound::Strike => (ROD, vec![rod(E3, 0., 0.65, 2.)]),
        Sound::ShortBreak => (
            BELL,
            vec![bell(C5, 0., 0.7), bell(E5, 0.13, 0.7), bell(G5, 0.26, 1.2)],
        ),
        Sound::LongBreak => (
            BELL,
            vec![
                bell(C5, 0., 0.7),
                bell(E5, 0.13, 0.7),
                bell(G5, 0.26, 0.7),
                bell(C6, 0.39, 1.2),
            ],
        ),
        Sound::Focus => (
            BELL,
            vec![bell(G5, 0., 0.9), bell(E5, 0.2, 0.9), bell(C5, 0.4, 1.5)],
        ),
        Sound::Ping => (BELL, vec![bell(A5, 0., 0.5), bell(C6, 0.09, 0.9)]),
    };
    render(&voice, &notes)
}

fn render(voice: &Voice, notes: &[Note]) -> Vec<f32> {
    let rate = RATE.get() as f32;
    let end = notes.iter().map(|n| n.at + n.length).fold(0., f32::max);
    let mut mix = vec![0f32; (end * rate) as usize];
    for note in notes {
        let start = (note.at * rate) as usize;
        for (i, out) in mix.iter_mut().skip(start).enumerate() {
            let t = i as f32 / rate;
            if t >= note.length {
                break;
            }
            let release = voice.release.min(note.length);
            let edges = (t / voice.attack).min(1.) * ((note.length - t) / release).min(1.);
            for (multiple, loudness, ring) in voice.waves {
                let fade = (-t / (note.ring * ring)).exp();
                *out += (TAU * note.hz * multiple * t).sin() * loudness * fade * edges;
            }
        }
    }
    let peak = mix.iter().fold(f32::EPSILON, |peak, s| peak.max(s.abs()));
    for sample in &mut mix {
        *sample *= voice.volume / peak;
    }
    mix
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_start_and_end_in_silence_and_stay_in_range() {
        for sound in [
            Sound::Westminster,
            Sound::Strike,
            Sound::Focus,
            Sound::ShortBreak,
            Sound::LongBreak,
            Sound::Ping,
        ] {
            let samples = samples(sound);
            let seconds = samples.len() as f32 / RATE.get() as f32;
            assert!((0.5..=3.).contains(&seconds), "{sound:?}: {seconds} s");
            assert!(samples[0].abs() < 0.001, "{sound:?} starts with a click");
            let last = samples[samples.len() - 1];
            assert!(last.abs() < 0.001, "{sound:?} ends with a click");
            assert!(samples.iter().all(|s| s.abs() <= 0.501), "{sound:?}");
        }
    }
}
