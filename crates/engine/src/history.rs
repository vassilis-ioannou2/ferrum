//! Statistics gathered during the search that order moves and correct the
//! static evaluation.

use crate::params as p;
use ferrum_core::{Bitboard, Color, Move, Piece, PieceType, Position};

/// History scores stay within `-LIMIT..=LIMIT`.
const LIMIT: i32 = 16_384;

/// Moves a score towards the bonus, less so the closer it is to the limit.
#[inline(always)]
fn update(entry: &mut i16, bonus: i32) {
    let bonus = bonus.clamp(-LIMIT, LIMIT);
    let value = *entry as i32;
    *entry = (value + bonus - value * bonus.abs() / LIMIT) as i16;
}

/// Identifies a moved piece and its destination, `0..768`.
pub type PieceTo = usize;

#[inline(always)]
pub fn piece_to(piece: Piece, mv: Move) -> PieceTo {
    piece.idx() * 64 + mv.to().idx()
}

const PIECE_TO: usize = 12 * 64;
const PAWN_BUCKETS: usize = 1024;
const CORRECTION_SIZE: usize = 16_384;
/// Correction entries are fixed-point numbers with this many units per
/// centipawn.
const CORRECTION_GRAIN: i32 = 256;
/// The largest entry. Fits into 16 bits, which keeps the tables in the cache.
const CORRECTION_MAX: i32 = 64 * CORRECTION_GRAIN;

/// How well the replies to a particular move have done.
pub type ContinuationTable = [i16; PIECE_TO];

/// Continuation indices of the moves one, two and four plies earlier.
pub type Previous = [PieceTo; 3];

/// The tables that matter for the quiet moves of one position.
pub struct QuietScorer<'a> {
    threats: Bitboard,
    main: &'a [[[[i16; 64]; 64]; 2]; 2],
    pawn: &'a [i16; PIECE_TO],
    continuation: [&'a ContinuationTable; 3],
}

impl QuietScorer<'_> {
    #[inline(always)]
    pub fn score(&self, piece: Piece, mv: Move) -> i32 {
        let (from, to) = (mv.from(), mv.to());
        let main = self.main[self.threats.has(from) as usize][self.threats.has(to) as usize]
            [from.idx()][to.idx()];
        let to = piece_to(piece, mv);
        let sum = i32::from(main) * p::weight_main()
            + i32::from(self.pawn[to]) * p::weight_pawn()
            + i32::from(self.continuation[0][to]) * p::weight_reply()
            + i32::from(self.continuation[1][to]) * p::weight_follow_up()
            + i32::from(self.continuation[2][to]) * p::weight_plan();
        sum >> 10
    }
}

/// What the tables have to know about the position in which a quiet move is played, so
/// that its entries can still be updated from the next position.
#[derive(Clone, Copy, Default)]
pub struct QuietSlot {
    from_threatened: bool,
    to_threatened: bool,
    pawns: u16,
}

/// All tables of one search thread. Lives on the heap because of its size, and
/// all-zero bytes are its initial state.
pub struct History {
    /// By side, whether origin and target are attacked, origin and target.
    quiet: [[[[[i16; 64]; 64]; 2]; 2]; 2],
    /// By piece, destination and captured kind (or pawn for promotions).
    capture: [[i16; 6]; PIECE_TO],
    /// By pawn structure, piece and destination.
    pawn: [[i16; PIECE_TO]; PAWN_BUCKETS],
    /// By an earlier move, piece and destination. The extra entry stands for
    /// "no previous move".
    continuation: [ContinuationTable; PIECE_TO + 1],

    pawn_correction: [[i16; CORRECTION_SIZE]; 2],
    minor_correction: [[i16; CORRECTION_SIZE]; 2],
    nonpawn_correction: [[[i16; CORRECTION_SIZE]; 2]; 2],
    /// By the last two moves.
    continuation_correction: [[i16; PIECE_TO]; PIECE_TO + 1],
}

/// Index of the continuation table used when there is no previous move.
pub const NO_MOVE: PieceTo = PIECE_TO;

