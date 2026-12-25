//! Generates moves in stages, best first.
//!
//! Most nodes are refuted by one of the first moves, so later moves are not
//! even generated until they are needed.

use crate::history::{History, Previous};
use crate::params;
use ferrum_core::{Bitboard, Color, Move, MoveList, PieceType, Position, attacks};

/// Piece values for exchanges on a square. The king is never exchanged.
pub const SEE_VALUES: [i32; 6] = [100, 320, 330, 500, 950, 0];

#[derive(Clone, Copy, Debug)]
pub struct ScoredMove {
    pub mv: Move,
    /// For the order within its stage.
    pub score: i32,
    /// The history part of the score, which the search needs as well.
    pub history: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    Given,
    TableMove,
    GenerateNoisy,
    GoodNoisy,
    GenerateQuiet,
    Quiet,
    BadNoisy,
    Done,
}

/// Hands out the moves of one node. The moves themselves live in an arena that
/// is shared by all nodes of a thread, which keeps stack frames small.
pub struct MovePicker {
    stage: Stage,
    table_move: Move,
    /// Where this node's moves begin in the arena.
    base: usize,
    current: usize,
    end: usize,
    /// Losing captures are parked in `base..bad_end`.
    bad_end: usize,
    quiets: bool,
    bad_noisy: bool,
    /// Captures below this exchange value count as bad. Without a value, the
    /// threshold depends on the capture history of each move.
    threshold: Option<i32>,
    ply: usize,
}

impl MovePicker {
    /// Exactly these moves in this order.
    pub fn given(moves: impl Iterator<Item = Move>, arena: &mut Vec<ScoredMove>) -> MovePicker {
        let mut picker = Self::new(Move::NONE, 0, arena);
        arena.extend(moves.map(|mv| ScoredMove { mv, score: 0, history: 0 }));
        picker.stage = Stage::Given;
        picker.current = picker.base;
        picker.end = arena.len();
        picker
    }

    /// All moves, for the main search and for escaping checks.
    pub fn new(table_move: Move, ply: usize, arena: &[ScoredMove]) -> MovePicker {
        MovePicker {
            stage: Stage::TableMove,
            table_move,
            base: arena.len(),
            current: 0,
            end: 0,
            bad_end: arena.len(),
            quiets: true,
            bad_noisy: true,
            threshold: None,
            ply,
        }
    }

    /// Only captures and promotions that win at least `threshold`.
    pub fn noisy(table_move: Move, threshold: i32, arena: &[ScoredMove]) -> MovePicker {
        MovePicker {
            quiets: false,
            bad_noisy: false,
            threshold: Some(threshold),
            ..Self::new(table_move, usize::MAX, arena)
        }
    }

    /// Do not return any more quiet moves.
    pub fn skip_quiets(&mut self) {
        self.quiets = false;
    }

    /// Releases this node's part of the arena.
    pub fn finish(self, arena: &mut Vec<ScoredMove>) {
        arena.truncate(self.base);
    }

