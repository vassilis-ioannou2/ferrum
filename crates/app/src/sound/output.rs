//! Getting samples to the loudspeaker.
//!
//! Neither implementation adds a requirement: Windows has always been able to
//! play a sound from memory, and on Linux the ALSA library, which every desktop
//! has, is only looked for when the application is already running.

pub use platform::run;

/// Loudspeakers fall asleep when there is nothing to play. A moment of silence, in samples,
/// wakes them up, or they would swallow the beginning of the sound.
#[cfg(any(target_os = "linux", windows, test))]
const SILENCE: usize = crate::sound::synth::RATE as usize / 25;

#[cfg(target_os = "linux")]
mod platform {
    use super::SILENCE;
    use crate::sound::synth::RATE;
    use crate::sound::{Request, Sound};
    use libloading::{Library, Symbol};
    use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
    use std::ptr::null_mut;
    use std::sync::mpsc::{Receiver, RecvTimeoutError};
    use std::time::{Duration, Instant};

    /// Samples that are calculated at once, a hundredth of a second.
    const PORTION: usize = RATE as usize / 100;
    const CHANNELS: usize = 2;
    /// How far ahead of the ear the calculation is, in microseconds.
    const LATENCY: c_uint = 40_000;
    /// The device is released when there was nothing to play for so long.
    const PATIENCE: Duration = Duration::from_secs(3);
    /// Do not ask for a device again and again if there is none.
    const RETRY: Duration = Duration::from_secs(10);

    type Handle = *mut c_void;

    /// The few functions of ALSA that are needed.
    struct Alsa {
        open: unsafe extern "C" fn(*mut Handle, *const c_char, c_int, c_int) -> c_int,
        set_params:
            unsafe extern "C" fn(Handle, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int,
        write: unsafe extern "C" fn(Handle, *const c_void, c_ulong) -> c_long,
        recover: unsafe extern "C" fn(Handle, c_int, c_int) -> c_int,
        drain: unsafe extern "C" fn(Handle) -> c_int,
        prepare: unsafe extern "C" fn(Handle) -> c_int,
        close: unsafe extern "C" fn(Handle) -> c_int,
        /// Keeps the functions where they are.
        _library: Library,
    }

    impl Alsa {
        fn load() -> Option<Alsa> {
            // SAFETY: a system library without side effects when loaded. Names
            // and types are those of its documented interface, which has been
            // stable for decades.
            unsafe {
                let library = Library::new("libasound.so.2").ok()?;
                fn copy<T: Copy>(symbol: Result<Symbol<T>, libloading::Error>) -> Option<T> {
                    symbol.ok().map(|s| *s)
                }
                Some(Alsa {
                    open: copy(library.get(b"snd_pcm_open\0"))?,
                    set_params: copy(library.get(b"snd_pcm_set_params\0"))?,
                    write: copy(library.get(b"snd_pcm_writei\0"))?,
                    recover: copy(library.get(b"snd_pcm_recover\0"))?,
                    drain: copy(library.get(b"snd_pcm_drain\0"))?,
                    prepare: copy(library.get(b"snd_pcm_prepare\0"))?,
                    close: copy(library.get(b"snd_pcm_close\0"))?,
                    _library: library,
                })
            }
        }
    }

    /// An open connection to the sound system.
    struct Device<'a> {
        alsa: &'a Alsa,
        handle: Handle,
    }

