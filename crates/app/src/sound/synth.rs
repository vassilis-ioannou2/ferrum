//! The sounds themselves. They are calculated rather than recorded, which keeps
//! the application small and leaves no questions about who owns them.
//!
//! A piece that is put down is modelled as a short tap that makes a wooden board
//! ring: a handful of tones that do not form a chord and fade away quickly. The
//! signals for the beginning and the end of a game are played on something like a
//! marimba, whose bars have overtones at about four and ten times the pitch.

use super::Sound;
use std::f32::consts::TAU;

/// Samples per second.
pub const RATE: u32 = 48_000;

/// A recording in progress.
struct Tape {
    samples: Vec<f32>,
    /// State of a simple random number generator, for noise.
    random: u32,
}

impl Tape {
    fn new(seconds: f32) -> Tape {
        let length = (seconds * RATE as f32) as usize;
        Tape { samples: vec![0.0; length], random: 0x2F6E_2B1D }
    }

    /// Adds a sound from `start` seconds on. `signal` gets the time since then.
    fn add(&mut self, start: f32, mut signal: impl FnMut(f32) -> f32) {
        let first = (start * RATE as f32) as usize;
        for (i, sample) in self.samples.iter_mut().skip(first).enumerate() {
            *sample += signal(i as f32 / RATE as f32);
        }
    }

    /// A tone that starts at once and fades to a third every `fade` seconds.
    fn tone(&mut self, start: f32, pitch: f32, level: f32, fade: f32) {
        // Softens the beginning just enough not to crack.
        const RISE: f32 = 0.0007;
        self.add(start, |t| {
            let rise = (t / RISE).min(1.0);
            level * rise * (-t / fade).exp() * (TAU * pitch * t).sin()
        });
    }

    /// A very short burst of noise, the contact itself. A higher `brightness`,
    /// up to 1, keeps more of the hiss.
    fn tap(&mut self, start: f32, level: f32, fade: f32, brightness: f32) {
        let mut random = self.random;
        let mut smooth = 0.0;
        self.add(start, |t| {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            let noise = random as f32 / u32::MAX as f32 * 2.0 - 1.0;
            smooth += brightness * (noise - smooth);
            level * (-t / fade).exp() * smooth
        });
        self.random = random;
    }

    /// Something wooden is hit. Small and thin things have a high `pitch`, and
    /// hard ones ring brighter.
    fn wood(&mut self, start: f32, pitch: f32, level: f32, hardness: f32) {
        const MODES: [(f32, f32, f32); 7] = [
            // Pitch, level and duration compared with the lowest tone.
            (1.0, 0.8, 1.0),
            (1.62, 0.95, 0.85),
            (2.41, 0.85, 0.7),
            (3.38, 0.65, 0.5),
            (4.77, 0.5, 0.36),
            (6.73, 0.36, 0.25),
            (9.1, 0.24, 0.18),
        ];
        for (i, (ratio, strength, duration)) in MODES.into_iter().enumerate() {
            let strength = strength * hardness.powi(i as i32);
            self.tone(start, pitch * ratio, level * strength, 0.03 * duration);
        }
        self.tap(start, level * 2.2 * hardness, 0.0035, 0.5);
    }

    /// A bar of a marimba.
    fn bar(&mut self, start: f32, pitch: f32, level: f32, fade: f32) {
        self.tone(start, pitch, level, fade);
        self.tone(start, pitch * 3.93, level * 0.22, fade * 0.3);
        self.tone(start, pitch * 9.6, level * 0.07, fade * 0.1);
        self.tap(start, level * 0.12, 0.004, 0.25);
    }

    /// A little of the room the sound is in.
    fn room(mut self, amount: f32) -> Tape {
        for (delay, share) in [(0.0131, 0.5), (0.0229, 0.42), (0.0371, 0.33), (0.0593, 0.24)] {
            let delay = (delay * RATE as f32) as usize;
            for i in delay..self.samples.len() {
                self.samples[i] += self.samples[i - delay] * share * amount;
            }
        }
        self
    }

    /// Sets the loudness and lets the end fade to silence.
    fn finish(mut self, peak: f32) -> Vec<f32> {
        let highest = self.samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let gain = if highest > 0.0 { peak / highest } else { 0.0 };
        let length = self.samples.len();
        let tail = (length / 4).max(1);
        for (i, sample) in self.samples.iter_mut().enumerate() {
            let left = (length - i) as f32 / tail as f32;
            *sample *= gain * left.min(1.0);
        }
        self.samples
    }
}

/// Pitches of the notes used, in Hertz.
mod note {
    pub const F3: f32 = 174.61;
    pub const A3: f32 = 220.0;
    pub const C4: f32 = 261.63;
    pub const D4: f32 = 293.66;
    pub const F4: f32 = 349.23;
    pub const G4: f32 = 392.0;
    pub const C5: f32 = 523.25;
    pub const E5: f32 = 659.26;
    pub const G5: f32 = 783.99;
    pub const C6: f32 = 1046.5;
    pub const E6: f32 = 1318.5;
    pub const G6: f32 = 1568.0;
}

