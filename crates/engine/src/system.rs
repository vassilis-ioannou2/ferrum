//! What the computer has to offer, and how not to get in everybody's way.

/// Memory of this computer in megabytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Memory {
    pub total: usize,
    /// What programs can still get without pushing others out to the disk.
    pub available: usize,
}

/// Looks up the memory. `None` if the system does not tell.
pub fn memory() -> Option<Memory> {
    platform::memory()
}

/// Lets other programs go first whenever they compete with the calling thread
/// for the processor.
pub fn give_way() {
    platform::give_way();
}

#[cfg(target_os = "linux")]
mod platform {
    use super::Memory;

    pub fn memory() -> Option<Memory> {
        parse(&std::fs::read_to_string("/proc/meminfo").ok()?)
    }

    /// Lines look like `MemAvailable:    2653184 kB`.
    pub fn parse(text: &str) -> Option<Memory> {
        let megabytes = |name: &str| {
            let line = text.lines().find_map(|line| line.strip_prefix(name))?;
            let kilobytes: usize = line.split_whitespace().next()?.parse().ok()?;
            Some(kilobytes / 1024)
        };
        Some(Memory { total: megabytes("MemTotal:")?, available: megabytes("MemAvailable:")? })
    }

    pub fn give_way() {
        // SAFETY: takes plain numbers. On Linux this affects only the calling
        // thread and those it starts later. If it fails, nothing is lost.
        unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
    }
}

#[cfg(windows)]
mod platform {
    use super::Memory;
    use std::ffi::c_void;

    /// `MEMORYSTATUSEX` of the Windows API.
    #[repr(C)]
    #[derive(Default)]
    struct MemoryStatus {
        length: u32,
        load: u32,
        total_physical: u64,
        available_physical: u64,
        total_page_file: u64,
        available_page_file: u64,
        total_virtual: u64,
        available_virtual: u64,
        available_extended_virtual: u64,
    }

    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
        fn GetCurrentThread() -> *mut c_void;
        fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
    }

    pub fn memory() -> Option<Memory> {
        let length = size_of::<MemoryStatus>() as u32;
        let mut status = MemoryStatus { length, ..Default::default() };
        // SAFETY: the structure has the layout and the length the system expects.
        let found = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
        let megabytes = |bytes: u64| (bytes >> 20) as usize;
        found.then(|| Memory {
            total: megabytes(status.total_physical),
            available: megabytes(status.available_physical),
        })
    }

    pub fn give_way() {
        // SAFETY: the handle always stands for the calling thread. If it fails,
        // nothing is lost.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::Memory;
    use std::ptr::null_mut;

    unsafe extern "C" {
        /// Stands for this computer.
        fn mach_host_self() -> libc::mach_port_t;
    }

    pub fn memory() -> Option<Memory> {
        let mut total = 0u64;
        let mut size = size_of_val(&total);
        // SAFETY: the system writes a number of this size.
        let known = unsafe {
            let total = (&raw mut total).cast();
            libc::sysctlbyname(c"hw.memsize".as_ptr(), total, &mut size, null_mut(), 0)
        } == 0;
        // SAFETY: it consists of numbers, which may be zero.
        let mut pages: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
        let mut size = libc::HOST_VM_INFO64_COUNT;
        // SAFETY: the system fills in a structure of this kind and size.
        let counted = unsafe {
            let pages = (&raw mut pages).cast();
            libc::host_statistics64(mach_host_self(), libc::HOST_VM_INFO64, pages, &mut size)
        } == libc::KERN_SUCCESS;
        // SAFETY: only asks for a number.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
        // What programs have written, what the system needs, and what has been compressed.
        // Everything else can be read again from the disk.
        let written = pages.internal_page_count.saturating_sub(pages.purgeable_count);
        let used = [written, pages.wire_count, pages.compressor_page_count];
        let used = used.into_iter().map(u64::from).sum::<u64>() * page;
        let megabytes = |bytes: u64| (bytes >> 20) as usize;
        (known && counted).then(|| Memory {
            total: megabytes(total),
            available: megabytes(total.saturating_sub(used)),
        })
    }

    /// macOS does so by itself: what the user looks at or waits for always goes first.
    pub fn give_way() {}
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
mod platform {
    pub fn memory() -> Option<super::Memory> {
        None
    }

    pub fn give_way() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(any(target_os = "linux", windows, target_os = "macos"))]
    fn the_computer_has_memory() {
        let memory = memory().unwrap();
        assert!(memory.total > 100, "{memory:?}");
        assert!(memory.available > 0 && memory.available <= memory.total, "{memory:?}");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn odd_answers_are_no_problem() {
        let text = "MemTotal:        7453344 kB\nMemFree:  1 kB\nMemAvailable:    2716672 kB\n";
        let expected = Memory { total: 7278, available: 2653 };
        assert_eq!(platform::parse(text), Some(expected));
        assert_eq!(platform::parse("MemTotal: 7453344 kB"), None);
        assert_eq!(platform::parse("MemTotal: many\nMemAvailable: few"), None);
        assert_eq!(platform::parse(""), None);
    }
}
