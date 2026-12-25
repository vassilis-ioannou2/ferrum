//! Exact knowledge about endings against a bare king.
//!
//! The network is good at judging who is better, but mating a lone king takes
//! a plan over many moves, which it has seen too rarely to learn. What has to
//! happen is well known, however: drive the king to the edge, in the case of
//! bishop and knights to the right corner, and bring the own king closer. With
//! only a bishop and a knight that is still not enough, so this ending is [solved
//! exactly](crate::kbnk).
//!
//! The network also does not know that some endings with an extra piece cannot be won at
//! all.

use crate::movepick::SEE_VALUES;
use crate::{kbnk, kpk};
use ferrum_core::{Bitboard, Color, Move, PieceType, Position, Square};
use std::sync::Once;

/// Clearly more than any advantage that still has to be turned into a win.
const WON: i32 = 1_500;
/// The pawn will become a queen. That is worth less than having one.
const PAWN_WINS: i32 = 800;

/// Works out the solved endings in the background. With little time left, a search that
/// meets one of them first and has to do it could lose the game.
pub fn prepare() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // If there cannot be another thread, the first search that needs them does it.
        let _ = std::thread::Builder::new().name("endings".into()).spawn(|| {
            kpk::solution();
            kbnk::solution();
        });
    });
}

#[inline(always)]
fn is_bare(pos: &Position, color: Color) -> bool {
    (pos.color(color) & !pos.kind(PieceType::King)).is_empty()
}

/// What the position is worth in centipawns for the side to move, if one side has
/// nothing but its king and the result is certain.
#[inline(always)]
pub fn probe(pos: &Position) -> Option<i32> {
    if is_bare(pos, Color::White) || is_bare(pos, Color::Black) { known(pos) } else { None }
}

#[cold]
#[inline(never)]
fn known(pos: &Position) -> Option<i32> {
    let strong = if is_bare(pos, Color::White) { Color::Black } else { Color::White };
    let value = match pos.kind(PieceType::Pawn).any() {
        true => with_pawns(pos, strong)?,
        false => without_pawns(pos, strong),
    };
    Some(if pos.turn() == strong { value } else { -value })
}

fn with_pawns(pos: &Position, strong: Color) -> Option<i32> {
    let (pawns, bishops) = (pos.kind(PieceType::Pawn), pos.kind(PieceType::Bishop));
    let (king, other) = (pos.king(strong), pos.king(!strong));
    if !(pos.color(strong) & !pawns & !bishops & !Bitboard::of(king)).is_empty() {
        return None;
    }
    if let Some(pawn) = pawns.single().filter(|_| bishops.is_empty()) {
        let won = kpk::is_won(strong, pos.turn(), king, pawn, other);
        let rank = i32::from(pawn.relative_to(strong).rank());
        return Some(if won { PAWN_WINS + 30 * rank } else { 0 });
    }
    // All pawns are on the same edge of the board, and no bishop can drive the king out
    // of the corner they are heading for.
    let corner = match (pawns & !Bitboard::FILE_A, pawns & !Bitboard::FILE_H) {
        (Bitboard::EMPTY, _) => Square::A8,
        (_, Bitboard::EMPTY) => Square::H8,
        _ => return None,
    };
    let corner = corner.relative_to(strong);
    let colour = if corner.is_light() { Bitboard::LIGHT_SQUARES } else { Bitboard::DARK_SQUARES };
    ((bishops & colour).is_empty() && other.distance(corner) <= 1).then_some(0)
}

