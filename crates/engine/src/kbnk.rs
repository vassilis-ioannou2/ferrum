//! King, bishop and knight against king, solved once and for all.
//!
//! This is the hardest of the endings against a bare king. It can take 33 moves, and on the
//! way there the king has to be let out of a corner again, which looks like a step back to
//! a search. But just as with a [single pawn](crate::kpk) there are so few positions that
//! all of them can be worked out: first the mates, and from there backwards one move at a
//! time. That takes less than a tenth of a second.

use ferrum_core::{Bitboard, Square, attacks};
use std::sync::OnceLock;

/// A piece gets lost, so nobody wins.
const NEVER: u8 = u8::MAX;

/// Where the stronger side has its three pieces. The bishop is on a dark square of the
/// lower half of the board, everything else is a mirror image.
#[derive(Clone, Copy)]
struct Pieces {
    king: Square,
    bishop: Square,
    knight: Square,
}

/// The number of half-moves until mate if both sides play their best, or nothing if the
/// lone king can take one of the pieces.
pub fn plies_to_mate(
    strong_to_move: bool,
    king: Square,
    bishop: Square,
    knight: Square,
    other: Square,
) -> Option<u8> {
    let lower = |sq: Square| if bishop.rank() > 3 { sq.flip_rank() } else { sq };
    let light = lower(bishop).is_light();
    let place = |sq: Square| if light { lower(sq).flip_file() } else { lower(sq) };
    let pieces = Pieces { king: place(king), bishop: place(bishop), knight: place(knight) };
    let plies = solution()[entry(strong_to_move, pieces.index(), place(other))];
    (plies != NEVER).then_some(plies)
}

/// The answers for all positions. Whoever asks first has to wait until they are worked out.
pub fn solution() -> &'static [u8] {
    static SOLUTION: OnceLock<Vec<u8>> = OnceLock::new();
    SOLUTION.get_or_init(solve)
}

fn entry(strong_to_move: bool, pieces: usize, other: Square) -> usize {
    (pieces * 64 + other.idx()) * 2 + usize::from(strong_to_move)
}

fn solve() -> Vec<u8> {
    // Squares of the lone king, for each arrangement of the other pieces: those where it is
    // not known to be lost, and those where it can go and is not known to be lost then.
    let mut open: Vec<Bitboard> = Pieces::all().map(Pieces::possible).collect();
    let mut escapes: Vec<Bitboard> = Pieces::all().map(Pieces::not_attacked).collect();

    let mut plies = vec![NEVER; entry(false, open.len(), Square::A1)];
    for distance in (0..NEVER).step_by(2) {
        // It is lost where it has to move and cannot escape, or take a piece.
        let mut lost: Vec<Bitboard> = Vec::with_capacity(open.len());
        for (index, (open, escapes)) in open.iter_mut().zip(&escapes).enumerate() {
            let now = *open & !around(*escapes);
            now.into_iter().for_each(|at| plies[entry(false, index, at)] = distance);
            *open ^= now;
            lost.push(now);
        }
        if lost.iter().all(|lost| lost.is_empty()) {
            break;
        }
        // Whoever can bring that about has won, so the king had better not go there.
        for (lost, pieces) in lost.into_iter().zip(Pieces::all()).filter(|(lost, _)| lost.any()) {
            pieces.steps(|before, in_the_way| {
                let (mut before, mut now) = (before, lost & !in_the_way);
                if before.bishop.rank() > 3 {
                    (before, now) = (before.turned(), Bitboard(now.0.reverse_bits()));
                }
                let index = before.index();
                now &= escapes[index];
                now.into_iter().for_each(|at| plies[entry(true, index, at)] = distance + 1);
                escapes[index] ^= now;
            });
        }
    }
    plies
}

impl Pieces {
    /// All arrangements in the order of their index, also those with two pieces on the same
    /// square.
    fn all() -> impl Iterator<Item = Pieces> {
        let bishops = Bitboard::DARK_SQUARES.into_iter().take(16);
        let kings = |bishop| Square::all().map(move |king| (bishop, king));
        bishops.flat_map(kings).flat_map(|(bishop, king)| {
            Square::all().map(move |knight| Pieces { king, bishop, knight })
        })
    }

    fn index(self) -> usize {
        // Of two neighbouring squares one is dark.
        (self.bishop.idx() / 2 * 64 + self.king.idx()) * 64 + self.knight.idx()
    }

