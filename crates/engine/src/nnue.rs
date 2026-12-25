//! The evaluation network and its efficient execution.
//!
//! The network sees the board twice: once from the side to move and once from
//! the opponent. Each view is a sparse vector (which piece stands where) that
//! is turned into [`HIDDEN`] numbers by the first layer. A move changes only a
//! few inputs, so these numbers are not recomputed but updated.
//!
//! What follows is small and depends on the number of pieces on the board. The
//! numbers of each view are multiplied in pairs, which allows the network to
//! recognise that two things are there at the same time. Two layers of a few
//! neurons combine the products into one score.
//!
//! The first two layers are integer arithmetic. The weights are limited during
//! training, and a test proves for the actual network that nothing can overflow,
//! not even with 64 pieces on the board. The rest is floating point, always
//! calculated in the same order, so that the result is the same everywhere.

use crate::score::{EVAL_LIMIT, MAX_PLY};
use ferrum_core::{Bitboard, Color, Move, Piece, PieceType, Position, Square};

/// Size of the first layer per view.
pub const HIDDEN: usize = 256;
/// What is left of them per view when they have been multiplied in pairs.
pub const PRODUCTS: usize = HIDDEN / 2;
/// Sizes of the small layers.
pub const SECOND: usize = 16;
pub const THIRD: usize = 32;
/// Sets of weights for the small layers.
pub const OUTPUT_BUCKETS: usize = 8;
/// Different sets of input weights depending on where the own king is.
pub const KING_BUCKETS: usize = 4;
pub const INPUTS: usize = KING_BUCKETS * 768;

/// One unit of the first layer's weights, and of the second layer's.
pub const FEATURE_UNIT: i32 = 255;
pub const SECOND_UNIT: i32 = 64;
/// The product of two numbers of the first layer is divided by two to this power, so that
/// it fits into seven bits.
const PRODUCT_SHIFT: i32 = 9;
/// What is left of the product of one unit with another.
pub const PRODUCT_UNIT: i32 = 127;
/// Centipawns per unit of the network's output. The output is trained so that
/// its logistic function is the expected score of the game.
pub const SCALE: i32 = 160;
/// Largest absolute value of any weight of the first two layers after division by its unit.
pub const WEIGHT_LIMIT: f32 = 1.98;

/// King bucket per square, first rank at the top. The king is always on the
/// files a to d: castled, still in the centre, on the second rank or further up.
#[rustfmt::skip]
const KING_BUCKET: [u8; 64] = [
    0, 0, 1, 1, 0, 0, 0, 0,
    2, 2, 2, 2, 0, 0, 0, 0,
    3, 3, 3, 3, 0, 0, 0, 0,
    3, 3, 3, 3, 0, 0, 0, 0,
    3, 3, 3, 3, 0, 0, 0, 0,
    3, 3, 3, 3, 0, 0, 0, 0,
    3, 3, 3, 3, 0, 0, 0, 0,
    3, 3, 3, 3, 0, 0, 0, 0,
];

/// How one side's pieces map to inputs: the view is flipped vertically for
/// Black, and horizontally so that the own king is always on the files a to d.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct View {
    color: Color,
    /// XORed to square numbers.
    flip: u8,
    offset: u16,
}

impl View {
    #[inline(always)]
    pub fn new(color: Color, king: Square) -> View {
        let vertical = if color == Color::Black { 56 } else { 0 };
        let horizontal = if king.file() >= 4 { 7 } else { 0 };
        let flip = vertical ^ horizontal;
        let bucket = KING_BUCKET[king.idx() ^ flip as usize];
        View { color, flip, offset: bucket as u16 * 768 }
    }

    /// The input that stands for `piece` on `sq`.
    #[inline(always)]
    pub fn input(self, piece: Piece, sq: Square) -> usize {
        let foreign = usize::from(piece.color() != self.color);
        let square = sq.idx() ^ self.flip as usize;
        self.offset as usize + foreign * 384 + piece.kind().idx() * 64 + square
    }
}