    impl<'a> Device<'a> {
        fn open(alsa: &'a Alsa, name: &std::ffi::CStr) -> Option<Device<'a>> {
            const PLAYBACK: c_int = 0;
            const SIGNED_16_BIT_LITTLE_ENDIAN: c_int = 2;
            const INTERLEAVED: c_int = 3;
            let mut handle = null_mut();
            // SAFETY: the name is a valid string, and ALSA fills in the handle.
            if unsafe { (alsa.open)(&mut handle, name.as_ptr(), PLAYBACK, 0) } < 0 {
                return None;
            }
            // From here on, dropping the device closes it.
            let device = Device { alsa, handle };
            // SAFETY: the handle is open.
            let set = unsafe {
                (alsa.set_params)(
                    handle,
                    SIGNED_16_BIT_LITTLE_ENDIAN,
                    INTERLEAVED,
                    CHANNELS as c_uint,
                    RATE,
                    1,
                    LATENCY,
                )
            };
            (set >= 0).then_some(device)
        }

        /// Waits until there is room for the samples. Returns `false` if the
        /// device is gone.
        fn write(&self, samples: &[i16]) -> bool {
            let mut rest = samples;
            while !rest.is_empty() {
                let frames = (rest.len() / CHANNELS) as c_ulong;
                // SAFETY: the pointer and the number of frames describe `rest`.
                let done = unsafe { (self.alsa.write)(self.handle, rest.as_ptr().cast(), frames) };
                if done > 0 {
                    rest = &rest[(done as usize * CHANNELS).min(rest.len())..];
                // SAFETY: the handle is open.
                } else if done == 0
                    || unsafe { (self.alsa.recover)(self.handle, done as c_int, 1) } < 0
                {
                    return false;
                }
            }
            true
        }

        /// Plays what has been written to the end and gets ready for more.
        fn finish(&self) -> bool {
            // SAFETY: the handle is open.
            unsafe { (self.alsa.drain)(self.handle) >= 0 && (self.alsa.prepare)(self.handle) >= 0 }
        }
    }

    impl Drop for Device<'_> {
        fn drop(&mut self) {
            // SAFETY: the handle is open and not used afterwards.
            unsafe { (self.alsa.close)(self.handle) };
        }
    }