fn without_pawns(pos: &Position, strong: Color) -> i32 {
    let pieces = |kind| pos.pieces(strong, kind);
    let (knights, bishops) = (pieces(PieceType::Knight), pieces(PieceType::Bishop));
    let heavy = pieces(PieceType::Rook) | pieces(PieceType::Queen);
    let on_light = bishops.into_iter().filter(|sq| sq.is_light()).count() as u32;
    let both_colours = on_light > 0 && on_light < bishops.count();
    if pos.occupied().count() == 4 && bishops.any() && knights.any() {
        return plies_to_mate(pos).map_or(0, |plies| WON + 10 * (100 - i32::from(plies)));
    }

    let minors_win = both_colours || bishops.any() && knights.any() || knights.count() >= 3;
    if heavy.is_empty() && !minors_win {
        // Two knights cannot force mate.
        return 0;
    }

    let king = pos.king(!strong);
    let place = if heavy.is_empty() && !both_colours && bishops.any() {
        corner_distance(king, on_light > 0)
    } else {
        centre_distance(king)
    };
    let closeness = 7 - i32::from(king.distance(pos.king(strong)));
    let material: i32 = PieceType::ALL
        .into_iter()
        .map(|kind| SEE_VALUES[kind.idx()] * pieces(kind).count() as i32)
        .sum();
    WON + material / 2 + 40 * place + 15 * closeness
}

/// The number of half-moves until mate if both sides play their best, for endings that are
/// solved. If it is odd, the side to move gives mate, otherwise it gets mated.
#[inline(always)]
pub fn plies_to_mate(pos: &Position) -> Option<u8> {
    if pos.occupied().count() == 4 { with_bishop_and_knight(pos) } else { None }
}

#[cold]
#[inline(never)]
fn with_bishop_and_knight(pos: &Position) -> Option<u8> {
    let bishop = pos.kind(PieceType::Bishop).single()?;
    let knight = pos.kind(PieceType::Knight).single()?;
    let strong = pos.piece_at(bishop)?.color();
    if !pos.color(strong).has(knight) {
        return None;
    }
    let (king, other) = (pos.king(strong), pos.king(!strong));
    kbnk::plies_to_mate(pos.turn() == strong, king, bishop, knight, other)
}

/// All moves until mate in such an ending.
pub fn mating_line(pos: &Position) -> Vec<Move> {
    let mut pos = *pos;
    let mut line = Vec::new();
    while let Some(plies @ 1..) = plies_to_mate(&pos) {
        let is_best = |mv: &&Move| plies_to_mate(&pos.after(**mv)) == Some(plies - 1);
        let mv = *pos.legal_moves().iter().find(is_best).expect("one of them is the best");
        pos.play(mv);
        line.push(mv);
    }
    line
}

/// 0 in the centre, 6 in the corners.
fn centre_distance(sq: Square) -> i32 {
    let from_centre = |x: u8| i32::from(if x < 4 { 3 - x } else { x - 4 });
    from_centre(sq.file()) + from_centre(sq.rank())
}

