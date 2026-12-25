//! Getting samples to the loudspeaker, one sound at a time. A reply or a verdict can follow a
//! move so quickly that they would run into each other otherwise.
//!
//! What this takes is a part of every system, so it is no additional requirement.

use super::synth::RATE;
use super::{Request, Sound};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::Device;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::Device;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::Device;

const CHANNELS: usize = 2;
/// Loudspeakers fall asleep when there is nothing to play. A moment of silence, in samples,
/// wakes them up, or they would swallow the beginning of the sound.
const SILENCE: usize = RATE as usize / 25;
/// The device is released when there was nothing to play for so long.
const PATIENCE: Duration = Duration::from_secs(3);
/// Do not ask for a device again and again if there is none.
const RETRY: Duration = Duration::from_secs(10);

/// Other systems stay silent.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
struct Device;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
impl Device {
    fn open() -> Option<Device> {
        None
    }

    fn play(&self, _samples: &[i16]) -> bool {
        false
    }
}

/// Plays whatever is asked for until the other side hangs up.
pub fn run(requests: &Receiver<Request>, recordings: &[Vec<f32>; Sound::ALL.len()]) {
    let mut device: Option<Device> = None;
    let mut no_device_until = Instant::now();
    loop {
        let patience = if device.is_some() { PATIENCE } else { Duration::MAX };
        let (sound, gain) = match requests.recv_timeout(patience) {
            Ok(request) => latest(request, requests),
            Err(RecvTimeoutError::Timeout) => {
                device = None;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let mut samples = Vec::new();
        if device.is_none() && Instant::now() >= no_device_until {
            device = Device::open();
            match device {
                Some(_) => samples.resize(SILENCE * CHANNELS, 0),
                None => no_device_until = Instant::now() + RETRY,
            }
        }
        for sample in &recordings[sound.index()] {
            samples.extend([number(sample * gain); CHANNELS]);
        }
        if device.as_ref().is_some_and(|device| !device.play(&samples)) {
            device = None;
        }
    }
}

/// What to play next. If several sounds have been waiting, only the latest will be heard.
fn latest(first: Request, others: &Receiver<Request>) -> Request {
    others.try_iter().last().unwrap_or(first)
}

/// Turns a sample into the kind of number that sound systems understand.
fn number(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
}

/// Puts samples into the form of a WAV file.
#[cfg(any(windows, test))]
fn wav(samples: &[i16]) -> Vec<u8> {
    let size = size_of_val(samples) as u32;
    let frame = 2 * CHANNELS as u16;
    let mut file = Vec::with_capacity(44 + size as usize);
    file.extend(b"RIFF");
    file.extend((36 + size).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    // Plain samples.
    file.extend(1u16.to_le_bytes());
    file.extend((CHANNELS as u16).to_le_bytes());
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * u32::from(frame)).to_le_bytes());
    file.extend(frame.to_le_bytes());
    file.extend(16u16.to_le_bytes());
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    file.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
    file
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn what_has_been_overtaken_is_left_out() {
        let (sender, receiver) = channel();
        assert_eq!(latest((Sound::Check, 1.0), &receiver), (Sound::Check, 1.0));
        for sound in [Sound::Move, Sound::Brilliant] {
            sender.send((sound, 0.5)).unwrap();
        }
        assert_eq!(latest((Sound::Move, 0.5), &receiver), (Sound::Brilliant, 0.5));
    }

    /// With or without a loudspeaker. There is nothing to hear.
    #[test]
    fn playing_comes_to_an_end() {
        let (sender, receiver) = channel();
        sender.send((Sound::Move, 0.0)).unwrap();
        drop(sender);
        let start = Instant::now();
        run(&receiver, &Sound::ALL.map(|_| vec![0.5; 1000]));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn samples_become_whole_numbers() {
        assert_eq!([0.0, 0.5, -0.5, 9.0].map(number), [0, 16383, -16383, 32767]);
    }

    #[test]
    fn a_wav_file_has_the_right_shape() {
        let file = wav(&[1, -2, 300, 0]);
        assert_eq!(file.len(), 44 + 8);
        assert_eq!(&file[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(file[4..8].try_into().unwrap()) as usize, file.len() - 8);
        assert_eq!(&file[36..40], b"data");
        assert_eq!(file[44..], [1, 0, 254, 255, 44, 1, 0, 0]);
    }
}