/// Which of the small layers to use with this many pieces on the board.
#[inline(always)]
pub fn output_bucket(pieces: usize) -> usize {
    (pieces.saturating_sub(1) / 4).min(OUTPUT_BUCKETS - 1)
}

/// The weights exactly as they are stored in the network file.
#[repr(C, align(64))]
pub struct Network {
    pub inputs: [[i16; HIDDEN]; INPUTS],
    pub input_bias: [i16; HIDDEN],
    pub heads: [Head; OUTPUT_BUCKETS],
}

/// Everything after the first layer.
#[repr(C, align(64))]
pub struct Head {
    /// By product, always four together, and neuron. The products of the side to move
    /// come first.
    pub second: [[[i8; 4]; SECOND]; PRODUCTS / 2],
    pub second_bias: [i32; SECOND],
    /// The third layer gets the numbers of the second one, and then their squares.
    pub third: [[f32; THIRD]; 2 * SECOND],
    pub third_bias: [f32; THIRD],
    pub output: [f32; THIRD],
    pub output_bias: f32,
}

pub const NETWORK_BYTES: usize = size_of::<Network>();

/// The network that is part of the program.
static NETWORK: Network = {
    assert!(cfg!(target_endian = "little"), "the network file is little-endian");
    // SAFETY: `Network` consists of numbers for which every combination of bits is
    // valid; the compiler checks that the sizes agree.
    unsafe {
        std::mem::transmute::<[u8; NETWORK_BYTES], Network>(*include_bytes!("../ferrum.nnue"))
    }
};

#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Accumulator([i16; HIDDEN]);

/// Inputs switched on and off by a move, as pieces on squares.
#[derive(Clone, Copy, Default)]
struct Changes {
    added: [Option<(Piece, Square)>; 2],
    removed: [Option<(Piece, Square)>; 2],
}

impl Changes {
    fn of(pos: &Position, mv: Move, next: &Position) -> Changes {
        let (from, to) = (mv.from(), mv.to());
        let mut changes = Changes::default();
        changes.removed[0] = pos.piece_at(from).map(|p| (p, from));
        changes.added[0] = next.piece_at(to).map(|p| (p, to));
        if mv.is_castle() {
            let rook = Piece::new(pos.turn(), PieceType::Rook);
            let (rook_from, rook_to) = if to.file() == 6 { (7, 5) } else { (0, 3) };
            changes.removed[1] = Some((rook, Square::at(rook_from, to.rank())));
            changes.added[1] = Some((rook, Square::at(rook_to, to.rank())));
        } else if mv.is_en_passant() {
            let victim = Square::at(to.file(), from.rank());
            changes.removed[1] = pos.piece_at(victim).map(|p| (p, victim));
        } else if mv.is_capture() {
            changes.removed[1] = pos.piece_at(to).map(|p| (p, to));
        }
        changes
    }
}

/// The state for one position on the search path. The two views are computed
/// only when a position is actually evaluated.
struct Level {
    views: [Accumulator; 2],
    ready: [bool; 2],
    kings: [Square; 2],
    changes: Changes,
}

/// A remembered first layer together with the pieces it stands for. Computing
/// a view from scratch then only takes the difference to the last time.
struct Remembered {
    values: Accumulator,
    pieces: [Bitboard; 12],
}

pub struct Evaluator {
    levels: Box<[Level]>,
    top: usize,
    /// By colour and by which half of the board and bucket the king is in.
    remembered: Box<[[Remembered; 2 * KING_BUCKETS]; 2]>,
    network: &'static Network,
    #[cfg(target_arch = "x86_64")]
    avx2: bool,
}

impl Default for Evaluator {
    fn default() -> Evaluator {
        Self::new()
    }
}

