//! Repetitions seen one move ahead.
//!
//! Whoever can return to an earlier position has at least a draw. The search
//! would only notice after trying that very move, and often it tries others
//! first. A hash comparison is quicker: when a single quiet move leads back to
//! an earlier position, the hashes of the two differ by a value that depends
//! on nothing but this move. All such values are kept in a table.

use ferrum_core::{Bitboard, Piece, Position, Square, attacks, zobrist};
use std::sync::LazyLock;

const SLOTS: usize = 8192;

/// A cuckoo hash table: every value is in one of two places, so that looking it
/// up never takes more than two steps.
struct QuietMoves {
    values: [u64; SLOTS],
    squares: [(Square, Square); SLOTS],
}

/// Moves of all pieces except pawns, which cannot go back.
static QUIET_MOVES: LazyLock<QuietMoves> = LazyLock::new(|| {
    let mut table = QuietMoves { values: [0; SLOTS], squares: [(Square::A1, Square::A1); SLOTS] };
    for piece in Piece::ALL {
        for a in Square::all() {
            for b in attacks::piece(piece.kind(), a, Bitboard::EMPTY) {
                if a < b {
                    let value = zobrist::piece(piece, a) ^ zobrist::piece(piece, b);
                    table.insert(value ^ zobrist::side(), (a, b));
                }
            }
        }
    }
    table
});

impl QuietMoves {
    #[inline(always)]
    fn places(value: u64) -> [usize; 2] {
        [value as usize % SLOTS, (value >> 16) as usize % SLOTS]
    }

    fn insert(&mut self, mut value: u64, mut squares: (Square, Square)) {
        let mut place = Self::places(value)[0];
        loop {
            std::mem::swap(&mut self.values[place], &mut value);
            std::mem::swap(&mut self.squares[place], &mut squares);
            if value == 0 {
                return;
            }
            // Whoever was here has to move to its other place.
            let [first, second] = Self::places(value);
            place = if place == first { second } else { first };
        }
    }

    #[inline(always)]
    fn find(&self, value: u64) -> Option<(Square, Square)> {
        let place = Self::places(value).into_iter().find(|&at| self.values[at] == value)?;
        Some(self.squares[place])
    }
}

/// Whether the side to move can bring about a position that counts as a draw by
/// repetition within the search.
///
/// `earlier` are the hashes of all positions before this one, `reversible` says
/// how many of them can still occur again, and `ply` is the distance from the
/// root of the search.
#[inline]
pub fn can_repeat(pos: &Position, earlier: &[u64], reversible: usize, ply: usize) -> bool {
    let reversible = reversible.min(earlier.len());
    if reversible < 3 {
        return false;
    }
    let hash = |back: usize| earlier[earlier.len() - back];
    // What the opponent has changed since then. This has to be nothing, because
    // their pieces do not move back with the next move.
    let mut theirs = pos.hash() ^ hash(1) ^ zobrist::side();
    for back in (3..=reversible).step_by(2) {
        theirs ^= hash(back - 1) ^ hash(back) ^ zobrist::side();
        if theirs == 0
            && let Some((a, b)) = QUIET_MOVES.find(pos.hash() ^ hash(back))
            && (attacks::between(a, b) & pos.occupied()).is_empty()
        {
            // Positions from the game itself have to occur three times.
            let twice = || (back + 4..=reversible).step_by(2).any(|b| hash(b) == hash(back));
            if back < ply || twice() {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum_core::PieceType;

    #[test]
    fn every_move_is_found() {
        let stored = QUIET_MOVES.values.iter().filter(|&&v| v != 0).count();
        // Undirected moves on an empty board: knight 168, bishop 280, rook 448,
        // queen 728 and king 210, each for two colours.
        assert_eq!(stored, 2 * (168 + 280 + 448 + 728 + 210));
        let (a, b) = (Square::A1, Square::H8);
        let queen = Piece::new(ferrum_core::Color::Black, PieceType::Queen);
        let value = zobrist::piece(queen, a) ^ zobrist::piece(queen, b) ^ zobrist::side();
        assert_eq!(QUIET_MOVES.find(value), Some((a, b)));
        assert_eq!(QUIET_MOVES.find(value ^ 1), None);
    }

    /// The straightforward way: try every move.
    fn by_trying(pos: &Position, earlier: &[u64], reversible: usize, ply: usize) -> bool {
        let reversible = reversible.min(earlier.len());
        pos.legal_moves().iter().any(|&mv| {
            let next = pos.after(mv);
            if next.halfmove_clock() == 0 {
                return false;
            }
            let seen: Vec<usize> = (3..=reversible)
                .step_by(2)
                .filter(|&back| earlier[earlier.len() - back] == next.hash())
                .collect();
            seen.first().is_some_and(|&back| back < ply) || seen.len() >= 2
        })
    }

    #[test]
    fn agrees_with_trying_every_move() {
        let mut state = 1u64;
        let mut random = |below: usize| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888);
            (state >> 33) as usize % below
        };
        let (mut yes, mut no) = (0, 0);
        for fen in [
            "4k3/8/8/8/8/8/8/3QK3 w - - 0 1",
            "4k2r/8/8/8/8/8/8/3RK3 w k - 0 1",
            "3bk3/3p4/8/8/8/8/3P4/3NK3 b - - 0 1",
            "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3",
        ] {
            for _ in 0..150 {
                let mut pos = Position::from_fen(fen).unwrap();
                let mut earlier = Vec::new();
                while earlier.len() < 80 && pos.outcome().is_none() {
                    let ply = random(earlier.len() + 2);
                    let clock = pos.halfmove_clock() as usize;
                    let expected = by_trying(&pos, &earlier, clock, ply);
                    assert_eq!(can_repeat(&pos, &earlier, clock, ply), expected, "{pos:?}");
                    *(if expected { &mut yes } else { &mut no }) += 1;
                    // Often take back the previous move, for more repetitions.
                    let moves = pos.legal_moves();
                    earlier.push(pos.hash());
                    pos.play(moves[random(moves.len().min(6))]);
                }
            }
        }
        assert!(yes > 1_000 && no > 1_000, "{yes} {no}");
    }
}
