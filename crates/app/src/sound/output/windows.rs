//! Windows has always been able to play a sound file from memory.

use super::wav;
use std::ffi::c_void;
use std::ptr::null_mut;

const SND_NODEFAULT: u32 = 0x2;
const SND_MEMORY: u32 = 0x4;

#[link(name = "winmm")]
unsafe extern "system" {
    fn PlaySoundW(sound: *const c_void, module: *mut c_void, flags: u32) -> i32;
}

pub struct Device;

impl Device {
    pub fn open() -> Option<Device> {
        Some(Device)
    }

    /// Plays samples to the end. Returns `false`, because Windows opens the real device for
    /// every sound and closes it again.
    pub fn play(&self, samples: &[i16]) -> bool {
        let file = wav(samples);
        // SAFETY: a complete file in memory. The function only returns when the sound is over.
        unsafe { PlaySoundW(file.as_ptr().cast(), null_mut(), SND_NODEFAULT | SND_MEMORY) };
        false
    }
}
