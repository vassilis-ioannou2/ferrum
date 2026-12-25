//! Fully legal move generation.

use crate::attacks;
use crate::bitboard::Bitboard;
use crate::moves::{Move, MoveList};
use crate::position::{Position, castling_rook};
use crate::types::{CastlingRights, Color, Piece, PieceType, Square};

const PROMOTIONS: [PieceType; 4] =
    [PieceType::Queen, PieceType::Knight, PieceType::Rook, PieceType::Bishop];

impl Position {
    /// Every legal move.
    pub fn generate_all(&self, list: &mut MoveList) {
        self.generate::<true, true>(list);
    }

    /// Legal captures and promotions.
    pub fn generate_noisy(&self, list: &mut MoveList) {
        self.generate::<true, false>(list);
    }

    /// Legal moves that are neither captures nor promotions.
    pub fn generate_quiet(&self, list: &mut MoveList) {
        self.generate::<false, true>(list);
    }

    fn generate<const NOISY: bool, const QUIET: bool>(&self, list: &mut MoveList) {
        let us = self.turn();
        let king = self.king(us);
        let occ = self.occupied();
        // Kings are never captured. That can only come up when the analysis
        // board plays a move out of turn, but it must not break anything.
        let victims = self.color(!us) & !self.kind(PieceType::King);
        let empty = !occ;

        let king_steps = attacks::king(king) & !self.threats();
        if NOISY {
            for to in king_steps & victims {
                list.push(Move::capture(king, to));
            }
        }
        if QUIET {
            for to in king_steps & empty {
                list.push(Move::quiet(king, to));
            }
        }

        let checkers = self.checkers();
        let allowed = if checkers.is_empty() {
            if QUIET {
                self.generate_castling(king, list);
            }
            Bitboard::ALL
        } else if checkers.many() {
            // Two attackers at once: only the king can get out.
            return;
        } else {
            attacks::between(king, checkers.first()) | checkers
        };

        self.generate_pawns::<NOISY, QUIET>(king, allowed, list);

        for kind in [PieceType::Knight, PieceType::Bishop, PieceType::Rook, PieceType::Queen] {
            for from in self.pieces(us, kind) {
                let mut targets = attacks::piece(kind, from, occ) & allowed;
                if self.pinned().has(from) {
                    targets &= attacks::line(king, from);
                }
                if NOISY {
                    for to in targets & victims {
                        list.push(Move::capture(from, to));
                    }
                }
                if QUIET {
                    for to in targets & empty {
                        list.push(Move::quiet(from, to));
                    }
                }
            }
        }
    }

    fn generate_castling(&self, king: Square, list: &mut MoveList) {
        let us = self.turn();
        for right in [CastlingRights::king_side(us), CastlingRights::queen_side(us)] {
            if self.castling().contains(right) {
                let to = Square::at(
                    if right == CastlingRights::king_side(us) { 6 } else { 2 },
                    king.rank(),
                );
                if self.castling_path_clear(king, to) {
                    list.push(Move::castle(king, to));
                }
            }
        }
    }

    /// Assumes the right to castle still exists and the king is not in check.
    #[inline]
    fn castling_path_clear(&self, king: Square, to: Square) -> bool {
        let (rook, passed) = castling_rook(to);
        (attacks::between(king, rook) & self.occupied()).is_empty()
            && !self.threats().has(passed)
            && !self.threats().has(to)
    }

    #[inline]
    fn generate_pawns<const NOISY: bool, const QUIET: bool>(
        &self,
        king: Square,
        allowed: Bitboard,
        list: &mut MoveList,
    ) {
        let us = self.turn();
        let pawns = self.pieces(us, PieceType::Pawn);
        let empty = !self.occupied();
        let victims = self.color(!us) & !self.kind(PieceType::King);
        let (last_rank, third_rank, up) = match us {
            Color::White => (Bitboard::RANK_8, Bitboard::rank(2), 8i8),
            Color::Black => (Bitboard::RANK_1, Bitboard::rank(5), -8i8),
        };
        let back = |to: Square, step: i8| Square::new((to.raw() as i8 - step) as u8);
        // A pinned pawn may still move along the pin.
        let free = |from: Square, to: Square| {
            !self.pinned().has(from) || attacks::line(king, from).has(to)
        };

        let pushed = pawns.forward(us) & empty;
        if QUIET {
            for to in pushed & allowed & !last_rank {
                let from = back(to, up);
                if free(from, to) {
                    list.push(Move::quiet(from, to));
                }
            }
            for to in (pushed & third_rank).forward(us) & empty & allowed {
                let from = back(to, 2 * up);
                if free(from, to) {
                    list.push(Move::double_push(from, to));
                }
            }
        }
        if NOISY {
            for to in pushed & allowed & last_rank {
                let from = back(to, up);
                if free(from, to) {
                    for kind in PROMOTIONS {
                        list.push(Move::promotion(from, to, kind, false));
                    }
                }
            }
            let advanced = pawns.forward(us);
            for (targets, step) in [(advanced.west(), up - 1), (advanced.east(), up + 1)] {
                for to in targets & victims & allowed {
                    let from = back(to, step);
                    if !free(from, to) {
                        continue;
                    }
                    if last_rank.has(to) {
                        for kind in PROMOTIONS {
                            list.push(Move::promotion(from, to, kind, true));
                        }
                    } else {
                        list.push(Move::capture(from, to));
                    }
                }
            }
            if let Some(to) = self.en_passant() {
                for from in attacks::pawn(!us, to) & pawns {
                    if self.en_passant_keeps_king_safe(from, to) {
                        list.push(Move::en_passant(from, to));
                    }
                }
            }
        }
    }

