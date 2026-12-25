//! King and pawn against king, solved once and for all.
//!
//! Whether this ending is won often depends on a single tempo, which no evaluation can
//! see. But there are so few positions that all of them can be worked out: first those
//! where the result shows at once, and from there backwards to all others. That takes a
//! few milliseconds.

use ferrum_core::{Bitboard, Color, Square, attacks};
use std::sync::OnceLock;

/// The pawn is on one of the files a to d, everything else is a mirror image. It is
/// White's.
const PAWN_SQUARES: usize = 4 * 6;
const POSITIONS: usize = PAWN_SQUARES * 64 * 64 * 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Unknown,
    Draw,
    Won,
}

#[derive(Clone, Copy)]
struct Ending {
    white_to_move: bool,
    king: Square,
    pawn: Square,
    /// The lone king.
    other: Square,
}

/// Does the side with the pawn win?
pub fn is_won(strong: Color, turn: Color, king: Square, pawn: Square, other: Square) -> bool {
    let mirrored = pawn.file() > 3;
    let place = |sq: Square| {
        let sq = sq.relative_to(strong);
        if mirrored { sq.flip_file() } else { sq }
    };
    let (king, pawn, other) = (place(king), place(pawn), place(other));
    let at = Ending { white_to_move: turn == strong, king, pawn, other }.index();
    solution()[at / 64] >> (at % 64) & 1 != 0
}

/// The answers for all positions. Whoever asks first has to wait until they are worked out.
pub fn solution() -> &'static [u64] {
    static SOLUTION: OnceLock<Vec<u64>> = OnceLock::new();
    SOLUTION.get_or_init(solve)
}

impl Ending {
    fn index(self) -> usize {
        let pawn = (self.pawn.idx() - 8) / 8 * 4 + self.pawn.idx() % 8;
        ((pawn * 64 + self.king.idx()) * 64 + self.other.idx()) * 2
            + usize::from(self.white_to_move)
    }

    fn at(index: usize) -> Ending {
        let square = |index: usize| Square::new((index % 64) as u8);
        let pawn = index / (64 * 64 * 2);
        Ending {
            white_to_move: index % 2 == 1,
            king: square(index / 128),
            pawn: square(8 + pawn / 4 * 8 + pawn % 4),
            other: square(index / 2),
        }
    }

    /// Where the lone king can go.
    fn escapes(self) -> Bitboard {
        attacks::king(self.other)
            & !attacks::king(self.king)
            & !attacks::pawn(Color::White, self.pawn)
    }

    /// The result, if it can be seen without knowing any other position. What cannot
    /// happen counts as a draw; nobody will ask.
    fn at_once(self) -> State {
        let Ending { white_to_move, king, pawn, other } = self;
        let near = attacks::king(king);
        let attacked = attacks::pawn(Color::White, pawn).has(other);
        if king == pawn || other == pawn || king == other || near.has(other) {
            return State::Draw;
        }
        if white_to_move {
            let goal = Square::new(pawn.raw() + 8);
            let promotes = goal.rank() == 7 && goal != king && goal != other;
            return match attacks::king(other).has(goal) && !near.has(goal) {
                _ if attacked => State::Draw,
                false if promotes => State::Won,
                _ => State::Unknown,
            };
        }
        let escapes = self.escapes();
        // Stalemate, or the pawn is lost. A pawn and a king cannot give mate.
        if escapes.is_empty() || escapes.has(pawn) { State::Draw } else { State::Unknown }
    }

    /// The result, as far as it follows from the positions that can come next.
    fn deduce(self, known: &[State]) -> State {
        let Ending { white_to_move, king, pawn, other } = self;
        // What the side to move hopes for, and what is left without that.
        let (best, worst) = match white_to_move {
            true => (State::Won, State::Draw),
            false => (State::Draw, State::Won),
        };
        let mut result = worst;
        let mut consider = |next: Ending| {
            let state = known[Ending { white_to_move: !white_to_move, ..next }.index()];
            if state == best || state == State::Unknown && result == worst {
                result = state;
            }
        };
        if !white_to_move {
            self.escapes().into_iter().for_each(|to| consider(Ending { other: to, ..self }));
            return result;
        }
        let moves = attacks::king(king) & !attacks::king(other) & !Bitboard::of(pawn);
        moves.into_iter().for_each(|to| consider(Ending { king: to, ..self }));
        // From the last rank but one it can only promote, which has been seen to.
        let steps = match pawn.rank() {
            1 => 2,
            6 => 0,
            _ => 1,
        };
        for step in 1..=steps {
            let to = Square::new(pawn.raw() + 8 * step);
            if to == king || to == other {
                break;
            }
            consider(Ending { pawn: to, ..self });
        }
        result
    }
}