impl Evaluator {
    pub fn new() -> Evaluator {
        Self::with_network(&NETWORK)
    }

    fn with_network(network: &'static Network) -> Evaluator {
        let empty = || Remembered {
            values: Accumulator(network.input_bias),
            pieces: [Bitboard::EMPTY; 12],
        };
        let levels = (0..MAX_PLY + 3)
            .map(|_| Level {
                views: [Accumulator([0; HIDDEN]); 2],
                ready: [false; 2],
                kings: [Square::A1; 2],
                changes: Changes::default(),
            })
            .collect();
        Evaluator {
            levels,
            top: 0,
            remembered: Box::new(std::array::from_fn(|_| std::array::from_fn(|_| empty()))),
            network,
            #[cfg(target_arch = "x86_64")]
            avx2: std::arch::is_x86_feature_detected!("avx2"),
        }
    }

    /// Memory used in bytes, without the weights that all evaluators share.
    pub fn memory(&self) -> usize {
        size_of_val(&*self.levels) + size_of_val(&*self.remembered)
    }

    /// Starts over from a new root position.
    pub fn reset(&mut self, pos: &Position) {
        self.top = 0;
        let level = &mut self.levels[0];
        level.ready = [false; 2];
        level.kings = [pos.king(Color::White), pos.king(Color::Black)];
        level.changes = Changes::default();
    }

    #[inline]
    pub fn push(&mut self, pos: &Position, mv: Move, next: &Position) {
        self.top += 1;
        let level = &mut self.levels[self.top];
        level.ready = [false; 2];
        level.kings = [next.king(Color::White), next.king(Color::Black)];
        level.changes = Changes::of(pos, mv, next);
    }

    #[inline]
    pub fn push_null(&mut self) {
        let kings = self.levels[self.top].kings;
        self.top += 1;
        let level = &mut self.levels[self.top];
        level.ready = [false; 2];
        level.kings = kings;
        level.changes = Changes::default();
    }

    #[inline(always)]
    pub fn pop(&mut self) {
        self.top -= 1;
    }

    /// Score from the point of view of the side to move. `pos` has to be the
    /// position reached by the moves pushed so far.
    pub fn evaluate(&mut self, pos: &Position) -> i32 {
        self.prepare(pos, Color::White);
        self.prepare(pos, Color::Black);
        let us = pos.turn();
        let level = &self.levels[self.top];
        let head = &self.network.heads[output_bucket(pos.occupied().count() as usize)];
        let output = self.output(&level.views[us.idx()], &level.views[(!us).idx()], head);
        ((output * SCALE as f32) as i32).clamp(-EVAL_LIMIT, EVAL_LIMIT)
    }

    /// Makes sure that one view of the current position is up to date.
    fn prepare(&mut self, pos: &Position, color: Color) {
        let c = color.idx();
        let view = View::new(color, self.levels[self.top].kings[c]);
        // Look for the last position that has been computed. If the king
        // changed its bucket since then, all inputs are different.
        let mut from = self.top;
        while !self.levels[from].ready[c] {
            if from == 0 || View::new(color, self.levels[from - 1].kings[c]) != view {
                self.rebuild(pos, color, view);
                return;
            }
            from -= 1;
        }
        for i in from + 1..=self.top {
            let (done, todo) = self.levels.split_at_mut(i);
            let level = &mut todo[0];
            self.network.update(
                &done[i - 1].views[c],
                &mut level.views[c],
                view,
                &level.changes,
                #[cfg(target_arch = "x86_64")]
                self.avx2,
            );
            level.ready[c] = true;
        }
    }