/// Calculates a sound. The samples lie between -1 and 1.
pub fn render(sound: Sound) -> Vec<f32> {
    use note::*;
    match sound {
        Sound::Move => {
            let mut tape = Tape::new(0.22);
            tape.wood(0.0, 310.0, 1.0, 0.9);
            tape.room(0.18).finish(0.65)
        }
        Sound::Capture => {
            // One piece knocks against the other and then lands on the board.
            let mut tape = Tape::new(0.32);
            tape.wood(0.0, 700.0, 0.7, 1.0);
            tape.wood(0.06, 262.0, 1.0, 0.95);
            tape.wood(0.105, 780.0, 0.15, 0.9);
            tape.room(0.2).finish(0.88)
        }
        Sound::Castle => {
            let mut tape = Tape::new(0.34);
            tape.wood(0.0, 310.0, 0.9, 0.9);
            tape.wood(0.115, 274.0, 1.0, 0.92);
            tape.room(0.18).finish(0.7)
        }
        Sound::Check => {
            let mut tape = Tape::new(0.75);
            tape.wood(0.0, 310.0, 0.9, 0.92);
            tape.bar(0.03, E5, 0.7, 0.16);
            tape.bar(0.15, E6, 0.62, 0.2);
            tape.room(0.2).finish(0.75)
        }
        Sound::Brilliant => {
            // Something sparkles after the piece has landed.
            let mut tape = Tape::new(1.3);
            tape.wood(0.0, 310.0, 1.0, 0.95);
            for (i, pitch) in [G5, C6, E6].into_iter().enumerate() {
                tape.bar(0.07 + 0.065 * i as f32, pitch, 0.5, 0.16);
            }
            tape.bar(0.265, G6, 0.6, 0.32);
            tape.bar(0.265, C6, 0.35, 0.3);
            tape.room(0.35).finish(0.75)
        }
        Sound::Start => {
            let mut tape = Tape::new(0.9);
            tape.bar(0.0, C5, 0.8, 0.2);
            tape.bar(0.13, G5, 0.85, 0.26);
            tape.room(0.25).finish(0.6)
        }
        Sound::Win => {
            let mut tape = Tape::new(2.0);
            tape.wood(0.0, 280.0, 0.9, 0.95);
            for (i, pitch) in [C5, E5, G5].into_iter().enumerate() {
                tape.bar(0.1 + 0.12 * i as f32, pitch, 0.75, 0.3);
            }
            for (pitch, level) in [(C4, 0.5), (G4, 0.45), (C5, 0.6), (E5, 0.6), (C6, 0.8)] {
                tape.bar(0.5, pitch, level, 0.5);
            }
            tape.room(0.3).finish(0.85)
        }
        Sound::Loss => {
            let mut tape = Tape::new(2.0);
            tape.wood(0.0, 250.0, 1.0, 0.9);
            for (i, pitch) in [F4, D4].into_iter().enumerate() {
                tape.bar(0.14 + 0.24 * i as f32, pitch, 0.8, 0.34);
            }
            for (pitch, level) in [(F3, 0.8), (A3, 0.45), (C4, 0.3), (D4, 0.55)] {
                tape.bar(0.64, pitch, level, 0.55);
            }
            tape.room(0.3).finish(0.8)
        }
        Sound::Draw => {
            let mut tape = Tape::new(1.3);
            tape.wood(0.0, 290.0, 0.9, 0.9);
            for start in [0.12, 0.34] {
                tape.bar(start, G4, 0.7, 0.3);
                tape.bar(start, C5, 0.6, 0.3);
            }
            tape.room(0.25).finish(0.7)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loudness(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn sounds_are_clean() {
        for sound in Sound::ALL {
            let samples = render(sound);
            let seconds = samples.len() as f32 / RATE as f32;
            assert!((0.1..2.5).contains(&seconds), "{sound:?} takes {seconds} s");
            assert!(samples.iter().all(|s| s.is_finite()), "{sound:?}");
            let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!((0.5..0.9).contains(&peak), "{sound:?} reaches {peak}");
            // It begins right away and ends in silence, or it would crack.
            let (beginning, end) = (&samples[..RATE as usize / 50], &samples[samples.len() - 48..]);
            assert!(loudness(beginning) > 0.05, "{sound:?} starts late");
            assert!(loudness(end) < 0.002, "{sound:?} is cut off");
            let mean = samples.iter().sum::<f32>() / samples.len() as f32;
            assert!(mean.abs() < 0.01, "{sound:?} is off centre by {mean}");
        }
    }

    #[test]
    fn a_capture_sounds_different_from_a_move() {
        assert!(loudness(&render(Sound::Capture)) > 1.2 * loudness(&render(Sound::Move)));
    }
}