impl History {
    pub fn new() -> Box<History> {
        // SAFETY: the struct consists of integers only, for which all-zero
        // bytes are valid. Going through the heap avoids a huge stack frame.
        unsafe { Box::<History>::new_zeroed().assume_init() }
    }

    pub fn clear(&mut self) {
        // SAFETY: as in `new`.
        unsafe { std::ptr::write_bytes(std::ptr::from_mut(self), 0, 1) };
    }

    #[inline(always)]
    pub fn quiet_slot(pos: &Position, mv: Move) -> QuietSlot {
        let threats = pos.threats();
        QuietSlot {
            from_threatened: threats.has(mv.from()),
            to_threatened: threats.has(mv.to()),
            pawns: (pos.pawn_hash() as usize % PAWN_BUCKETS) as u16,
        }
    }

    /// Updates only the main table, for a move of `color` that may have been
    /// played earlier.
    pub fn update_main(&mut self, color: Color, slot: QuietSlot, mv: Move, bonus: i32) {
        let entry = &mut self.quiet[color.idx()][slot.from_threatened as usize]
            [slot.to_threatened as usize][mv.from().idx()][mv.to().idx()];
        update(entry, bonus);
    }

    /// What was learned in earlier searches counts less than what is new.
    pub fn fade(&mut self) {
        let keep = p::history_keep();
        for entry in self.quiet.as_flattened_mut().as_flattened_mut().as_flattened_mut() {
            for entry in entry {
                *entry = (i32::from(*entry) * keep / 1024) as i16;
            }
        }
    }

    /// Updates only the table with the pawn structures, for a move that may have been
    /// played earlier.
    pub fn update_pawn(&mut self, slot: QuietSlot, moved: PieceTo, bonus: i32) {
        if moved != NO_MOVE {
            update(&mut self.pawn[usize::from(slot.pawns) % PAWN_BUCKETS][moved], bonus);
        }
    }

    #[inline(always)]
    fn captured_kind(pos: &Position, mv: Move) -> usize {
        pos.piece_at(mv.to()).map_or(PieceType::Pawn, |p| p.kind()).idx()
    }

    #[inline(always)]
    pub fn capture_score(&self, pos: &Position, piece: Piece, mv: Move) -> i32 {
        self.capture[piece_to(piece, mv)][Self::captured_kind(pos, mv)] as i32
    }