    fn rebuild(&mut self, pos: &Position, color: Color, view: View) {
        let half = usize::from(view.flip & 7 != 0);
        let slot = half * KING_BUCKETS + view.offset as usize / 768;
        let memory = &mut self.remembered[color.idx()][slot];
        for piece in Piece::ALL {
            let now = pos.pieces(piece.color(), piece.kind());
            let before = memory.pieces[piece.idx()];
            memory.pieces[piece.idx()] = now;
            for sq in now & !before {
                let row = &self.network.inputs[view.input(piece, sq)];
                for (value, weight) in memory.values.0.iter_mut().zip(row) {
                    *value = value.wrapping_add(*weight);
                }
            }
            for sq in before & !now {
                let row = &self.network.inputs[view.input(piece, sq)];
                for (value, weight) in memory.values.0.iter_mut().zip(row) {
                    *value = value.wrapping_sub(*weight);
                }
            }
        }
        let level = &mut self.levels[self.top];
        level.views[color.idx()] = memory.values;
        level.ready[color.idx()] = true;
    }

    /// Everything after the first layer.
    #[inline(always)]
    fn output(&self, mine: &Accumulator, theirs: &Accumulator, head: &Head) -> f32 {
        #[cfg(target_arch = "x86_64")]
        if self.avx2 {
            // SAFETY: AVX2 has been detected.
            return unsafe { x86::output_avx2(mine, theirs, head) };
        }
        #[cfg(target_arch = "aarch64")]
        if std::arch::is_aarch64_feature_detected!("dotprod") {
            // SAFETY: the instructions have been detected.
            return unsafe { arm::output_neon(mine, theirs, head) };
        }
        output_portable(mine, theirs, head)
    }
}

impl Network {
    #[inline(always)]
    fn update(
        &self,
        before: &Accumulator,
        after: &mut Accumulator,
        view: View,
        changes: &Changes,
        #[cfg(target_arch = "x86_64")] avx2: bool,
    ) {
        let row = |(piece, sq): (Piece, Square)| &self.inputs[view.input(piece, sq)];
        #[cfg(target_arch = "x86_64")]
        if avx2 {
            // SAFETY: AVX2 has been detected.
            unsafe { x86::update_avx2(before, after, changes, row) };
            return;
        }
        update_portable(before, after, changes, row);
    }
}

/// Applies the changed inputs. Written so that the compiler can vectorise it.
#[inline(always)]
fn update_portable<'a>(
    before: &Accumulator,
    after: &mut Accumulator,
    changes: &Changes,
    row: impl Fn((Piece, Square)) -> &'a [i16; HIDDEN],
) {
    match (changes.added, changes.removed) {
        ([Some(a), None], [Some(r), None]) => {
            let (a, r) = (row(a), row(r));
            for i in 0..HIDDEN {
                after.0[i] = before.0[i].wrapping_add(a[i]).wrapping_sub(r[i]);
            }
        }
        ([Some(a), None], [Some(r), Some(q)]) => {
            let (a, r, q) = (row(a), row(r), row(q));
            for i in 0..HIDDEN {
                after.0[i] = before.0[i].wrapping_add(a[i]).wrapping_sub(r[i]).wrapping_sub(q[i]);
            }
        }
        ([Some(a), Some(b)], [Some(r), Some(q)]) => {
            let (a, b, r, q) = (row(a), row(b), row(r), row(q));
            for i in 0..HIDDEN {
                after.0[i] = before.0[i]
                    .wrapping_add(a[i])
                    .wrapping_add(b[i])
                    .wrapping_sub(r[i])
                    .wrapping_sub(q[i]);
            }
        }
        _ => *after = *before,
    }
}

/// What the second layer gets: the products of both views, the side to move first.
#[repr(C, align(64))]
struct Products([u8; 2 * PRODUCTS]);

