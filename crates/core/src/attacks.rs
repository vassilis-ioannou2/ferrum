//! Attack lookup tables, all computed at compile time.
//!
//! Sliding pieces use "fancy" magic bitboards. (PEXT would need one instruction
//! less, but it is microcoded and very slow on AMD CPUs before Zen 3.)

use crate::bitboard::Bitboard;
use crate::magics::{BISHOP_MULTIPLIERS, ROOK_MULTIPLIERS};
use crate::types::{Color, PieceType, Square};

const KING_STEPS: [(i32, i32); 8] =
    [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];
const KNIGHT_STEPS: [(i32, i32); 8] =
    [(1, 2), (2, 1), (2, -1), (1, -2), (-1, -2), (-2, -1), (-2, 1), (-1, 2)];

const fn step_table<const N: usize>(steps: [(i32, i32); N]) -> [Bitboard; 64] {
    let mut table = [Bitboard::EMPTY; 64];
    let mut sq = 0;
    while sq < 64 {
        let mut i = 0;
        while i < N {
            let (df, dr) = steps[i];
            if let Some(to) = Square::try_at(sq as i32 % 8 + df, sq as i32 / 8 + dr) {
                table[sq] = table[sq].with(to);
            }
            i += 1;
        }
        sq += 1;
    }
    table
}

static KING: [Bitboard; 64] = step_table(KING_STEPS);
static KNIGHT: [Bitboard; 64] = step_table(KNIGHT_STEPS);
static PAWN: [[Bitboard; 64]; 2] = [step_table([(-1, 1), (1, 1)]), step_table([(-1, -1), (1, -1)])];

/// All squares on the same file, rank, diagonal and anti-diagonal, minus `sq`.
const fn line_masks(sq: usize) -> [u64; 4] {
    let mut masks = [0u64; 4];
    let (f, r) = (sq as i32 % 8, sq as i32 / 8);
    let mut other = 0;
    while other < 64 {
        let (of, or) = (other % 8, other / 8);
        if other != sq as i32 {
            let bit = 1u64 << other;
            if of == f {
                masks[0] |= bit;
            }
            if or == r {
                masks[1] |= bit;
            }
            if of - or == f - r {
                masks[2] |= bit;
            }
            if of + or == f + r {
                masks[3] |= bit;
            }
        }
        other += 1;
    }
    masks
}

/// Attacks along one line using the `o ^ (o - 2r)` trick in both directions.
const fn line_attacks(sq: usize, occ: u64, mask: u64) -> u64 {
    let slider = 1u64 << sq;
    let blockers = occ & mask;
    let up = blockers.wrapping_sub(slider.wrapping_mul(2));
    let down =
        blockers.reverse_bits().wrapping_sub(slider.reverse_bits().wrapping_mul(2)).reverse_bits();
    (up ^ down) & mask
}

const RANK_EDGES: u64 = Bitboard::RANK_1.0 | Bitboard::RANK_8.0;
const FILE_EDGES: u64 = Bitboard::FILE_A.0 | Bitboard::FILE_H.0;

#[derive(Clone, Copy)]
struct Magic {
    mask: u64,
    multiplier: u64,
    offset: u32,
    shift: u32,
}

impl Magic {
    #[inline(always)]
    const fn index(&self, occ: u64) -> usize {
        self.offset as usize
            + ((occ & self.mask).wrapping_mul(self.multiplier) >> self.shift) as usize
    }
}

const ROOK_ENTRIES: usize = 102_400;
const BISHOP_ENTRIES: usize = 5_248;
const SLIDER_ENTRIES: usize = ROOK_ENTRIES + BISHOP_ENTRIES;

struct SliderTables {
    rook: [Magic; 64],
    bishop: [Magic; 64],
    attacks: [Bitboard; SLIDER_ENTRIES],
}