    /// Prepares scoring the quiet moves of a position. `previous` holds the
    /// continuation indices of the moves one, two and four plies earlier.
    #[inline(always)]
    pub fn quiet_scorer(&self, pos: &Position, previous: &Previous) -> QuietScorer<'_> {
        QuietScorer {
            threats: pos.threats(),
            main: &self.quiet[pos.turn().idx()],
            pawn: &self.pawn[pos.pawn_hash() as usize % PAWN_BUCKETS],
            continuation: previous.map(|index| &self.continuation[index]),
        }
    }

    /// For a move that was played earlier and is only known by its index.
    pub fn update_continuation_at(&mut self, moved: PieceTo, previous: &Previous, bonus: i32) {
        if moved != NO_MOVE {
            for &index in previous.iter().filter(|i| **i != NO_MOVE) {
                update(&mut self.continuation[index][moved], bonus);
            }
        }
    }

    pub fn update_quiet(
        &mut self,
        pos: &Position,
        piece: Piece,
        mv: Move,
        previous: &Previous,
        bonus: i32,
    ) {
        let slot = Self::quiet_slot(pos, mv);
        self.update_main(pos.turn(), slot, mv, bonus);
        self.update_pawn(slot, piece_to(piece, mv), bonus);
        self.update_continuation(piece, mv, previous, bonus);
    }

    pub fn update_continuation(&mut self, piece: Piece, mv: Move, previous: &Previous, bonus: i32) {
        self.update_continuation_at(piece_to(piece, mv), previous, bonus);
    }

    pub fn update_capture(&mut self, pos: &Position, piece: Piece, mv: Move, bonus: i32) {
        update(&mut self.capture[piece_to(piece, mv)][Self::captured_kind(pos, mv)], bonus);
    }

    // ----- evaluation correction -------------------------------------------

    /// How wrong the static evaluation was in similar positions, in
    /// centipawns.
    #[inline]
    pub fn correction(&self, pos: &Position, previous: &Previous) -> i32 {
        let us = pos.turn().idx();
        let look = |table: &[i16; CORRECTION_SIZE], hash: u64| {
            i32::from(table[hash as usize % CORRECTION_SIZE])
        };
        let pieces = look(&self.nonpawn_correction[us][0], pos.nonpawn_hash(Color::White))
            + look(&self.nonpawn_correction[us][1], pos.nonpawn_hash(Color::Black));
        let moves = self.continuation_correction[previous[1]][previous[0] % PIECE_TO];
        let plan = self.continuation_correction[previous[2]][previous[0] % PIECE_TO];
        let sum = look(&self.pawn_correction[us], pos.pawn_hash()) * p::correct_pawns()
            + look(&self.minor_correction[us], pos.minor_hash()) * p::correct_minors()
            + pieces * p::correct_pieces()
            + i32::from(moves) * p::correct_moves()
            + i32::from(plan) * p::correct_plan();
        sum / (1024 * CORRECTION_GRAIN)
    }

    /// Learns from the difference between a search result and the evaluation.
    pub fn update_correction(
        &mut self,
        pos: &Position,
        depth: i32,
        difference: i32,
        previous: &Previous,
    ) {
        let us = pos.turn().idx();
        let slot = |hash: u64| hash as usize % CORRECTION_SIZE;
        let weight = (depth + 1).min(16) * p::correct_speed() / 1024;
        let target = (difference * CORRECTION_GRAIN).clamp(-CORRECTION_MAX, CORRECTION_MAX);
        let blend = |entry: &mut i16| {
            *entry = ((i32::from(*entry) * (256 - weight) + target * weight) / 256) as i16;
        };
        blend(&mut self.pawn_correction[us][slot(pos.pawn_hash())]);
        blend(&mut self.minor_correction[us][slot(pos.minor_hash())]);
        blend(&mut self.nonpawn_correction[us][0][slot(pos.nonpawn_hash(Color::White))]);
        blend(&mut self.nonpawn_correction[us][1][slot(pos.nonpawn_hash(Color::Black))]);
        if previous[0] != NO_MOVE {
            blend(&mut self.continuation_correction[previous[1]][previous[0]]);
            blend(&mut self.continuation_correction[previous[2]][previous[0]]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_saturate_at_the_limit() {
        let mut entry = 0i16;
        for _ in 0..1000 {
            update(&mut entry, 2000);
        }
        assert!((15_000..=LIMIT as i16).contains(&entry), "{entry}");
        for _ in 0..1000 {
            update(&mut entry, -2000);
        }
        assert!((-(LIMIT as i16)..=-15_000).contains(&entry), "{entry}");
    }

    #[test]
    fn earlier_searches_count_less() {
        let mut history = History::new();
        let pos = Position::start();
        let mv = pos.parse_uci("e2e4").unwrap();
        let piece = pos.piece_at(mv.from()).unwrap();
        let score = |history: &History| history.quiet_scorer(&pos, &[NO_MOVE; 3]).score(piece, mv);
        for bonus in [4000, -4000] {
            history.clear();
            history.update_main(Color::White, History::quiet_slot(&pos, mv), mv, bonus);
            let before = score(&history);
            history.fade();
            let after = score(&history);
            assert_eq!(before.signum(), after.signum());
            assert!(after.abs() < before.abs(), "{before} {after}");
        }
    }

    #[test]
    fn corrections_move_the_evaluation_towards_the_truth() {
        let mut history = History::new();
        let pos = Position::start();
        let previous = [NO_MOVE; 3];
        assert_eq!(history.correction(&pos, &previous), 0);
        for _ in 0..200 {
            history.update_correction(&pos, 10, 40, &previous);
        }
        let correction = history.correction(&pos, &previous);
        assert!(correction > 10, "{correction}");
        history.clear();
        assert_eq!(history.correction(&pos, &previous), 0);
    }
}