/// For processors without the instructions used below.
fn output_portable(mine: &Accumulator, theirs: &Accumulator, head: &Head) -> f32 {
    let mut products = Products([0; 2 * PRODUCTS]);
    let (first, second) = products.0.split_at_mut(PRODUCTS);
    for (view, products) in [(mine, first), (theirs, second)] {
        let (left, right) = view.0.split_at(PRODUCTS);
        for ((product, a), b) in products.iter_mut().zip(left).zip(right) {
            let [a, b] = [a, b].map(|x| i32::from(*x).clamp(0, FEATURE_UNIT));
            *product = ((a * b + (1 << (PRODUCT_SHIFT - 1))) >> PRODUCT_SHIFT) as u8;
        }
    }
    let mut sums = head.second_bias;
    for (four, weights) in products.0.as_chunks::<4>().0.iter().zip(&head.second) {
        if *four != [0; 4] {
            for (sum, weights) in sums.iter_mut().zip(weights) {
                for (product, weight) in four.iter().zip(weights) {
                    *sum += i32::from(*product) * i32::from(*weight);
                }
            }
        }
    }
    finish(&sums, head)
}

/// The last two layers. `sums` is what the second one has added up.
#[inline(always)]
fn finish(sums: &[i32; SECOND], head: &Head) -> f32 {
    let mut third = head.third_bias;
    let (plain, squares) = head.third.split_at(SECOND);
    for ((sum, plain), squares) in sums.iter().zip(plain).zip(squares) {
        let x = *sum as f32 * (1.0 / (PRODUCT_UNIT * SECOND_UNIT) as f32);
        let (value, square) = (x.clamp(0.0, 1.0), (x * x).min(1.0));
        for i in 0..THIRD {
            third[i] += value * plain[i] + square * squares[i];
        }
    }
    let mut parts = [0.0; 8];
    for (third, weights) in third.as_chunks::<8>().0.iter().zip(head.output.as_chunks::<8>().0) {
        for i in 0..8 {
            let value = third[i].clamp(0.0, 1.0);
            parts[i] += value * value * weights[i];
        }
    }
    let first = sums[0] as f32 * (1.0 / (PRODUCT_UNIT * SECOND_UNIT) as f32);
    let [a, b, c, d, e, f, g, h] = parts;
    head.output_bias + first + (((a + b) + (c + d)) + ((e + f) + (g + h)))
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::{
        Accumulator, Changes, FEATURE_UNIT, HIDDEN, Head, PRODUCT_SHIFT, PRODUCTS, Products, SECOND,
    };
    use ferrum_core::{Piece, Square};
    use std::arch::x86_64::*;

    #[target_feature(enable = "avx2")]
    pub fn update_avx2<'a>(
        before: &Accumulator,
        after: &mut Accumulator,
        changes: &Changes,
        row: impl Fn((Piece, Square)) -> &'a [i16; HIDDEN],
    ) {
        super::update_portable(before, after, changes, row);
    }

    /// Like [`super::output_portable`].
    #[target_feature(enable = "avx2")]
    pub fn output_avx2(mine: &Accumulator, theirs: &Accumulator, head: &Head) -> f32 {
        let zero = _mm256_setzero_si256();
        let unit = _mm256_set1_epi16(FEATURE_UNIT as i16);
        let limited = |x: &[i16; 16]| {
            // SAFETY: the array is 32 bytes long; unaligned loads are used.
            let x = unsafe { _mm256_loadu_si256(x.as_ptr().cast()) };
            _mm256_min_epi16(_mm256_max_epi16(x, zero), unit)
        };
        // This instruction shifts by 15 and rounds.
        let multiply =
            |a, b| _mm256_mulhrs_epi16(_mm256_slli_epi16::<{ 15 - PRODUCT_SHIFT }>(a), b);

        let mut products = Products([0; 2 * PRODUCTS]);
        let (first, second) = products.0.split_at_mut(PRODUCTS);
        for (view, products) in [(mine, first), (theirs, second)] {
            let (left, right) = view.0.split_at(PRODUCTS);
            let left = left.as_chunks::<16>().0.as_chunks::<2>().0;
            let right = right.as_chunks::<16>().0.as_chunks::<2>().0;
            for ((out, a), b) in products.as_chunks_mut::<32>().0.iter_mut().zip(left).zip(right) {
                let low = multiply(limited(&a[0]), limited(&b[0]));
                let high = multiply(limited(&a[1]), limited(&b[1]));
                // Packing works on each half of the vectors, so the middle parts have
                // to change places.
                let packed = _mm256_packus_epi16(low, high);
                let packed = _mm256_permute4x64_epi64::<0b11_01_10_00>(packed);
                // SAFETY: the array is 32 bytes long; an unaligned store is used.
                unsafe { _mm256_storeu_si256(out.as_mut_ptr().cast(), packed) };
            }
        }

        // SAFETY: a vector is as large as eight of these integers.
        let load = |x: &[i32; 8]| unsafe { _mm256_loadu_si256(x.as_ptr().cast()) };
        let bias = head.second_bias.as_chunks::<8>().0;
        let mut sums: [__m256i; SECOND / 8] = std::array::from_fn(|i| load(&bias[i]));
        let ones = _mm256_set1_epi16(1);
        for (four, weights) in products.0.as_chunks::<4>().0.iter().zip(&head.second) {
            let four = i32::from_le_bytes(*four);
            // Often none of them is active.
            if four != 0 {
                let four = _mm256_set1_epi32(four);
                for (sum, weights) in sums.iter_mut().zip(weights.as_chunks::<8>().0) {
                    // SAFETY: the array is 32 bytes long; unaligned loads are used.
                    let weights = unsafe { _mm256_loadu_si256(weights.as_ptr().cast()) };
                    // Two products of at most 127 · 127 fit into 16 bits.
                    let pairs = _mm256_maddubs_epi16(four, weights);
                    *sum = _mm256_add_epi32(*sum, _mm256_madd_epi16(pairs, ones));
                }
            }
        }
        let mut result = [0; SECOND];
        for (out, sum) in result.as_chunks_mut::<8>().0.iter_mut().zip(sums) {
            // SAFETY: a vector is as large as eight of these integers.
            unsafe { _mm256_storeu_si256(out.as_mut_ptr().cast(), sum) };
        }
        super::finish(&result, head)
    }
}