fn solve() -> Vec<u64> {
    let mut known: Vec<State> = (0..POSITIONS).map(|index| Ending::at(index).at_once()).collect();
    loop {
        let mut progress = false;
        for index in 0..POSITIONS {
            if known[index] == State::Unknown {
                known[index] = Ending::at(index).deduce(&known);
                progress |= known[index] != State::Unknown;
            }
        }
        if !progress {
            break;
        }
    }
    // Where there is no way to win, it is a draw.
    let bits = |states: &[State]| {
        let won = states.iter().enumerate().filter(|(_, state)| **state == State::Won);
        won.fold(0, |bits, (i, _)| bits | 1u64 << i)
    };
    known.chunks(64).map(bits).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum_core::{Move, Piece, PieceType, Position, Setup};

    /// Only for positions with a single pawn.
    fn won(pos: &Position) -> bool {
        let pawn = pos.kind(PieceType::Pawn).first();
        let strong = pos.piece_at(pawn).unwrap().color();
        is_won(strong, pos.turn(), pos.king(strong), pawn, pos.king(!strong))
    }

    #[test]
    fn textbook_positions() {
        for (fen, expected) in [
            // The king is in front of its pawn and on the sixth rank.
            ("4k3/8/4K3/4P3/8/8/8/8 w - - 0 1", true),
            ("4k3/8/4K3/4P3/8/8/8/8 b - - 0 1", true),
            // Whoever has the opposition gets what they want.
            ("8/8/8/4k3/8/4K3/4P3/8 b - - 0 1", true),
            ("8/8/8/4k3/8/4K3/4P3/8 w - - 0 1", false),
            ("4k3/8/8/4K3/4P3/8/8/8 w - - 0 1", true),
            // Behind its pawn it is too late.
            ("8/8/8/8/4k3/8/4P3/4K3 w - - 0 1", false),
            ("3k4/3P4/3K4/8/8/8/8/8 b - - 0 1", false),
            ("3k4/3P4/3K4/8/8/8/8/8 w - - 0 1", true),
            ("3k4/8/3KP3/8/8/8/8/8 b - - 0 1", true),
            // A pawn at the edge is not enough if the king gets into the corner.
            ("k7/8/8/PK6/8/8/8/8 w - - 0 1", false),
            ("7k/8/7K/7P/8/8/8/8 w - - 0 1", false),
            // The king is too slow.
            ("8/8/8/8/k7/8/7P/K7 w - - 0 1", true),
            // The same for Black.
            ("8/4p3/4k3/8/4K3/8/8/8 w - - 0 1", true),
            ("8/4p3/4k3/8/4K3/8/8/8 b - - 0 1", false),
        ] {
            assert_eq!(won(&Position::from_fen(fen).unwrap()), expected, "{fen}");
        }
    }

    /// Whether the result fits what the rules of the game allow next.
    fn agrees_with_the_rules(pos: &Position) -> bool {
        let strong_to_move = pos.color(pos.turn()).many();
        let leads_to_a_win = |mv: &Move| {
            let next = pos.after(*mv);
            if mv.is_promotion() {
                // The new queen must not be taken at once.
                return next.legal_moves().iter().all(|reply| reply.to() != mv.to());
            }
            next.kind(PieceType::Pawn).any() && won(&next)
        };
        let moves = pos.legal_moves();
        let expected = match strong_to_move {
            true => moves.iter().any(leads_to_a_win),
            false => !moves.is_empty() && moves.iter().all(leads_to_a_win),
        };
        won(pos) == expected
    }

    #[test]
    fn every_result_follows_from_the_rules() {
        let mut checked = 0;
        for index in (0..POSITIONS).step_by(61) {
            let Ending { white_to_move, king, pawn, other } = Ending::at(index);
            assert_eq!(Ending::at(index).index(), index);
            let mut setup = Setup::from_fen("8/8/8/8/8/8/8/8 w - - 0 1").unwrap();
            if king == pawn || king == other || pawn == other {
                continue;
            }
            for (sq, piece) in [(king, 'K'), (pawn, 'P'), (other, 'k')] {
                setup.set(sq, Piece::from_letter(piece));
            }
            setup.turn = if white_to_move { Color::White } else { Color::Black };
            if let Ok(pos) = Position::from_setup(&setup) {
                assert!(agrees_with_the_rules(&pos), "{}", pos.fen());
                checked += 1;
            }
        }
        assert!(checked > 2000, "{checked}");
    }
}
