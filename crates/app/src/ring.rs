//! What is heard while a call rings, here or where the other is.

use rune::{AudioClip, AudioClipPlayer};

use crate::calls::Tone;

const RATE: usize = 24_000;

/// Plays one tone at a time, until the next one.
#[derive(Default)]
pub struct Ring(Option<AudioClipPlayer>);

impl Ring {
    pub fn play(&mut self, tone: Tone) {
        self.0 = None;
        if tone == Tone::Quiet {
            return;
        }
        let player = AudioClip::from_pcm_f32(RATE as u32, 1, round(tone))
            .map_err(|error| error.to_string())
            .and_then(|clip| AudioClipPlayer::open(clip).map_err(|error| error.to_string()));
        match player {
            Ok(player) => {
                player.set_looping(true);
                player.play();
                self.0 = Some(player);
            }
            Err(error) => log::warn!("a call rings, but nobody hears it: {error}"),
        }
    }
}

/// One round of `tone`, to be played over and over.
fn round(tone: Tone) -> Vec<f32> {
    /// Pitch, when it begins and how fast it fades, in seconds.
    type Note = (f32, f32, f32);
    let (length, loud, notes): (f32, f32, &[Note]) = match tone {
        Tone::Quiet => (0.0, 0.0, &[]),
        // Rises twice, as from a small bell.
        Tone::Ringing => (
            3.5,
            0.30,
            &[
                (659.3, 0.0, 0.30),
                (830.6, 0.18, 0.30),
                (987.8, 0.36, 0.40),
                (659.3, 0.9, 0.30),
                (830.6, 1.08, 0.30),
                (987.8, 1.26, 0.40),
            ],
        ),
        Tone::Calling => (4.0, 0.10, &[(425.0, 0.0, 0.6)]),
    };
    let mut sound = vec![0.0; (length * RATE as f32) as usize];
    for (pitch, begins, fades) in notes {
        let from = (begins * RATE as f32) as usize;
        for (at, sample) in sound[from..].iter_mut().enumerate() {
            let t = at as f32 / RATE as f32;
            // Begins softly enough not to click.
            let shape = (t / 0.008).min(1.0) * (-t / fades).exp();
            let turn = t * pitch * std::f32::consts::TAU;
            *sample += loud * shape * (turn.sin() + 0.25 * (2.0 * turn).sin());
        }
    }
    sound
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_ends_in_silence_and_is_never_too_loud() {
        for tone in [Tone::Ringing, Tone::Calling] {
            let sound = round(tone);
            let loudest = sound.iter().fold(0f32, |most, s| most.max(s.abs()));
            assert!((0.05..1.0).contains(&loudest), "{loudest}");
            assert!(sound[sound.len() - 100..].iter().all(|s| s.abs() < 0.01));
        }
    }
}