/// For ARM processors, above all those in Macs.
#[cfg(target_arch = "aarch64")]
mod arm {
    use super::{Accumulator, FEATURE_UNIT, Head, PRODUCT_SHIFT, PRODUCTS, Products, SECOND};
    use std::arch::aarch64::*;

    /// Like [`super::output_portable`].
    #[target_feature(enable = "neon,dotprod")]
    pub fn output_neon(mine: &Accumulator, theirs: &Accumulator, head: &Head) -> f32 {
        let zero = vdupq_n_s16(0);
        let unit = vdupq_n_s16(FEATURE_UNIT as i16);
        let limited = |x: &[i16; 8]| {
            // SAFETY: the array is as large as the vector.
            let x = unsafe { vld1q_s16(x.as_ptr()) };
            vminq_s16(vmaxq_s16(x, zero), unit)
        };
        // This instruction shifts by 15 and rounds.
        let multiply = |a, b| vqrdmulhq_s16(vshlq_n_s16::<{ 15 - PRODUCT_SHIFT }>(a), b);

        let mut products = Products([0; 2 * PRODUCTS]);
        let (first, second) = products.0.split_at_mut(PRODUCTS);
        for (view, products) in [(mine, first), (theirs, second)] {
            let (left, right) = view.0.split_at(PRODUCTS);
            let left = left.as_chunks::<8>().0.as_chunks::<2>().0;
            let right = right.as_chunks::<8>().0.as_chunks::<2>().0;
            for ((out, a), b) in products.as_chunks_mut::<16>().0.iter_mut().zip(left).zip(right) {
                let low = multiply(limited(&a[0]), limited(&b[0]));
                let high = multiply(limited(&a[1]), limited(&b[1]));
                let packed = vqmovun_high_s16(vqmovun_s16(low), high);
                // SAFETY: the array is as large as the vector.
                unsafe { vst1q_u8(out.as_mut_ptr(), packed) };
            }
        }

        let bias = head.second_bias.as_chunks::<4>().0;
        // SAFETY: a vector is as large as four of these integers.
        let load = |x: &[i32; 4]| unsafe { vld1q_s32(x.as_ptr()) };
        let mut sums: [int32x4_t; SECOND / 4] = std::array::from_fn(|i| load(&bias[i]));
        for (four, weights) in products.0.as_chunks::<4>().0.iter().zip(&head.second) {
            let four = i32::from_le_bytes(*four);
            // Often none of them is active.
            if four != 0 {
                // With seven bits, they are the same with and without a sign.
                let four = vreinterpretq_s8_s32(vdupq_n_s32(four));
                for (sum, weights) in sums.iter_mut().zip(weights.as_chunks::<4>().0) {
                    // SAFETY: the array is as large as the vector.
                    let weights = unsafe { vld1q_s8(weights.as_ptr().cast()) };
                    *sum = vdotq_s32(*sum, four, weights);
                }
            }
        }
        let mut result = [0; SECOND];
        for (out, sum) in result.as_chunks_mut::<4>().0.iter_mut().zip(sums) {
            // SAFETY: a vector is as large as four of these integers.
            unsafe { vst1q_s32(out.as_mut_ptr(), sum) };
        }
        super::finish(&result, head)
    }
}