    /// The next move, or `None` when there are no more. The table move must
    /// have been checked for legality by the caller.
    pub fn next(
        &mut self,
        pos: &Position,
        arena: &mut Vec<ScoredMove>,
        history: &History,
        previous: &Previous,
    ) -> Option<ScoredMove> {
        loop {
            match self.stage {
                Stage::Given => {
                    if self.current == self.end {
                        self.stage = Stage::Done;
                        continue;
                    }
                    self.current += 1;
                    let mv = arena[self.current - 1].mv;
                    if let Some(piece) = pos.piece_at(mv.from()) {
                        let history = if mv.is_noisy() {
                            history.capture_score(pos, piece, mv)
                        } else {
                            history.quiet_scorer(pos, previous, usize::MAX).score(piece, mv)
                        };
                        return Some(ScoredMove { mv, score: 0, history });
                    }
                }
                Stage::TableMove => {
                    self.stage = Stage::GenerateNoisy;
                    let mv = self.table_move;
                    if let Some(piece) = pos.piece_at(mv.from())
                        && mv.is_some()
                    {
                        let history = if mv.is_noisy() {
                            history.capture_score(pos, piece, mv)
                        } else {
                            history.quiet_scorer(pos, previous, usize::MAX).score(piece, mv)
                        };
                        return Some(ScoredMove { mv, score: 0, history });
                    }
                }
                Stage::GenerateNoisy => {
                    let mut list = MoveList::new();
                    pos.generate_noisy(&mut list);
                    self.score_noisy(pos, &list, arena, history);
                    self.stage = Stage::GoodNoisy;
                }
                Stage::GoodNoisy => {
                    while let Some(best) = self.select(arena) {
                        let threshold =
                            self.threshold.unwrap_or(-best.score * params::order_slack() / 1024);
                        if pos.see_ge(best.mv, threshold, &SEE_VALUES) {
                            return Some(best);
                        }
                        arena[self.bad_end] = best;
                        self.bad_end += 1;
                    }
                    self.stage = Stage::GenerateQuiet;
                }
                Stage::GenerateQuiet => {
                    if self.quiets {
                        let mut list = MoveList::new();
                        pos.generate_quiet(&mut list);
                        self.score_quiet(pos, &list, arena, history, previous);
                    }
                    self.stage = Stage::Quiet;
                }
                Stage::Quiet => {
                    if self.quiets
                        && let Some(best) = self.select(arena)
                    {
                        return Some(best);
                    }
                    self.current = self.base;
                    self.end = if self.bad_noisy { self.bad_end } else { self.base };
                    self.stage = Stage::BadNoisy;
                }
                Stage::BadNoisy => {
                    if self.current < self.end {
                        self.current += 1;
                        return Some(arena[self.current - 1]);
                    }
                    self.stage = Stage::Done;
                }
                Stage::Done => return None,
            }
        }
    }

    /// Has the picker moved on to captures that lose material?
    pub fn in_bad_noisy(&self) -> bool {
        self.stage == Stage::BadNoisy
    }

    /// Takes the highest scored move out of `current..end`.
    #[inline(always)]
    fn select(&mut self, arena: &mut [ScoredMove]) -> Option<ScoredMove> {
        let candidates = &mut arena[self.current..self.end];
        let mut best = 0;
        let mut best_score = candidates.first()?.score;
        for (i, m) in candidates.iter().enumerate().skip(1) {
            if m.score > best_score {
                best = i;
                best_score = m.score;
            }
        }
        candidates.swap(0, best);
        self.current += 1;
        Some(candidates[0])
    }

    fn score_noisy(
        &mut self,
        pos: &Position,
        list: &MoveList,
        arena: &mut Vec<ScoredMove>,
        history: &History,
    ) {
        for &mv in list {
            if mv == self.table_move {
                continue;
            }
            let Some(piece) = pos.piece_at(mv.from()) else { continue };
            let victim = match pos.piece_at(mv.to()) {
                Some(victim) => SEE_VALUES[victim.kind().idx()],
                None if mv.is_en_passant() => SEE_VALUES[0],
                None => 0,
            };
            // Under-promotions are almost never right.
            let promotion = match mv.promoted() {
                Some(PieceType::Queen) => 900 * 16,
                Some(PieceType::Knight) => -2_000,
                Some(_) => -12_000,
                None => 0,
            };
            let history = history.capture_score(pos, piece, mv);
            let score = victim * params::order_victim() + promotion + history;
            arena.push(ScoredMove { mv, score, history });
        }
        self.current = self.base;
        self.end = arena.len();
    }