/// Fills in the attack sets of one square and returns the next free offset.
const fn fill_square(
    attacks: &mut [Bitboard; SLIDER_ENTRIES],
    magic: Magic,
    sq: usize,
    line_a: u64,
    line_b: u64,
) -> u32 {
    let mut occ = 0u64;
    loop {
        let set = line_attacks(sq, occ, line_a) | line_attacks(sq, occ, line_b);
        let slot = magic.index(occ);
        // Every square attacks something, so an empty entry is an unused one.
        assert!(attacks[slot].0 == 0 || attacks[slot].0 == set, "magic multiplier collision");
        attacks[slot] = Bitboard(set);
        // Carry-rippler: enumerate all subsets of the mask.
        occ = occ.wrapping_sub(magic.mask) & magic.mask;
        if occ == 0 {
            return magic.offset + (1 << magic.mask.count_ones());
        }
    }
}

const fn slider_tables() -> SliderTables {
    const UNSET: Magic = Magic { mask: 0, multiplier: 0, offset: 0, shift: 0 };
    let mut tables = SliderTables {
        rook: [UNSET; 64],
        bishop: [UNSET; 64],
        attacks: [Bitboard::EMPTY; SLIDER_ENTRIES],
    };
    let mut offset = 0;
    let mut sq = 0;
    while sq < 64 {
        let [file, rank, _, _] = line_masks(sq);
        let mask = (file & !RANK_EDGES) | (rank & !FILE_EDGES);
        let multiplier = ROOK_MULTIPLIERS[sq];
        let magic = Magic { mask, multiplier, offset, shift: 64 - mask.count_ones() };
        tables.rook[sq] = magic;
        offset = fill_square(&mut tables.attacks, magic, sq, file, rank);
        sq += 1;
    }
    sq = 0;
    while sq < 64 {
        let [_, _, diagonal, anti] = line_masks(sq);
        let mask = (diagonal | anti) & !(RANK_EDGES | FILE_EDGES);
        let multiplier = BISHOP_MULTIPLIERS[sq];
        let magic = Magic { mask, multiplier, offset, shift: 64 - mask.count_ones() };
        tables.bishop[sq] = magic;
        offset = fill_square(&mut tables.attacks, magic, sq, diagonal, anti);
        sq += 1;
    }
    assert!(offset as usize == SLIDER_ENTRIES);
    tables
}

#[allow(long_running_const_eval)]
static SLIDERS: SliderTables = slider_tables();

struct Rays {
    /// Squares strictly between two aligned squares.
    between: [[Bitboard; 64]; 64],
    /// The full line through two aligned squares, edge to edge.
    line: [[Bitboard; 64]; 64],
}

const fn ray_tables() -> Rays {
    let mut rays = Rays { between: [[Bitboard::EMPTY; 64]; 64], line: [[Bitboard::EMPTY; 64]; 64] };
    let mut a = 0;
    while a < 64 {
        let masks = line_masks(a);
        let mut b = 0;
        while b < 64 {
            let mut i = 0;
            while i < 4 {
                if a != b && masks[i] >> b & 1 != 0 {
                    let other = line_masks(b)[i];
                    rays.line[a][b] = Bitboard((masks[i] & other) | 1 << a | 1 << b);
                    rays.between[a][b] = Bitboard(
                        line_attacks(a, 1 << b, masks[i]) & line_attacks(b, 1 << a, other),
                    );
                }
                i += 1;
            }
            b += 1;
        }
        a += 1;
    }
    rays
}

#[allow(long_running_const_eval)]
static RAYS: Rays = ray_tables();

#[inline(always)]
pub fn king(sq: Square) -> Bitboard {
    KING[sq.idx()]
}

#[inline(always)]
pub fn knight(sq: Square) -> Bitboard {
    KNIGHT[sq.idx()]
}

/// Squares attacked by a pawn of `color` standing on `sq`.
#[inline(always)]
pub fn pawn(color: Color, sq: Square) -> Bitboard {
    PAWN[color.idx()][sq.idx()]
}

/// Squares attacked by any pawn of `color` in `pawns`.
#[inline(always)]
pub fn pawns(color: Color, pawns: Bitboard) -> Bitboard {
    let advanced = pawns.forward(color);
    advanced.east() | advanced.west()
}