const _: () =
    assert!(HIDDEN.is_multiple_of(64) && SECOND.is_multiple_of(8) && THIRD.is_multiple_of(8));
const _: () = assert!((WEIGHT_LIMIT * SECOND_UNIT as f32) as i32 <= i8::MAX as i32);
const _: () = assert!((FEATURE_UNIT * FEATURE_UNIT) >> PRODUCT_SHIFT == PRODUCT_UNIT);

#[cfg(test)]
mod tests {
    use super::*;

    fn random(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    /// Updating move by move must give the same result as starting afresh.
    #[test]
    fn incremental_updates_match_a_fresh_start() {
        let mut seed = 0x1234_5678_9ABC_DEF1;
        let mut evaluator = Evaluator::new();
        for fen in [
            ferrum_core::START_FEN,
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "n1n5/PPPk4/8/8/8/8/4Kppp/5N1N b - - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
        ] {
            for _ in 0..30 {
                let mut path = vec![Position::from_fen(fen).unwrap()];
                evaluator.reset(&path[0]);
                for step in 0..150 {
                    let pos = path[path.len() - 1];
                    let moves = pos.legal_moves();
                    // Walk back up now and then, as the search does.
                    if moves.is_empty() || path.len() > 100 || random(&mut seed).is_multiple_of(5) {
                        if path.len() > 1 {
                            path.pop();
                            evaluator.pop();
                        }
                    } else if !pos.in_check() && random(&mut seed).is_multiple_of(11) {
                        path.push(pos.after_null());
                        evaluator.push_null();
                    } else {
                        let mv = moves[random(&mut seed) as usize % moves.len()];
                        let next = pos.after(mv);
                        evaluator.push(&pos, mv, &next);
                        path.push(next);
                    }
                    // Not every position gets evaluated.
                    if step % 3 == 0 {
                        let pos = path[path.len() - 1];
                        let mut fresh = Evaluator::new();
                        fresh.reset(&pos);
                        assert_eq!(evaluator.evaluate(&pos), fresh.evaluate(&pos), "{pos:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn colours_and_wings_are_treated_alike() {
        let mut evaluator = Evaluator::new();
        let mut eval = |pos: &Position| {
            evaluator.reset(pos);
            evaluator.evaluate(pos)
        };
        for fen in [
            ferrum_core::START_FEN,
            "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 b - - 3 1",
        ] {
            let pos = Position::from_fen(fen).unwrap();
            assert_eq!(eval(&pos), eval(&pos.color_flipped()), "{fen}");
            let mut setup = pos.to_setup();
            for sq in Square::all() {
                setup.board[sq.flip_file().idx()] = pos.piece_at(sq);
            }
            setup.castling = ferrum_core::CastlingRights::NONE;
            let mirrored = Position::from_setup(&setup).unwrap();
            assert_eq!(eval(&pos), eval(&mirrored), "{fen}");
        }
    }

    /// Worst case over all boards that could possibly be set up.
    #[test]
    fn the_network_cannot_overflow() {
        for bucket in 0..KING_BUCKETS {
            for i in 0..HIDDEN {
                let mut total = i32::from(NETWORK.input_bias[i]).abs();
                for sq in 0..64 {
                    total += (0..12)
                        .map(|p| i32::from(NETWORK.inputs[bucket * 768 + p * 64 + sq][i]).abs())
                        .max()
                        .unwrap();
                }
                assert!(total <= i32::from(i16::MAX), "neuron {i}: {total}");
            }
        }
        for head in &NETWORK.heads {
            for i in 0..SECOND {
                let weights = head.second.iter().flat_map(|four| four[i]);
                let largest: i32 = weights.map(|w| i32::from(w).abs() * PRODUCT_UNIT).sum();
                assert!(largest + head.second_bias[i].abs() < i32::MAX / 2);
            }
            let numbers = head.third.as_flattened().iter().chain(&head.third_bias);
            let numbers = numbers.chain(&head.output).chain([&head.output_bias]);
            assert!(numbers.into_iter().all(|x| x.abs() < 100.0));
        }
    }

    #[test]
    fn all_versions_of_the_output_layer_agree() {
        let mut seed = 77;
        let mut number = |below: u64| (random(&mut seed) % below) as i32;
        let mut different = std::collections::HashSet::new();
        for round in 0..200 {
            let [mine, theirs] = std::array::from_fn(|_| {
                let range = if round % 2 == 0 { 1200 } else { 300 };
                Accumulator(std::array::from_fn(|_| (number(range) - 400 / (1 + round % 3)) as i16))
            });
            let mut real = |range: f32| (number(2001) - 1000) as f32 / 1000.0 * range;
            let mut head = Head {
                second: [[[0; 4]; SECOND]; PRODUCTS / 2],
                second_bias: std::array::from_fn(|_| real(5000.0) as i32),
                third: std::array::from_fn(|_| std::array::from_fn(|_| real(1.0))),
                third_bias: std::array::from_fn(|_| real(1.0)),
                output: std::array::from_fn(|_| real(2.0)),
                output_bias: real(1.0),
            };
            // The largest weights that can occur, and ordinary ones.
            let range = if round % 4 == 0 { 126.0 } else { 20.0 };
            for weight in head.second.as_flattened_mut().as_flattened_mut() {
                *weight =
                    if range > 100.0 { real(1.0).signum() * range } else { real(range) } as i8;
            }
            let expected = output_portable(&mine, &theirs, &head);
            different.insert(expected.to_bits());
            #[cfg(target_arch = "x86_64")]
            if std::arch::is_x86_feature_detected!("avx2") {
                // SAFETY: AVX2 has been detected.
                let fast = unsafe { x86::output_avx2(&mine, &theirs, &head) };
                assert_eq!(fast.to_bits(), expected.to_bits(), "{fast} {expected}");
            }
            #[cfg(target_arch = "aarch64")]
            if std::arch::is_aarch64_feature_detected!("dotprod") {
                // SAFETY: the instructions have been detected.
                let fast = unsafe { arm::output_neon(&mine, &theirs, &head) };
                assert_eq!(fast.to_bits(), expected.to_bits(), "{fast} {expected}");
            }
            assert!(expected.is_finite());
        }
        assert!(different.len() > 150);
    }
}