/// 7 in the two corners of one colour, falling to 0 on the diagonal between the
/// other two. A bishop and knights mate most easily in a corner that the bishop
/// controls.
fn corner_distance(sq: Square, light: bool) -> i32 {
    // a1 and h8 are dark.
    let sq = if light { sq.flip_file() } else { sq };
    (7 - i32::from(sq.file()) - i32::from(sq.rank())).abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(fen: &str) -> Option<i32> {
        probe(&Position::from_fen(fen).unwrap())
    }

    #[test]
    fn applies_only_to_bare_kings() {
        assert_eq!(eval(ferrum_core::START_FEN), None);
        assert_eq!(eval("4k3/8/8/8/8/8/4P3/4K2R w - - 0 1"), None);
        assert_eq!(eval("4k2n/8/8/8/8/8/8/4K2R w - - 0 1"), None);
        assert!(eval("4k3/8/8/8/8/8/8/4K2R w - - 0 1").unwrap() > 1_000);
        assert!(eval("4k3/8/8/8/8/8/8/4K2R b - - 0 1").unwrap() < -1_000);
        assert!(eval("4k2r/8/8/8/8/8/8/4K3 b - - 0 1").unwrap() > 1_000);
    }

    #[test]
    fn knows_what_wins() {
        for won in ["Q", "R", "BN", "NNN", "QN"] {
            let fen = format!("4k3/8/8/8/8/{won}{}/8/4K3 w - - 0 1", 8 - won.len());
            assert!(eval(&fen).unwrap() > 1_000, "{won}");
        }
        // Bishops on different colours win, on the same colour they do not.
        assert!(eval("4k3/8/8/8/8/8/8/2B1KB2 w - - 0 1").unwrap() > 1_000);
        assert_eq!(eval("4k3/8/8/8/8/8/8/B1B1K3 w - - 0 1"), Some(0));
        assert_eq!(eval("4k3/8/8/8/8/8/8/1NN1K3 w - - 0 1"), Some(0));
    }

    #[test]
    fn some_pawns_at_the_edge_do_not_win() {
        // The bishop cannot control h8.
        assert_eq!(eval("7k/8/8/6KP/8/3B4/8/8 w - - 0 1"), Some(0));
        assert_eq!(eval("8/6k1/8/5BKP/7P/8/8/8 b - - 0 1"), Some(0));
        assert_eq!(eval("8/8/8/2b5/p1k5/8/1K6/8 w - - 0 1"), None, "this one can");
        assert_eq!(eval("8/8/8/3b4/p1k5/8/1K6/8 w - - 0 1"), Some(0));
        // The king is not there yet.
        assert_eq!(eval("5k2/8/8/6KP/8/3B4/8/8 w - - 0 1"), None);
        // It would have to be in two corners.
        assert_eq!(eval("7k/8/8/6KP/P7/3B4/8/8 w - - 0 1"), None);
        // Without a bishop it does not matter how many there are.
        assert_eq!(eval("1k6/8/P7/P1K5/8/8/8/8 w - - 0 1"), Some(0));
        // A single pawn anywhere, for either side.
        assert_eq!(eval("8/8/8/4k3/8/4K3/4P3/8 w - - 0 1"), Some(0));
        assert!(eval("8/8/8/4k3/8/4K3/4P3/8 b - - 0 1").unwrap() < -500);
        assert!(eval("8/4p3/4k3/8/4K3/8/8/8 w - - 0 1").unwrap() < -500);
        // To have a queen is better than to get one.
        let queen = eval("4k3/8/8/8/8/8/8/4K2Q w - - 0 1");
        assert!(eval("8/1P6/8/8/8/8/6k1/K7 w - - 0 1") < queen);
    }

    #[test]
    fn drives_the_king_the_right_way() {
        // To the edge and away from the centre.
        let rook = |king: &str| eval(&format!("{king} w - - 0 1")).unwrap();
        assert!(rook("7k/8/8/8/8/8/8/R3K3") > rook("8/8/3k4/8/8/8/8/R3K3"));
        // The bishop on c1 is dark, so the corners a1 and h8 are the right ones.
        assert!(eval("7k/8/8/8/8/8/8/1NB1K3 w - - 0 1") > eval("k7/8/8/8/8/8/8/1NB1K3 w - - 0 1"));
        assert_eq!(corner_distance(Square::A1, false), 7);
        assert_eq!(corner_distance(Square::A8, true), 7);
        assert_eq!(corner_distance(Square::H1, false), 0);
    }

    #[test]
    fn knows_the_way_to_mate() {
        // The king has to be driven from the wrong corner to the right one.
        let mut pos = Position::from_fen("7k/8/8/8/8/8/8/K1B1N3 w - - 0 1").unwrap();
        let line = mating_line(&pos);
        assert_eq!(plies_to_mate(&pos).map(usize::from), Some(line.len()));
        assert!(line.len() > 40, "{}", line.len());
        line.iter().for_each(|mv| pos.play(*mv));
        assert!(pos.in_check() && pos.legal_moves().is_empty());
        for nothing in ["7k/8/8/8/8/8/8/K1B1B3 w - - 0 1", "7k/8/8/8/8/8/8/K1B1n3 w - - 0 1"] {
            assert_eq!(plies_to_mate(&Position::from_fen(nothing).unwrap()), None);
        }
    }
}