#[inline(always)]
pub fn rook(sq: Square, occ: Bitboard) -> Bitboard {
    let slot = SLIDERS.rook[sq.idx()].index(occ.0);
    debug_assert!(slot < SLIDER_ENTRIES);
    // SAFETY: the shift leaves exactly popcount(mask) index bits, and the table
    // construction above reserved (and wrote) that many entries at `offset`.
    unsafe { *SLIDERS.attacks.get_unchecked(slot) }
}

#[inline(always)]
pub fn bishop(sq: Square, occ: Bitboard) -> Bitboard {
    let slot = SLIDERS.bishop[sq.idx()].index(occ.0);
    debug_assert!(slot < SLIDER_ENTRIES);
    // SAFETY: as for `rook`.
    unsafe { *SLIDERS.attacks.get_unchecked(slot) }
}

#[inline(always)]
pub fn queen(sq: Square, occ: Bitboard) -> Bitboard {
    rook(sq, occ) | bishop(sq, occ)
}

/// Attacks of any non-pawn piece.
#[inline(always)]
pub fn piece(kind: PieceType, sq: Square, occ: Bitboard) -> Bitboard {
    match kind {
        PieceType::Pawn => Bitboard::EMPTY,
        PieceType::Knight => knight(sq),
        PieceType::Bishop => bishop(sq, occ),
        PieceType::Rook => rook(sq, occ),
        PieceType::Queen => queen(sq, occ),
        PieceType::King => king(sq),
    }
}

/// Squares strictly between `a` and `b`; empty when they are not aligned.
#[inline(always)]
pub fn between(a: Square, b: Square) -> Bitboard {
    RAYS.between[a.idx()][b.idx()]
}

/// The whole line through `a` and `b`; empty when they are not aligned.
#[inline(always)]
pub fn line(a: Square, b: Square) -> Bitboard {
    RAYS.line[a.idx()][b.idx()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(sq: Square, occ: Bitboard, dirs: &[(i32, i32)]) -> Bitboard {
        let mut out = Bitboard::EMPTY;
        for &(df, dr) in dirs {
            let (mut f, mut r) = (sq.file() as i32 + df, sq.rank() as i32 + dr);
            while let Some(to) = Square::try_at(f, r) {
                out = out.with(to);
                if occ.has(to) {
                    break;
                }
                f += df;
                r += dr;
            }
        }
        out
    }

    #[test]
    fn sliders_match_a_naive_ray_walk() {
        let mut seed = 0x1234_5678_9ABC_DEFFu64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for sq in Square::all() {
            for density in 0..400 {
                let occ = match density % 4 {
                    0 => Bitboard(next()),
                    1 => Bitboard(next() & next()),
                    2 => Bitboard(next() & next() & next()),
                    _ => Bitboard(next() | next()),
                };
                assert_eq!(rook(sq, occ), walk(sq, occ, &[(1, 0), (-1, 0), (0, 1), (0, -1)]));
                assert_eq!(bishop(sq, occ), walk(sq, occ, &[(1, 1), (1, -1), (-1, 1), (-1, -1)]));
            }
        }
    }

    #[test]
    fn step_attacks_have_known_sizes() {
        assert_eq!(Square::all().map(|s| knight(s).count()).sum::<u32>(), 336);
        assert_eq!(Square::all().map(|s| king(s).count()).sum::<u32>(), 420);
        assert_eq!(
            pawn(Color::White, Square::E1),
            Bitboard::of(Square::at(3, 1)).with(Square::at(5, 1))
        );
        assert_eq!(pawn(Color::Black, Square::A8), Bitboard::of(Square::at(1, 6)));
        assert_eq!(pawn(Color::White, Square::A8), Bitboard::EMPTY);
    }

    #[test]
    fn rays_between_aligned_squares() {
        assert_eq!(between(Square::A1, Square::H8).count(), 6);
        assert_eq!(line(Square::A1, Square::B1), Bitboard::RANK_1);
        assert_eq!(between(Square::A1, Square::B1), Bitboard::EMPTY);
        assert_eq!(line(Square::A1, Square::at(1, 2)), Bitboard::EMPTY);
        for a in Square::all() {
            for b in Square::all() {
                assert_eq!(between(a, b), between(b, a));
                assert_eq!(line(a, b), line(b, a));
            }
        }
    }
}