    /// Is this arbitrary encoding a legal move here? Accepts any bit pattern,
    /// including stale or corrupted transposition table entries.
    pub fn is_legal(&self, mv: Move) -> bool {
        let us = self.turn();
        let (from, to) = (mv.from(), mv.to());
        let Some(piece) = self.piece_at(from) else { return false };
        // Kinds 6 and 7 are unassigned.
        if mv.is_none() || mv.to_bits() >> 13 == 3 || from == to || piece.color() != us {
            return false;
        }
        let king = self.king(us);

        if mv.is_castle() {
            let right = if to.file() == 6 {
                CastlingRights::king_side(us)
            } else {
                CastlingRights::queen_side(us)
            };
            return piece.kind() == PieceType::King
                && self.castling().contains(right)
                && to == Square::at(if to.file() == 6 { 6 } else { 2 }, from.rank())
                && mv == Move::castle(from, to)
                && !self.in_check()
                && self.castling_path_clear(from, to);
        }

        if mv.is_en_passant() {
            return piece.kind() == PieceType::Pawn
                && self.en_passant() == Some(to)
                && attacks::pawn(us, from).has(to)
                && self.en_passant_keeps_king_safe(from, to);
        }

        // The capture flag must agree with what is on the target square.
        match self.piece_at(to) {
            Some(victim) => {
                if !mv.is_capture() || victim.color() == us || victim.kind() == PieceType::King {
                    return false;
                }
            }
            None if mv.is_capture() => return false,
            None => {}
        }

        if piece.kind() == PieceType::Pawn {
            let last_rank = if us.is_white() { 7 } else { 0 };
            if mv.is_promotion() != (to.rank() == last_rank) {
                return false;
            }
            let reachable = if mv.is_capture() {
                attacks::pawn(us, from).has(to)
            } else {
                let start_rank = if us.is_white() { 1 } else { 6 };
                match from.forward(us) {
                    Some(one) if mv.is_double_push() => {
                        from.rank() == start_rank
                            && self.piece_at(one).is_none()
                            && one.forward(us) == Some(to)
                    }
                    one => one == Some(to),
                }
            };
            if !reachable {
                return false;
            }
        } else {
            if mv != Move::quiet(from, to) && mv != Move::capture(from, to) {
                return false;
            }
            if !attacks::piece(piece.kind(), from, self.occupied()).has(to) {
                return false;
            }
            if piece.kind() == PieceType::King {
                return !self.threats().has(to);
            }
        }

        let checkers = self.checkers();
        if checkers.any()
            && (checkers.many() || !(attacks::between(king, checkers.first()) | checkers).has(to))
        {
            return false;
        }
        !self.pinned().has(from) || attacks::line(king, from).has(to)
    }

    /// The piece `color` has on `sq`, if any.
    pub fn piece_of(&self, color: Color, sq: Square) -> Option<Piece> {
        self.piece_at(sq).filter(|p| p.color() == color)
    }
}

/// Counts the leaf nodes of the legal move tree.
pub fn perft(pos: &Position, depth: u32) -> u64 {
    if depth == 0 {
        return 1;
    }
    let moves = pos.legal_moves();
    if depth == 1 {
        return moves.len() as u64;
    }
    moves.iter().map(|mv| perft(&pos.after(*mv), depth - 1)).sum()
}

/// [`perft`] split up by root move.
pub fn perft_divide(pos: &Position, depth: u32) -> Vec<(Move, u64)> {
    pos.legal_moves()
        .iter()
        .map(|mv| (*mv, perft(&pos.after(*mv), depth.saturating_sub(1))))
        .collect()
}
