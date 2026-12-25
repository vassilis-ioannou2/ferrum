//! What there is to hear: pieces on the board, and signals for check and for the
//! beginning and end of a game.

mod output;
pub mod synth;

use std::sync::mpsc::{Sender, channel};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sound {
    /// A new game begins.
    Start,
    Move,
    Capture,
    Castle,
    Check,
    Brilliant,
    /// Checkmate, unless it was the user who lost.
    Win,
    Loss,
    Draw,
}

impl Sound {
    pub const ALL: [Sound; 9] = [
        Sound::Start,
        Sound::Move,
        Sound::Capture,
        Sound::Castle,
        Sound::Check,
        Sound::Brilliant,
        Sound::Win,
        Sound::Loss,
        Sound::Draw,
    ];

    fn index(self) -> usize {
        Sound::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }
}

/// A sound that is to be played, and by how much its samples are multiplied.
type Request = (Sound, f32);

/// Plays sounds without keeping anybody waiting. On a computer that cannot play
/// any, nothing happens.
#[derive(Default)]
pub struct Sounds {
    speaker: Option<Sender<Request>>,
    last: Option<Sound>,
}

impl Sounds {
    /// Real sounds. [`Sounds::default`] only pretends.
    pub fn audible() -> Sounds {
        let (sender, receiver) = channel();
        let play = move || {
            let recordings = Sound::ALL.map(synth::render);
            output::run(&receiver, &recordings);
        };
        let thread = std::thread::Builder::new().name("sound".into()).spawn(play);
        Sounds { speaker: thread.is_ok().then_some(sender), last: None }
    }

    /// Plays a sound with a volume from 0 to 1.
    pub fn play(&mut self, sound: Sound, volume: f32) {
        self.last = Some(sound);
        if let Some(speaker) = &self.speaker {
            // Ears work differently: half of the energy does not sound half as
            // loud. If nobody is listening any more, there is nothing to do.
            let _ = speaker.send((sound, volume * volume));
        }
    }

    /// The last sound that was asked for.
    pub fn last(&self) -> Option<Sound> {
        self.last
    }
}