    /// A sound that is being played.
    struct Voice<'a> {
        rest: &'a [f32],
        gain: f32,
    }

    /// Adds up what is being played now.
    fn mix(voices: &mut Vec<Voice>, portion: &mut [i16]) {
        for (i, frame) in portion.as_chunks_mut::<CHANNELS>().0.iter_mut().enumerate() {
            let sum: f32 =
                voices.iter().map(|v| v.rest.get(i).copied().unwrap_or(0.0) * v.gain).sum();
            frame.fill((sum.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16);
        }
        let frames = portion.len() / CHANNELS;
        for voice in voices.iter_mut() {
            voice.rest = voice.rest.get(frames..).unwrap_or(&[]);
        }
        voices.retain(|voice| !voice.rest.is_empty());
    }

    /// Plays whatever is asked for until the other side hangs up.
    pub fn run(requests: &Receiver<Request>, recordings: &[Vec<f32>; Sound::ALL.len()]) {
        let Some(alsa) = Alsa::load() else { return };
        // For tests, which should not make any noise.
        let name = std::env::var("FERRUM_SOUND_DEVICE").unwrap_or_else(|_| "default".into());
        let Ok(name) = std::ffi::CString::new(name) else { return };
        let mut device: Option<Device> = None;
        let mut no_device_until = Instant::now();
        let mut voices: Vec<Voice> = Vec::new();
        let mut portion = vec![0i16; PORTION * CHANNELS];
        loop {
            let voice = |(sound, gain): Request| Voice { rest: &recordings[sound.index()], gain };
            if voices.is_empty() {
                let patience = if device.is_some() { PATIENCE } else { Duration::MAX };
                match requests.recv_timeout(patience) {
                    Ok(request) => voices.push(voice(request)),
                    Err(RecvTimeoutError::Timeout) => {
                        device = None;
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            voices.extend(requests.try_iter().map(voice));
            if device.is_none() && Instant::now() >= no_device_until {
                device = Device::open(&alsa, &name);
                match &device {
                    Some(open) => {
                        open.write(&[0; SILENCE * CHANNELS]);
                    }
                    None => no_device_until = Instant::now() + RETRY,
                }
            }
            let Some(open) = &device else {
                voices.clear();
                continue;
            };
            mix(&mut voices, &mut portion);
            if !open.write(&portion) || (voices.is_empty() && !open.finish()) {
                device = None;
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::mpsc::channel;

        #[test]
        fn sounds_can_overlap() {
            let (long, short) = (vec![0.25; PORTION + 10], vec![0.5; 100]);
            let mut voices =
                vec![Voice { rest: &long, gain: 1.0 }, Voice { rest: &short, gain: 0.5 }];
            let mut portion = vec![0; PORTION * CHANNELS];
            mix(&mut voices, &mut portion);
            let sample = |value: f32| (value * f32::from(i16::MAX)) as i16;
            assert_eq!(portion[..4], [sample(0.5); 4]);
            assert_eq!(portion[99 * CHANNELS], sample(0.5));
            assert_eq!(portion[100 * CHANNELS], sample(0.25));
            assert_eq!(voices.len(), 1);
            mix(&mut voices, &mut portion);
            assert_eq!((portion[9 * CHANNELS], portion[10 * CHANNELS]), (sample(0.25), 0));
            assert!(voices.is_empty());
        }

        #[test]
        fn without_a_device_nothing_happens() {
            let Some(alsa) = Alsa::load() else { return };
            assert!(Device::open(&alsa, c"no such device").is_none());
            // This one swallows everything.
            if let Some(device) = Device::open(&alsa, c"null") {
                assert!(device.write(&[0; 2 * PORTION]));
                assert!(device.finish());
                assert!(device.write(&[0; 2 * PORTION]));
            }
            // Hanging up ends the thread.
            let (sender, receiver) = channel();
            drop(sender);
            run(&receiver, &Sound::ALL.map(|_| Vec::new()));
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::wav;
    use crate::sound::{Request, Sound};
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::mpsc::Receiver;

    const SND_ASYNC: u32 = 0x1;
    const SND_NODEFAULT: u32 = 0x2;
    const SND_MEMORY: u32 = 0x4;

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(sound: *const c_void, module: *mut c_void, flags: u32) -> i32;
    }

    fn silence() {
        // SAFETY: no sound at all is allowed and stops the current one.
        unsafe { PlaySoundW(null_mut(), null_mut(), 0) };
    }

    /// Plays whatever is asked for until the other side hangs up. A new sound
    /// ends the one before.
    pub fn run(requests: &Receiver<Request>, recordings: &[Vec<f32>; Sound::ALL.len()]) {
        // Windows reads from here while it plays.
        let mut playing = Vec::new();
        while let Ok(first) = requests.recv() {
            // If several are waiting, only the latest will be heard.
            let (sound, gain) = requests.try_iter().last().unwrap_or(first);
            silence();
            playing = wav(&recordings[sound.index()], gain);
            // SAFETY: a complete file in memory, which stays there until the
            // sound has been stopped.
            unsafe {
                PlaySoundW(
                    playing.as_ptr().cast(),
                    null_mut(),
                    SND_ASYNC | SND_NODEFAULT | SND_MEMORY,
                )
            };
        }
        silence();
        drop(playing);
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod platform {
    use crate::sound::{Request, Sound};
    use std::sync::mpsc::Receiver;

    pub fn run(requests: &Receiver<Request>, _recordings: &[Vec<f32>; Sound::ALL.len()]) {
        while requests.recv().is_ok() {}
    }
}

/// Puts samples, after a moment of silence, into the form of a WAV file with a single channel.
#[cfg(any(windows, test))]
pub fn wav(samples: &[f32], gain: f32) -> Vec<u8> {
    use crate::sound::synth::RATE;
    let size = (SILENCE + samples.len()) as u32 * 2;
    let mut file = Vec::with_capacity(44 + size as usize);
    file.extend(b"RIFF");
    file.extend((36 + size).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    // Plain samples, one channel.
    file.extend(1u16.to_le_bytes());
    file.extend(1u16.to_le_bytes());
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 2).to_le_bytes());
    file.extend(2u16.to_le_bytes());
    file.extend(16u16.to_le_bytes());
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    file.resize(file.len() + SILENCE * 2, 0);
    for sample in samples {
        let value = (sample * gain).clamp(-1.0, 1.0) * f32::from(i16::MAX);
        file.extend((value as i16).to_le_bytes());
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_file_has_the_right_shape() {
        let file = wav(&[0.0, 1.0, -1.0, 9.0], 0.5);
        assert_eq!(file.len(), 44 + SILENCE * 2 + 8);
        assert_eq!(&file[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(file[4..8].try_into().unwrap()) as usize, file.len() - 8);
        assert_eq!(&file[36..40], b"data");
        let samples: Vec<i16> =
            file[44..].chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        assert!(samples[..SILENCE].iter().all(|s| *s == 0));
        assert_eq!(samples[SILENCE..], [0, 16383, -16383, 32767]);
    }
}