    /// The same from the other side of the board.
    fn turned(self) -> Pieces {
        let turn = |sq: Square| sq.flip_file().flip_rank();
        Pieces { king: turn(self.king), bishop: turn(self.bishop), knight: turn(self.knight) }
    }

    fn squares(self) -> Bitboard {
        Bitboard::of(self.king).with(self.bishop).with(self.knight)
    }

    /// Where the lone king can go.
    fn not_attacked(self) -> Bitboard {
        let Pieces { king, bishop, knight } = self;
        // To step back does not take it out of the bishop's line.
        let line = attacks::bishop(bishop, Bitboard::of(king).with(knight));
        !(attacks::king(king) | attacks::knight(knight) | line)
    }

    /// Where the lone king can be if it is its turn. Stalemate is left out.
    fn possible(self) -> Bitboard {
        if self.squares().count() < 3 {
            return Bitboard::EMPTY;
        }
        let goals = self.not_attacked();
        !self.squares() & !attacks::king(self.king) & (!goals | around(goals))
    }

    /// Visits all arrangements from which this one can be reached in one move, together
    /// with the squares where the lone king would be in the way.
    fn steps(self, mut visit: impl FnMut(Pieces, Bitboard)) {
        let Pieces { king, bishop, knight } = self;
        let free = !self.squares();
        for from in attacks::king(king) & free {
            visit(Pieces { king: from, ..self }, Bitboard::of(from));
        }
        for from in attacks::knight(knight) & free {
            visit(Pieces { knight: from, ..self }, Bitboard::of(from));
        }
        for from in attacks::bishop(bishop, !free) & free {
            visit(Pieces { bishop: from, ..self }, attacks::between(from, bishop).with(from));
        }
    }
}

/// All squares next to one of these.
fn around(squares: Bitboard) -> Bitboard {
    let sideways = squares.east() | squares.west();
    let row = squares | sideways;
    sideways | row.north() | row.south()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum_core::{Color, Move, Piece, PieceType, Position, Setup};

    /// Only for positions with these four pieces.
    fn plies(pos: &Position) -> Option<u8> {
        let place = |kind| pos.kind(kind).first();
        let (bishop, knight) = (place(PieceType::Bishop), place(PieceType::Knight));
        let strong = pos.piece_at(bishop).unwrap().color();
        plies_to_mate(pos.turn() == strong, pos.king(strong), bishop, knight, pos.king(!strong))
    }

    /// The same, as it follows from what the rules of the game allow next.
    fn by_the_rules(pos: &Position) -> Option<u8> {
        let after = |mv: &Move| {
            let next = pos.after(*mv);
            if next.occupied().count() == 4 { plies(&next) } else { None }
        };
        let moves = pos.legal_moves();
        if pos.color(pos.turn()).many() {
            return moves.iter().filter_map(after).min().map(|plies| plies + 1);
        }
        if moves.is_empty() {
            return pos.in_check().then_some(0);
        }
        let replies: Option<Vec<u8>> = moves.iter().map(after).collect();
        replies?.into_iter().max().map(|plies| plies + 1)
    }

    #[test]
    fn every_result_follows_from_the_rules() {
        let (mut won, mut drawn) = (0, 0);
        // Positions from everywhere, with the bishop on any square and for both colours.
        for index in (0..1u64 << 26).step_by(8_191) {
            let square = |place: u32| Square::new((index >> (6 * place) & 63) as u8);
            let mut setup = Setup::from_fen("8/8/8/8/8/8/8/8 w - - 0 1").unwrap();
            let pieces = if index >> 24 & 1 == 0 { "KBNk" } else { "kbnK" };
            for (place, piece) in pieces.chars().enumerate() {
                setup.set(square(place as u32), Piece::from_letter(piece));
            }
            setup.turn = if index >> 25 & 1 == 0 { Color::White } else { Color::Black };
            let Ok(pos) = Position::from_setup(&setup) else { continue };
            if pos.occupied().count() == 4 {
                let plies = plies(&pos);
                assert_eq!(plies, by_the_rules(&pos), "{}", pos.fen());
                match plies {
                    Some(_) => won += 1,
                    None => drawn += 1,
                }
            }
        }
        assert!(won > 3_000 && drawn > 100, "{won} won, {drawn} drawn");
    }

    #[test]
    fn it_takes_up_to_33_moves() {
        let plies = solve();
        let longest = |strong_to_move: usize| {
            let known =
                plies.iter().skip(strong_to_move).step_by(2).filter(|plies| **plies != NEVER);
            known.max().copied()
        };
        assert_eq!((longest(0), longest(1)), (Some(66), Some(65)));
    }
}