    fn score_quiet(
        &mut self,
        pos: &Position,
        list: &MoveList,
        arena: &mut Vec<ScoredMove>,
        history: &History,
        previous: &Previous,
    ) {
        let start = arena.len();
        let us = pos.turn();
        let checks = check_squares(pos);
        let danger = lesser_attacks(pos, !us);
        let scorer = history.quiet_scorer(pos, previous, self.ply);
        for &mv in list {
            if mv == self.table_move {
                continue;
            }
            let Some(piece) = pos.piece_at(mv.from()) else { continue };
            let kind = piece.kind().idx();
            let history = scorer.score(piece, mv);
            let mut score = history + scorer.low_score(mv);
            if checks[kind].has(mv.to()) && pos.see_ge(mv, -SEE_VALUES[0], &SEE_VALUES) {
                score += params::order_check();
            }
            // Leaving a square attacked by something cheaper is good, going to
            // one is bad.
            if danger[kind].any() {
                let value = [0, 6, 6, 9, 14, 0][kind];
                if danger[kind].has(mv.from()) {
                    score += value * params::order_escape();
                }
                if danger[kind].has(mv.to()) {
                    score -= value * params::order_danger();
                }
            }
            arena.push(ScoredMove { mv, score, history });
        }
        self.current = start;
        self.end = arena.len();
    }
}

/// For each kind of piece, the squares from which it would check the enemy king.
fn check_squares(pos: &Position) -> [Bitboard; 6] {
    let them = !pos.turn();
    let king = pos.king(them);
    let occ = pos.occupied();
    let diagonal = attacks::bishop(king, occ);
    let straight = attacks::rook(king, occ);
    [
        attacks::pawn(them, king),
        attacks::knight(king),
        diagonal,
        straight,
        diagonal | straight,
        Bitboard::EMPTY,
    ]
}

/// For each kind of piece, the squares where `by` attacks it with something
/// less valuable.
fn lesser_attacks(pos: &Position, by: Color) -> [Bitboard; 6] {
    let occ = pos.occupied();
    let pawns = attacks::pawns(by, pos.pieces(by, PieceType::Pawn));
    let mut minors = pawns;
    for sq in pos.pieces(by, PieceType::Knight) {
        minors |= attacks::knight(sq);
    }
    for sq in pos.pieces(by, PieceType::Bishop) {
        minors |= attacks::bishop(sq, occ);
    }
    let mut rooks = minors;
    for sq in pos.pieces(by, PieceType::Rook) {
        rooks |= attacks::rook(sq, occ);
    }
    [Bitboard::EMPTY, pawns, pawns, minors, rooks, Bitboard::EMPTY]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::NO_MOVE;

    /// Every legal move must come out exactly once, whatever the table move.
    #[test]
    fn all_moves_exactly_once() {
        let history = History::new();
        let previous = [NO_MOVE; 4];
        for fen in [
            ferrum_core::START_FEN,
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 b - - 3 1",
            "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
            "4k3/8/8/8/8/8/4r3/4K3 w - - 0 1",
        ] {
            let pos = Position::from_fen(fen).unwrap();
            let mut expected: Vec<u16> = pos.legal_moves().iter().map(|m| m.to_bits()).collect();
            expected.sort_unstable();
            let mut choices = vec![Move::NONE];
            choices.extend_from_slice(&pos.legal_moves());
            for table_move in choices {
                let mut arena = vec![ScoredMove { mv: Move::NONE, score: 7, history: 0 }];
                let mut picker = MovePicker::new(table_move, 0, &arena);
                let mut seen = Vec::new();
                while let Some(m) = picker.next(&pos, &mut arena, &history, &previous) {
                    seen.push(m.mv.to_bits());
                }
                if table_move.is_some() {
                    assert_eq!(seen[0], table_move.to_bits());
                }
                seen.sort_unstable();
                assert_eq!(seen, expected, "{fen} with {table_move}");
                picker.finish(&mut arena);
                assert_eq!(arena.len(), 1);
            }
        }
    }

    #[test]
    fn noisy_picker_only_returns_winning_captures() {
        let history = History::new();
        // Taking on d5 with the queen loses it; with the pawn it wins one.
        let pos = Position::from_fen("4k3/8/4p3/3p4/4P3/8/3Q4/4K3 w - - 0 1").unwrap();
        let mut arena = Vec::new();
        let mut picker = MovePicker::noisy(Move::NONE, 0, &arena);
        let mut seen = Vec::new();
        while let Some(m) = picker.next(&pos, &mut arena, &history, &[NO_MOVE; 4]) {
            seen.push(m.mv.to_string());
        }
        assert_eq!(seen, ["e4d5"]);
    }
}
