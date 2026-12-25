//! The transposition table shared by all search threads.
//!
//! Entries are ten bytes: a 64-bit word with the payload and a 16-bit key. The
//! two are written independently and without locks, so a reader may observe a
//! mix of two writes. To detect that, the stored key is mixed with a checksum
//! of the payload; a torn entry then simply fails to match.

use crate::score::{MATE_BOUND, NONE};
use ferrum_core::Move;
use std::alloc::{self, Layout};
use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU64, Ordering::Relaxed};

/// How a stored score relates to the true value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Bound {
    None = 0,
    /// The true value is at most the score.
    Upper = 1,
    /// The true value is at least the score.
    Lower = 2,
    Exact = 3,
}

impl Bound {
    #[inline(always)]
    fn from_bits(bits: u8) -> Bound {
        match bits & 3 {
            1 => Bound::Upper,
            2 => Bound::Lower,
            3 => Bound::Exact,
            _ => Bound::None,
        }
    }

    /// Is this bound good enough to prove `score >= x` (lower) here?
    #[inline(always)]
    pub fn is_lower(self) -> bool {
        self as u8 & 2 != 0
    }

    #[inline(always)]
    pub fn is_upper(self) -> bool {
        self as u8 & 1 != 0
    }
}

/// A decoded table entry.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub mv: Move,
    /// Search result, or [`NONE`].
    pub score: i32,
    /// Static evaluation, or [`NONE`].
    pub eval: i32,
    pub depth: i32,
    pub bound: Bound,
    /// The position was once part of a principal variation.
    pub was_pv: bool,
}

const SLOTS: usize = 3;

#[repr(C, align(32))]
struct Cluster {
    data: [AtomicU64; SLOTS],
    keys: [AtomicU16; SLOTS],
    _unused: u16,
}

const GENERATIONS: u8 = 32;

/// Simply folding the bits together would be too weak: score and evaluation are
/// usually similar and would cancel each other out.
#[inline(always)]
fn checksum(data: u64) -> u16 {
    (data.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 48) as u16
}

#[inline(always)]
fn pack(entry: &Entry, generation: u8) -> u64 {
    entry.mv.to_bits() as u64
        | (entry.score as i16 as u16 as u64) << 16
        | (entry.eval as i16 as u16 as u64) << 32
        | (entry.depth.clamp(0, 255) as u64) << 48
        | (entry.bound as u64 | (entry.was_pv as u64) << 2 | (generation as u64) << 3) << 56
}

#[inline(always)]
fn unpack(data: u64) -> Entry {
    let flags = (data >> 56) as u8;
    Entry {
        mv: Move::from_bits(data as u16),
        score: (data >> 16) as i16 as i32,
        eval: (data >> 32) as i16 as i32,
        depth: (data >> 48 & 255) as i32,
        bound: Bound::from_bits(flags),
        was_pv: flags & 4 != 0,
    }
}

/// Mate scores are stored relative to the position rather than the root.
#[inline(always)]
pub fn score_to_table(score: i32, ply: usize) -> i32 {
    if score == NONE {
        NONE
    } else if score >= MATE_BOUND {
        score + ply as i32
    } else if score <= -MATE_BOUND {
        score - ply as i32
    } else {
        score
    }
}

#[inline(always)]
pub fn score_from_table(score: i32, ply: usize) -> i32 {
    if score == NONE {
        NONE
    } else if score >= MATE_BOUND {
        score - ply as i32
    } else if score <= -MATE_BOUND {
        score + ply as i32
    } else {
        score
    }
}

/// Size of the large pages that x86 processors support.
const HUGE_PAGE: usize = 2 << 20;

pub struct Table {
    /// The memory as it was allocated.
    memory: *mut u8,
    /// The first aligned address in it.
    clusters: *mut Cluster,
    count: usize,
    generation: AtomicU8,
}

// SAFETY: the clusters consist of atomics only, and the allocation is owned by
// the table and freed exactly once in `drop`.
unsafe impl Send for Table {}
// SAFETY: as above; all shared access goes through atomics.
unsafe impl Sync for Table {}

impl Table {
    /// Allocates a table of about `megabytes`. When that much memory is not
    /// available, successively smaller tables are tried.
    pub fn new(megabytes: usize) -> Table {
        let mut count = (megabytes.max(1) << 20) / size_of::<Cluster>();
        loop {
            let layout = Self::layout(count);
            // SAFETY: the layout is not zero-sized.
            let memory = unsafe { alloc::alloc_zeroed(layout) };
            if !memory.is_null() {
                // SAFETY: the layout has room for the clusters behind the
                // first aligned address. All-zero bytes are valid for atomics.
                let start = unsafe { memory.add(memory.align_offset(HUGE_PAGE)) };
                use_huge_pages(start, count * size_of::<Cluster>());
                let clusters = start.cast();
                return Table { memory, clusters, count, generation: AtomicU8::new(0) };
            }
            if count <= 1024 {
                alloc::handle_alloc_error(layout);
            }
            count /= 2;
        }
    }

