//! The sounds themselves. They are calculated rather than recorded, which keeps
//! the application small and leaves no questions about who owns them.
//!
//! There is nothing to hear but wood, as on a real board. When a piece is put down, a few
//! strong tones are over within a hundredth of a second, and a faint mixture of many others
//! follows them. No tone may last longer than the rest, or it would sound like a bell.

use super::Sound;
use std::f32::consts::TAU;

/// Samples per second.
pub const RATE: u32 = 48_000;

/// How high the lowest strong tone of a piece on the board is, in Hertz.
const PIECE: f32 = 530.0;

/// The strong tones: how high they are compared with the lowest one, how loud (some begin in
/// the other direction), and after how many periods a third is left.
const STRONG: [(f32, f32, f32); 9] = [
    (1.0, 0.99, 2.3),
    (1.22, -0.91, 2.6),
    (1.58, 0.66, 2.8),
    (1.92, 0.42, 3.8),
    (2.4, 0.44, 3.5),
    (3.22, -0.35, 3.4),
    (4.14, 0.24, 5.0),
    (5.28, 0.24, 4.5),
    (6.68, 0.18, 6.0),
];

/// How many faint tones there are.
const FAINT: usize = 48;
/// How loud each of them is.
const FAINT_LEVEL: f32 = 0.08;

/// How long a knock is, in seconds.
const LENGTH: f32 = 0.12;

/// When something is hit, how loud, how high and how soft; see [`Tape::knock`].
type Knock = (f32, f32, f32, f32);

/// Calculates a sound. The samples lie between -1 and 1.
pub fn render(sound: Sound) -> Vec<f32> {
    let (peak, knocks): (f32, Vec<Knock>) = match sound {
        // A piece is put down.
        Sound::Move => (0.6, vec![(0.0, 1.0, 1.0, 1.0)]),
        // It hits the other piece first.
        Sound::Capture => (0.85, vec![(0.0, 0.7, 2.0, 0.7), (0.055, 1.0, 0.9, 0.9)]),
        // First the king, then the rook.
        Sound::Castle => (0.6, vec![(0.0, 0.9, 1.0, 1.0), (0.13, 1.0, 0.88, 1.0)]),
        // A knock on the board calls for attention.
        Sound::Check => (0.8, vec![(0.0, 0.8, 1.0, 1.0), (0.09, 1.0, 1.7, 0.7)]),
        // It gets higher and higher.
        Sound::Brilliant => (
            0.85,
            vec![
                (0.0, 0.8, 1.0, 1.0),
                (0.12, 0.7, 1.26, 0.8),
                (0.19, 0.8, 1.5, 0.8),
                (0.26, 1.0, 2.0, 0.7),
            ],
        ),
        // The pieces are put in their places.
        Sound::Start => (
            0.6,
            vec![
                (0.0, 0.5, 1.2, 1.3),
                (0.1, 0.55, 1.05, 1.3),
                (0.18, 0.6, 1.3, 1.3),
                (0.3, 1.0, 0.95, 1.0),
            ],
        ),
        // The last move, and the other king falls over.
        Sound::Win => (0.9, chain((0.0, 0.9, 1.0, 0.8), fall(0.3, 1.1, 1.0))),
        // The own one falls more slowly.
        Sound::Loss => (0.8, chain((0.0, 0.8, 0.85, 1.3), fall(0.36, 0.75, 1.3))),
        // Both kings are put in the middle of the board.
        Sound::Draw => (0.6, vec![(0.0, 1.0, 0.85, 1.2), (0.32, 1.0, 0.85, 1.2)]),
    };
    let end = knocks.last().map_or(0.0, |knock| knock.0);
    let mut tape = Tape { samples: vec![0.0; count(end + LENGTH)], random: 0x2F6E_2B1D };
    for knock in knocks {
        tape.knock(knock);
    }
    let highest = tape.samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    tape.samples.iter().map(|s| s * peak / highest).collect()
}

fn chain(first: Knock, others: impl Iterator<Item = Knock>) -> Vec<Knock> {
    std::iter::once(first).chain(others).collect()
}

/// The king falls over. It bounces on its head and its foot in turn, each time sooner and
/// more quietly.
fn fall(start: f32, pitch: f32, slowness: f32) -> impl Iterator<Item = Knock> {
    let (mut at, mut pause, mut level) = (start, 0.115 * slowness, 1.0);
    (0..7).map(move |i| {
        let knock = (at, level, pitch * if i % 2 == 0 { 1.0 } else { 1.27 }, 0.8);
        at += pause;
        pause *= 0.62;
        level *= 0.6;
        knock
    })
}

