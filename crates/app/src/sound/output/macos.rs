//! On a Mac, a queue takes the samples and plays them (Audio Queue Services).

use super::{CHANNELS, RATE};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// Samples that fit into the buffer, one second.
const ROOM: usize = RATE as usize * CHANNELS;
/// If the queue has not played them after this time, it never will.
const LONGEST: Duration = Duration::from_secs(4);

type Queue = *mut c_void;

/// `AudioStreamBasicDescription`.
#[repr(C)]
struct Format {
    rate: f64,
    kind: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}

/// The beginning of `AudioQueueBuffer`. The rest is not needed.
#[repr(C)]
struct Buffer {
    capacity: u32,
    data: *mut c_void,
    size: u32,
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioQueueNewOutput(
        format: *const Format,
        played: extern "C" fn(*mut c_void, Queue, *mut Buffer),
        context: *mut c_void,
        run_loop: *mut c_void,
        run_loop_mode: *const c_void,
        flags: u32,
        queue: *mut Queue,
    ) -> i32;
    fn AudioQueueAllocateBuffer(queue: Queue, size: u32, buffer: *mut *mut Buffer) -> i32;
    fn AudioQueueEnqueueBuffer(
        queue: Queue,
        buffer: *mut Buffer,
        packets: u32,
        descriptions: *const c_void,
    ) -> i32;
    fn AudioQueueStart(queue: Queue, time: *const c_void) -> i32;
    fn AudioQueueDispose(queue: Queue, at_once: u8) -> i32;
}

/// A queue and its only buffer.
pub struct Device {
    queue: Queue,
    buffer: *mut Buffer,
    /// The queue reports here when it has played the buffer.
    reports: Receiver<()>,
    /// The other end. In a box, because the queue remembers where it is.
    sender: Box<Sender<()>>,
}

impl Device {
    pub fn open() -> Option<Device> {
        let frame = 2 * CHANNELS as u32;
        let format = Format {
            rate: f64::from(RATE),
            kind: u32::from_be_bytes(*b"lpcm"),
            // Whole numbers with a sign, without gaps.
            flags: 0x4 | 0x8,
            bytes_per_packet: frame,
            frames_per_packet: 1,
            bytes_per_frame: frame,
            channels: CHANNELS as u32,
            bits: 16,
            reserved: 0,
        };
        let (sender, reports) = channel();
        let sender = Box::new(sender);
        let mut device = Device { queue: null_mut(), buffer: null_mut(), reports, sender };
        let context = (&raw const *device.sender).cast_mut().cast();
        // SAFETY: the system fills in the queue and then the buffer. `played` gets what it
        // expects, and it stays there for as long as there is the queue.
        let ready = unsafe {
            let queue = &mut device.queue;
            AudioQueueNewOutput(&format, played, context, null_mut(), null(), 0, queue) == 0
                && AudioQueueAllocateBuffer(*queue, 2 * ROOM as u32, &mut device.buffer) == 0
        };
        ready.then_some(device)
    }

    /// Plays samples to the end. Returns `false` if the device is gone.
    pub fn play(&self, samples: &[i16]) -> bool {
        samples.chunks(ROOM).all(|part| {
            // SAFETY: the samples fit into the buffer. It belongs to us until it is handed over,
            // and again when the queue has reported.
            let started = unsafe {
                let buffer = &mut *self.buffer;
                buffer.data.cast::<i16>().copy_from_nonoverlapping(part.as_ptr(), part.len());
                buffer.size = size_of_val(part) as u32;
                AudioQueueEnqueueBuffer(self.queue, self.buffer, 0, null()) == 0
                    && AudioQueueStart(self.queue, null()) == 0
            };
            started && self.reports.recv_timeout(LONGEST).is_ok()
        })
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        if !self.queue.is_null() {
            // SAFETY: the queue exists and is not used afterwards. Its buffer goes with it.
            unsafe { AudioQueueDispose(self.queue, 1) };
        }
    }
}

/// The queue calls this on a thread of its own when it has played the buffer.
extern "C" fn played(context: *mut c_void, _: Queue, _: *mut Buffer) {
    // SAFETY: `Device::open` has passed the address of the sender on.
    let sender = unsafe { &*context.cast::<Sender<()>>() };
    // An error means that nobody is waiting any more.
    let _ = sender.send(());
}
