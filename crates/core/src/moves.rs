//! Compact move encoding and a stack-allocated move list.

use crate::types::{PieceType, Square};
use std::fmt;
use std::mem::MaybeUninit;

/// A move packed into 16 bits: origin, destination and a 4-bit kind.
///
/// Castling is encoded as the king's two-square step.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Move(u16);

const CAPTURE: u16 = 4 << 12;
const PROMOTION: u16 = 8 << 12;

impl Move {
    /// "No move". Never produced by the move generator.
    pub const NONE: Move = Move(0);

    #[inline(always)]
    const fn build(from: Square, to: Square, kind: u16) -> Move {
        Move(from.raw() as u16 | (to.raw() as u16) << 6 | kind << 12)
    }

    #[inline(always)]
    pub const fn quiet(from: Square, to: Square) -> Move {
        Self::build(from, to, 0)
    }

    #[inline(always)]
    pub const fn double_push(from: Square, to: Square) -> Move {
        Self::build(from, to, 1)
    }

    /// Castling; the wing follows from the king's destination.
    #[inline(always)]
    pub const fn castle(from: Square, to: Square) -> Move {
        Self::build(from, to, if to.raw() > from.raw() { 2 } else { 3 })
    }

    #[inline(always)]
    pub const fn capture(from: Square, to: Square) -> Move {
        Self::build(from, to, 4)
    }

    #[inline(always)]
    pub const fn en_passant(from: Square, to: Square) -> Move {
        Self::build(from, to, 5)
    }

    /// Promotion to a knight, bishop, rook or queen.
    #[inline(always)]
    pub const fn promotion(from: Square, to: Square, piece: PieceType, captures: bool) -> Move {
        debug_assert!(piece as u8 >= 1 && piece as u8 <= 4);
        Self::build(from, to, 8 | (captures as u16) << 2 | (piece as u16 - 1))
    }

    #[inline(always)]
    pub const fn from(self) -> Square {
        Square::new((self.0 & 63) as u8)
    }

    #[inline(always)]
    pub const fn to(self) -> Square {
        Square::new((self.0 >> 6 & 63) as u8)
    }

    #[inline(always)]
    pub const fn is_none(self) -> bool {
        self.0 == 0
    }

    #[inline(always)]
    pub const fn is_some(self) -> bool {
        self.0 != 0
    }

    #[inline(always)]
    pub const fn is_capture(self) -> bool {
        self.0 & CAPTURE != 0
    }

    #[inline(always)]
    pub const fn is_en_passant(self) -> bool {
        self.0 >> 12 == 5
    }

    #[inline(always)]
    pub const fn is_double_push(self) -> bool {
        self.0 >> 12 == 1
    }

    #[inline(always)]
    pub const fn is_castle(self) -> bool {
        self.0 >> 13 == 1
    }

    #[inline(always)]
    pub const fn is_promotion(self) -> bool {
        self.0 & PROMOTION != 0
    }

    /// Captures and promotions, i.e. moves that change the material balance.
    #[inline(always)]
    pub const fn is_noisy(self) -> bool {
        self.0 & (CAPTURE | PROMOTION) != 0
    }

    #[inline(always)]
    pub const fn promoted(self) -> Option<PieceType> {
        if self.is_promotion() {
            Some(PieceType::ALL[(self.0 >> 12 & 3) as usize + 1])
        } else {
            None
        }
    }

    /// The raw encoding, e.g. for the transposition table.
    #[inline(always)]
    pub const fn to_bits(self) -> u16 {
        self.0
    }

    /// Reinterprets raw bits. The result may be nonsense in any given position;
    /// check it with [`crate::Position::is_legal`] before playing it.
    #[inline(always)]
    pub const fn from_bits(bits: u16) -> Move {
        Move(bits)
    }
}

/// Coordinate notation as used by UCI, e.g. `e2e4` or `e7e8q`.
impl fmt::Display for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_none() {
            return f.write_str("0000");
        }
        write!(f, "{}{}", self.from(), self.to())?;
        if let Some(piece) = self.promoted() {
            write!(f, "{}", piece.letter().to_ascii_lowercase())?;
        }
        Ok(())
    }
}

impl fmt::Debug for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Enough for any arrangement of pieces the board editor can produce.
///
/// The record for reachable chess positions is 218 moves, but boards packed
/// with extra queens go well beyond that. Every target square can be reached
/// from at most 8 directions plus 8 knight jumps, which together with the
/// squares the movers occupy bounds the total comfortably below this capacity.
pub const MAX_MOVES: usize = 512;

/// A fixed-capacity list of moves that lives on the stack.
pub struct MoveList {
    moves: [MaybeUninit<Move>; MAX_MOVES],
    len: usize,
}

impl MoveList {
    #[inline(always)]
    pub const fn new() -> MoveList {
        MoveList { moves: [const { MaybeUninit::uninit() }; MAX_MOVES], len: 0 }
    }

    #[inline(always)]
    pub fn push(&mut self, mv: Move) {
        debug_assert!(self.len < MAX_MOVES);
        if self.len < MAX_MOVES {
            self.moves[self.len].write(mv);
            self.len += 1;
        }
    }

    #[inline(always)]
    pub fn clear(&mut self) {
        self.len = 0;
    }

    #[inline(always)]
    pub fn as_slice(&self) -> &[Move] {
        // SAFETY: the first `len` entries were initialised by `push`, and
        // `MaybeUninit<Move>` has the same layout as `Move`.
        unsafe { std::slice::from_raw_parts(self.moves.as_ptr().cast(), self.len) }
    }
}

impl Default for MoveList {
    fn default() -> Self {
        Self::new()
    }
}

impl std::ops::Deref for MoveList {
    type Target = [Move];
    #[inline(always)]
    fn deref(&self) -> &[Move] {
        self.as_slice()
    }
}

impl<'a> IntoIterator for &'a MoveList {
    type Item = &'a Move;
    type IntoIter = std::slice::Iter<'a, Move>;
    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}

impl fmt::Debug for MoveList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}