    /// Asks for a little more than needed to find a well aligned start in it.
    /// Requesting the alignment itself would make the allocator write zeros to
    /// all of the memory, which the system has already done.
    fn layout(count: usize) -> Layout {
        Layout::from_size_align(count * size_of::<Cluster>() + HUGE_PAGE, 16)
            .expect("the hash size is bounded")
    }

    pub fn megabytes(&self) -> usize {
        (self.count * size_of::<Cluster>()) >> 20
    }

    #[inline(always)]
    fn cluster(&self, hash: u64) -> &Cluster {
        // Maps the hash uniformly onto 0..count without a division.
        let index = ((hash as u128 * self.count as u128) >> 64) as usize;
        // SAFETY: index < count, and the clusters live as long as `self`.
        unsafe { &*self.clusters.add(index) }
    }

    /// Loads the cache line for a position that is about to be visited.
    #[inline(always)]
    pub fn prefetch(&self, hash: u64) {
        #[cfg(target_arch = "x86_64")]
        // SAFETY: prefetching has no architectural effect; the address is valid.
        unsafe {
            use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
            _mm_prefetch::<_MM_HINT_T0>(std::ptr::from_ref(self.cluster(hash)).cast());
        }
        #[cfg(target_arch = "aarch64")]
        // SAFETY: as above.
        unsafe {
            std::arch::asm!(
                "prfm pldl1keep, [{}]",
                in(reg) self.cluster(hash),
                options(nostack, preserves_flags, readonly)
            );
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        let _ = hash;
    }

    /// Marks all existing entries as belonging to an older search.
    pub fn next_generation(&self) {
        let next = (self.generation.load(Relaxed) + 1) % GENERATIONS;
        self.generation.store(next, Relaxed);
    }

    #[inline]
    pub fn probe(&self, hash: u64) -> Option<Entry> {
        let cluster = self.cluster(hash);
        for i in 0..SLOTS {
            let data = cluster.data[i].load(Relaxed);
            if cluster.keys[i].load(Relaxed) ^ checksum(data) == hash as u16 && data != 0 {
                return Some(unpack(data));
            }
        }
        None
    }

    #[inline]
    pub fn store(&self, hash: u64, mut entry: Entry) {
        let cluster = self.cluster(hash);
        let generation = self.generation.load(Relaxed);
        let mut victim = 0;
        let mut lowest = i32::MAX;
        for i in 0..SLOTS {
            let data = cluster.data[i].load(Relaxed);
            let old = unpack(data);
            let age = (generation + GENERATIONS - (data >> 59) as u8) % GENERATIONS;
            if data == 0 || cluster.keys[i].load(Relaxed) ^ checksum(data) == hash as u16 {
                if data != 0 {
                    if entry.mv.is_none() {
                        entry.mv = old.mv;
                    }
                    // Keep clearly deeper information about the same position.
                    let keep = entry.bound != Bound::Exact
                        && age == 0
                        && entry.depth + 4 + 2 * i32::from(entry.was_pv) <= old.depth;
                    if keep {
                        return;
                    }
                }
                victim = i;
                break;
            }
            let worth = old.depth - 8 * i32::from(age);
            if worth < lowest {
                lowest = worth;
                victim = i;
            }
        }
        let data = pack(&entry, generation);
        cluster.data[victim].store(data, Relaxed);
        cluster.keys[victim].store(hash as u16 ^ checksum(data), Relaxed);
    }

    /// How full the table is with entries of the current search, in permille.
    pub fn permille_full(&self) -> usize {
        let generation = self.generation.load(Relaxed);
        let sample = self.count.min(1000);
        let mut used = 0;
        for i in 0..sample {
            // SAFETY: i < count.
            let cluster = unsafe { &*self.clusters.add(i) };
            for slot in &cluster.data {
                let data = slot.load(Relaxed);
                used += usize::from(data != 0 && (data >> 59) as u8 == generation);
            }
        }
        used * 1000 / (sample * SLOTS)
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        // SAFETY: allocated in `new` with the same layout.
        unsafe { alloc::dealloc(self.memory, Self::layout(self.count)) };
    }
}

/// Asks Linux to back the table with huge pages, which saves most TLB misses.
#[cfg(target_os = "linux")]
fn use_huge_pages(address: *mut u8, length: usize) {
    // SAFETY: the range is part of our own allocation and starts at a page.
    // The advice never changes its contents, and failure is harmless.
    unsafe { libc::madvise(address.cast(), length, libc::MADV_HUGEPAGE) };
    // Linux only does it for pages that are written before they are read.
    for offset in (0..length).step_by(HUGE_PAGE) {
        // SAFETY: the range is our own, and it is full of zeros anyway.
        unsafe { address.add(offset).write_volatile(0) };
    }
}

#[cfg(not(target_os = "linux"))]
fn use_huge_pages(_address: *mut u8, _length: usize) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::score::{mate_in, mated_in};
    use ferrum_core::Square;

