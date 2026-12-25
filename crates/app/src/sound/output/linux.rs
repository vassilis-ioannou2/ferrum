//! On Linux, every desktop has the ALSA library. It is only looked for when the application is
//! already running, so Ferrum also starts without it.

use super::{CHANNELS, RATE};
use libloading::{Library, Symbol};
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::ptr::null_mut;
use std::sync::LazyLock;

/// How much the device takes in advance, in microseconds.
const LATENCY: c_uint = 40_000;

type Handle = *mut c_void;

/// The few functions of ALSA that are needed.
struct Alsa {
    open: unsafe extern "C" fn(*mut Handle, *const c_char, c_int, c_int) -> c_int,
    set_params: unsafe extern "C" fn(Handle, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int,
    write: unsafe extern "C" fn(Handle, *const c_void, c_ulong) -> c_long,
    recover: unsafe extern "C" fn(Handle, c_int, c_int) -> c_int,
    drain: unsafe extern "C" fn(Handle) -> c_int,
    prepare: unsafe extern "C" fn(Handle) -> c_int,
    close: unsafe extern "C" fn(Handle) -> c_int,
    /// Keeps the functions where they are.
    _library: Library,
}

static ALSA: LazyLock<Option<Alsa>> = LazyLock::new(Alsa::load);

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
pub struct Device {
    alsa: &'static Alsa,
    handle: Handle,
}

impl Device {
    pub fn open() -> Option<Device> {
        // For tests, which should not make any noise.
        let name = std::env::var("FERRUM_SOUND_DEVICE").unwrap_or_else(|_| "default".into());
        Device::with_name(&CString::new(name).ok()?)
    }

    fn with_name(name: &CStr) -> Option<Device> {
        const PLAYBACK: c_int = 0;
        const SIGNED_16_BIT_LITTLE_ENDIAN: c_int = 2;
        const INTERLEAVED: c_int = 3;
        let alsa = ALSA.as_ref()?;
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

    /// Plays samples to the end. Returns `false` if the device is gone.
    pub fn play(&self, samples: &[i16]) -> bool {
        let mut rest = samples;
        while !rest.is_empty() {
            let frames = (rest.len() / CHANNELS) as c_ulong;
            // SAFETY: the pointer and the number of frames describe `rest`.
            let done = unsafe { (self.alsa.write)(self.handle, rest.as_ptr().cast(), frames) };
            if done > 0 {
                rest = &rest[(done as usize * CHANNELS).min(rest.len())..];
            // SAFETY: the handle is open.
            } else if done == 0 || unsafe { (self.alsa.recover)(self.handle, done as c_int, 1) } < 0
            {
                return false;
            }
        }
        // It has everything now. When it has played that, it gets ready for more.
        // SAFETY: the handle is open.
        unsafe { (self.alsa.drain)(self.handle) >= 0 && (self.alsa.prepare)(self.handle) >= 0 }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: the handle is open and not used afterwards.
        unsafe { (self.alsa.close)(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_device_nothing_happens() {
        assert!(Device::with_name(c"no such device").is_none());
        // This one swallows everything.
        if let Some(device) = Device::with_name(c"null") {
            assert!(device.play(&[0; 1000]));
            assert!(device.play(&[0; 1000]));
        }
    }
}