/// How many samples that is.
fn count(seconds: f32) -> usize {
    (seconds * RATE as f32) as usize
}

/// A recording in progress.
struct Tape {
    samples: Vec<f32>,
    /// State of a simple random number generator.
    random: u32,
}

impl Tape {
    /// Something between 0 and 1.
    fn random(&mut self) -> f32 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 17;
        self.random ^= self.random << 5;
        self.random as f32 / u32::MAX as f32
    }

    /// Something wooden is hit. Pitch and softness are compared with a piece that is put on
    /// the board: small things sound higher, and hard ones brighter.
    fn knock(&mut self, (start, level, pitch, softness): Knock) {
        let pitch = PIECE * pitch;
        let mut wood = vec![0.0; count(LENGTH)];
        // The two things hit each other and are pushed away again.
        wood[0] = 3.0;
        wood[1] = -3.0;
        for (ratio, level, periods) in STRONG {
            tone(&mut wood, pitch * ratio, level, periods / (pitch * ratio));
        }
        // The board answers a moment later. Its tones are spread evenly, but not regularly.
        let mut board = vec![0.0; wood.len()];
        for i in 0..FAINT {
            let place = (i as f32 + self.random()) / FAINT as f32;
            let pitch = pitch * 0.42 * 9.0f32.powf(place);
            let level = if self.random() < 0.5 { FAINT_LEVEL } else { -FAINT_LEVEL };
            tone(&mut board, pitch, level, (7.0 / pitch).min(0.014));
        }
        for (i, (wood, board)) in wood.iter_mut().zip(board).enumerate() {
            *wood += board * (1.0 - (-(i as f32) / (0.004 * RATE as f32)).exp());
        }
        // They touch for a moment, longer if they are soft. That takes away the highest tones.
        for _ in 0..2 {
            smooth(&mut wood, count(0.0002 * softness).max(1));
        }
        for (sample, wood) in self.samples.iter_mut().skip(count(start)).zip(wood) {
            *sample += level * wood;
        }
    }
}

/// Adds a tone that needs `fade` seconds to fall to a third.
fn tone(samples: &mut [f32], pitch: f32, level: f32, fade: f32) {
    // A point runs around a circle that gets smaller and smaller.
    let (sin, cos) = (TAU * pitch / RATE as f32).sin_cos();
    let shrink = (-1.0 / (fade * RATE as f32)).exp();
    let (mut x, mut y) = (level, 0.0);
    for sample in samples {
        *sample += y;
        (x, y) = (shrink * (x * cos - y * sin), shrink * (x * sin + y * cos));
    }
}

/// Replaces every sample by the mean of the last `width` ones.
fn smooth(samples: &mut [f32], width: usize) {
    let before = samples.to_vec();
    for (i, sample) in samples.iter_mut().enumerate() {
        *sample = before[(i + 1).saturating_sub(width)..=i].iter().sum::<f32>() / width as f32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn energy(samples: &[f32]) -> f32 {
        samples.iter().map(|s| s * s).sum()
    }

    fn loudness(samples: &[f32]) -> f32 {
        (energy(samples) / samples.len() as f32).sqrt()
    }

    #[test]
    fn sounds_are_clean() {
        for sound in Sound::ALL {
            let samples = render(sound);
            let seconds = samples.len() as f32 / RATE as f32;
            assert!((0.1..1.0).contains(&seconds), "{sound:?} takes {seconds} s");
            assert!(samples.iter().all(|s| s.is_finite()), "{sound:?}");
            let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!((0.5..0.95).contains(&peak), "{sound:?} reaches {peak}");
            // It begins right away, or it would come too late.
            assert!(loudness(&samples[..count(0.02)]) > 0.05, "{sound:?} starts late");
            let mean = samples.iter().sum::<f32>() / samples.len() as f32;
            assert!(mean.abs() < 0.005, "{sound:?} is off centre by {mean}");
        }
    }

    #[test]
    fn nothing_rings_like_a_bell() {
        for sound in Sound::ALL {
            let samples = render(sound);
            let last_knock = samples.len() - count(LENGTH);
            let after = |seconds: f32| loudness(&samples[last_knock + count(seconds)..]);
            assert!(after(0.06) < 0.002, "{sound:?} is still at {}", after(0.06));
            assert!(after(0.11) < 0.0001, "{sound:?} is cut off");
        }
    }

    #[test]
    fn a_capture_is_louder_than_a_move() {
        assert!(energy(&render(Sound::Capture)) > 1.5 * energy(&render(Sound::Move)));
    }
}