    fn entry(score: i32, depth: i32, bound: Bound) -> Entry {
        let mv = Move::quiet(Square::E1, Square::G1);
        Entry { mv, score, eval: -77, depth, bound, was_pv: true }
    }

    #[test]
    fn entries_round_trip() {
        assert_eq!(size_of::<Cluster>(), 32);
        let table = Table::new(1);
        assert_eq!(table.megabytes(), 1);
        assert!(table.probe(0x1234_5678_9ABC_DEF0).is_none());
        for score in [0, 345, -31_999, 31_990, NONE] {
            let hash = 0x1234_5678_9ABC_DEF0 ^ (score as u64) << 20;
            table.store(hash, entry(score, 37, Bound::Exact));
            let e = table.probe(hash).unwrap();
            assert_eq!((e.score, e.eval, e.depth), (score, -77, 37));
            assert_eq!((e.bound, e.was_pv), (Bound::Exact, true));
            assert_eq!(e.mv, Move::quiet(Square::E1, Square::G1));
        }
    }

    #[test]
    fn deeper_results_survive_until_the_next_search() {
        let table = Table::new(1);
        let hash = 99;
        table.store(hash, entry(10, 20, Bound::Lower));
        table.store(hash, entry(20, 5, Bound::Lower));
        assert_eq!(table.probe(hash).unwrap().score, 10);
        table.store(hash, entry(30, 5, Bound::Exact));
        assert_eq!(table.probe(hash).unwrap().score, 30);
        table.store(hash, entry(40, 20, Bound::Lower));
        table.next_generation();
        table.store(hash, entry(50, 5, Bound::Lower));
        assert_eq!(table.probe(hash).unwrap().score, 50);
    }

    #[test]
    fn a_missing_move_does_not_erase_a_known_one() {
        let table = Table::new(1);
        table.store(7, entry(10, 5, Bound::Lower));
        table.store(7, Entry { mv: Move::NONE, ..entry(12, 9, Bound::Upper) });
        assert_eq!(table.probe(7).unwrap().mv, Move::quiet(Square::E1, Square::G1));
    }

    #[test]
    fn mate_scores_are_relative_to_the_position() {
        // Mate at ply 9 found from a node at ply 4 is five plies away, whatever
        // the distance of that node from the root next time.
        let stored = score_to_table(mate_in(9), 4);
        assert_eq!(score_from_table(stored, 4), mate_in(9));
        assert_eq!(score_from_table(stored, 6), mate_in(11));
        assert_eq!(score_from_table(score_to_table(mated_in(9), 4), 2), mated_in(7));
        assert_eq!(score_to_table(123, 50), 123);
    }

    /// A half-written entry consists of the payload of one position and the key
    /// of another. It looks valid if both payloads have the same checksum,
    /// which must be no more than a coincidence, even though the payloads in a
    /// search are all alike: scores are close to the evaluation, for example.
    #[test]
    fn similar_entries_have_different_checksums() {
        let mut sums = Vec::new();
        for score in -60..60 {
            for depth in [0, 1, 8] {
                let mut entry = entry(score, depth, Bound::Upper);
                entry.eval = -score;
                sums.push(checksum(pack(&entry, 3)));
                entry.bound = Bound::Lower;
                for difference in [-7, -1, 0, 1, 12] {
                    entry.eval = score + difference;
                    sums.push(checksum(pack(&entry, 3)));
                }
            }
        }
        sums.sort_unstable();
        let equal = sums.windows(2).filter(|w| w[0] == w[1]).count();
        let pairs = sums.len() * (sums.len() - 1) / 2;
        let by_chance = pairs / (1 << 16);
        assert!(equal <= 2 * by_chance, "{equal} collisions, {by_chance} expected");
    }

    /// Whether threads disturb each other depends on the timing, so this only
    /// catches gross mistakes.
    #[test]
    fn concurrent_use_hardly_ever_mixes_entries() {
        let table = Table::new(1);
        let count = |t: u64| {
            let (mut found, mut mixed) = (0u64, 0u64);
            for i in 0..200_000u64 {
                // Few distinct clusters, so threads collide all the time.
                let hash = (((i * 7 + t) % 64) << 58) | ((i * 31 + t) % 97);
                let tag = (hash % 97) as i32;
                if let Some(e) = table.probe(hash) {
                    found += 1;
                    mixed += u64::from(e.score != tag || e.eval != -tag);
                }
                let (mv, bound) = (Move::NONE, Bound::Exact);
                table.store(
                    hash,
                    Entry { mv, score: tag, eval: -tag, depth: 9, bound, was_pv: false },
                );
            }
            (found, mixed)
        };
        let results = std::thread::scope(|scope| {
            let count = &count;
            let threads: Vec<_> = (0..4).map(|t| scope.spawn(move || count(t))).collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect::<Vec<_>>()
        });
        let found: u64 = results.iter().map(|r| r.0).sum();
        let mixed: u64 = results.iter().map(|r| r.1).sum();
        assert!(found > 5_000, "the test is pointless without hits: {found}");
        assert!(mixed * 100 < found, "{mixed} of {found} entries were mixed up");
    }
}
