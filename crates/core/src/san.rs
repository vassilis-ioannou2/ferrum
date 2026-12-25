//! Standard algebraic notation.

use crate::moves::Move;
use crate::position::Position;
use crate::types::{PieceType, Square};
use std::fmt;

/// Why a move in algebraic notation was rejected.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SanError {
    /// Not recognisable as a move at all.
    Syntax(String),
    /// Well-formed, but no such move exists in the position.
    Illegal(String),
    /// Several pieces could make this move.
    Ambiguous(String),
}

impl fmt::Display for SanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SanError::Syntax(s) => write!(f, "'{s}' is not a chess move"),
            SanError::Illegal(s) => write!(f, "'{s}' is not a legal move here"),
            SanError::Ambiguous(s) => write!(f, "'{s}' is ambiguous: several pieces can do that"),
        }
    }
}

impl std::error::Error for SanError {}

impl Position {
    /// Formats a legal move, including the check or mate suffix.
    pub fn san(&self, mv: Move) -> String {
        let mut out = String::with_capacity(8);
        let (from, to) = (mv.from(), mv.to());
        let kind = self.piece_at(from).map_or(PieceType::Pawn, |p| p.kind());

        if mv.is_castle() {
            out.push_str(if to.file() == 6 { "O-O" } else { "O-O-O" });
        } else if kind == PieceType::Pawn {
            if mv.is_capture() {
                out.push(from.file_char());
                out.push('x');
            }
            out.push_str(&to.to_string());
            if let Some(piece) = mv.promoted() {
                out.push('=');
                out.push(piece.letter());
            }
        } else {
            out.push(kind.letter());
            let mut rivals = 0;
            let mut same_file = false;
            let mut same_rank = false;
            for other in &self.legal_moves() {
                let sq = other.from();
                if other.to() == to
                    && sq != from
                    && self.piece_at(sq).is_some_and(|p| p.kind() == kind)
                {
                    rivals += 1;
                    same_file |= sq.file() == from.file();
                    same_rank |= sq.rank() == from.rank();
                }
            }
            if rivals > 0 {
                if !same_file || same_rank {
                    out.push(from.file_char());
                }
                if same_file {
                    out.push(from.rank_char());
                }
            }
            if mv.is_capture() {
                out.push('x');
            }
            out.push_str(&to.to_string());
        }

        let next = self.after(mv);
        if next.in_check() {
            out.push(if next.legal_moves().is_empty() { '#' } else { '+' });
        }
        out
    }

    /// Reads a move in algebraic notation. Tolerates the usual deviations:
    /// zeros in castling, missing `x`, `=` or check marks, superfluous
    /// disambiguation, figurines and plain coordinates.
    pub fn parse_san(&self, text: &str) -> Result<Move, SanError> {
        let syntax = || SanError::Syntax(text.to_string());
        let trimmed = text.trim().trim_end_matches(['+', '#', '!', '?']);
        let trimmed = trimmed.strip_suffix("e.p.").unwrap_or(trimmed);
        if trimmed.is_empty() || trimmed.len() > 24 {
            return Err(syntax());
        }

        let castle: String =
            trimmed.chars().map(|c| if c == '0' || c == 'o' { 'O' } else { c }).collect();
        let wing = match castle.as_str() {
            "O-O" | "OO" => Some(6),
            "O-O-O" | "OOO" => Some(2),
            _ => None,
        };
        let moves = self.legal_moves();
        if let Some(file) = wing {
            return moves
                .iter()
                .copied()
                .find(|mv| mv.is_castle() && mv.to().file() == file)
                .ok_or_else(|| SanError::Illegal(text.to_string()));
        }

        let mut chars = trimmed.chars().peekable();
        let mut kind = PieceType::Pawn;
        let mut explicit_kind = false;
        if let Some(found) = chars.peek().and_then(|c| leading_piece(*c)) {
            kind = found;
            explicit_kind = true;
            chars.next();
        }

        // Collect file and rank hints; the last complete pair is the target.
        let mut coords: Vec<char> = Vec::with_capacity(4);
        let mut promotion = None;
        for c in chars {
            match c {
                'a'..='h' | '1'..='8' if promotion.is_none() => coords.push(c),
                'x' | '-' | ':' | '=' | '/' | '(' | ')' => {}
                _ => match PieceType::from_letter(c).or_else(|| figurine(c)) {
                    Some(PieceType::Pawn | PieceType::King) | None => return Err(syntax()),
                    piece if promotion.is_none() => promotion = piece,
                    _ => return Err(syntax()),
                },
            }
        }
        let to: Square = match coords.as_slice() {
            [.., f @ 'a'..='h', r @ '1'..='8'] => Square::at(*f as u8 - b'a', *r as u8 - b'1'),
            _ => return Err(syntax()),
        };
        let hints = &coords[..coords.len() - 2];
        if hints.len() > 2 {
            return Err(syntax());
        }
        let matches_hints = |sq: Square| {
            hints.iter().all(|c| match c {
                'a'..='h' => sq.file_char() == *c,
                _ => sq.rank_char() == *c,
            })
        };

        let candidates = |kind: Option<PieceType>| -> Vec<Move> {
            moves
                .iter()
                .copied()
                .filter(|mv| {
                    mv.to() == to
                        && matches_hints(mv.from())
                        && (kind.is_none() || self.piece_at(mv.from()).map(|p| p.kind()) == kind)
                        && match mv.promoted() {
                            Some(piece) => piece == promotion.unwrap_or(PieceType::Queen),
                            None => promotion.is_none(),
                        }
                })
                .collect()
        };
        let mut found = candidates(Some(kind));
        if found.is_empty() && !explicit_kind && hints.len() == 2 {
            // Plain coordinates such as g1f3 do not name the piece.
            found = candidates(None);
        }
        match found.as_slice() {
            [mv] => Ok(*mv),
            [] => Err(SanError::Illegal(text.to_string())),
            _ => Err(SanError::Ambiguous(text.to_string())),
        }
    }
}

fn leading_piece(c: char) -> Option<PieceType> {
    match c {
        'P' | 'N' | 'B' | 'R' | 'Q' | 'K' => PieceType::from_letter(c),
        // Lower-case letters that cannot be files.
        'n' | 'r' | 'q' | 'k' | 'p' => PieceType::from_letter(c),
        _ => figurine(c),
    }
}

fn figurine(c: char) -> Option<PieceType> {
    Some(match c {
        '♔' | '♚' => PieceType::King,
        '♕' | '♛' => PieceType::Queen,
        '♖' | '♜' => PieceType::Rook,
        '♗' | '♝' => PieceType::Bishop,
        '♘' | '♞' => PieceType::Knight,
        '♙' | '♟' => PieceType::Pawn,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(fen: &str) -> Position {
        Position::from_fen(fen).unwrap()
    }

    #[test]
    fn writes_disambiguation_only_when_needed() {
        // Two knights reach d2 from different files, two rooks share a file.
        let p = pos("4k3/8/8/8/8/5N2/8/RN2K2R w KQ - 0 1");
        assert_eq!(p.san(p.parse_uci("b1d2").unwrap()), "Nbd2");
        assert_eq!(p.san(p.parse_uci("f3d2").unwrap()), "Nfd2");
        assert_eq!(p.san(p.parse_uci("b1c3").unwrap()), "Nc3");
        assert_eq!(p.san(p.parse_uci("e1g1").unwrap()), "O-O");
        let p = pos("7k/8/8/R7/8/8/8/R3K3 w Q - 0 1");
        assert_eq!(p.san(p.parse_uci("a1a3").unwrap()), "R1a3");
        assert_eq!(p.san(p.parse_uci("a5a3").unwrap()), "R5a3");
        assert_eq!(p.san(p.parse_uci("e1c1").unwrap()), "O-O-O");
        // Three queens need both coordinates for the corner piece.
        let p = pos("6k1/8/8/8/4Q2Q/8/8/K6Q w - - 0 1");
        assert_eq!(p.san(p.parse_uci("h4e1").unwrap()), "Qh4e1");
        // A pinned rival does not count.
        let p = pos("4k3/4r3/8/8/8/8/4N3/1N2K3 w - - 0 1");
        assert_eq!(p.san(p.parse_uci("b1c3").unwrap()), "Nc3");
    }

    #[test]
    fn writes_checks_mates_and_promotions() {
        let p = pos("rnbqkbnr/pppp1ppp/8/4p3/6P1/5P2/PPPPP2P/RNBQKBNR b KQkq - 0 2");
        assert_eq!(p.san(p.parse_uci("d8h4").unwrap()), "Qh4#");
        let p = pos("3r3k/4P3/8/8/8/8/8/4K3 w - - 0 1");
        assert_eq!(p.san(p.parse_uci("e7d8q").unwrap()), "exd8=Q+");
        assert_eq!(p.san(p.parse_uci("e7e8n").unwrap()), "e8=N");
    }

    #[test]
    fn reads_common_variants() {
        let p = pos("r3k2r/pppq1ppp/2npbn2/2b1p3/2B1P3/2NPBN2/PPPQ1PPP/R3K2R w KQkq - 0 1");
        let uci = |s: &str| p.parse_san(s).map(|m| m.to_string());
        for (text, expected) in [
            ("O-O", "e1g1"),
            ("0-0-0", "e1c1"),
            ("Bxe6", "c4e6"),
            ("Be6", "c4e6"),
            ("Nb5!?", "c3b5"),
            ("Nc3b5", "c3b5"),
            ("Nc3-b5+", "c3b5"),
            ("a4", "a2a4"),
            ("a2a4", "a2a4"),
            ("g2-g3", "g2g3"),
            ("f3h4", "f3h4"),
            ("♘h4", "f3h4"),
            ("nh4", "f3h4"),
        ] {
            assert_eq!(uci(text).as_deref(), Ok(expected), "{text}");
        }
        assert!(matches!(uci("Qh8"), Err(SanError::Illegal(_))));
        assert!(matches!(uci("hello"), Err(SanError::Syntax(_))));
        assert!(matches!(uci(""), Err(SanError::Syntax(_))));
        assert!(matches!(uci("N"), Err(SanError::Syntax(_))));
        assert!(matches!(uci("Zü9"), Err(SanError::Syntax(_))));
    }

    #[test]
    fn promotions_read_with_and_without_equals_sign() {
        let p = pos("7k/P7/8/8/8/8/8/K7 w - - 0 1");
        for (text, expected) in [
            ("a8=N", "a7a8n"),
            ("a8N", "a7a8n"),
            ("a8(R)", "a7a8r"),
            ("a8", "a7a8q"),
            ("a7a8b", "a7a8b"),
        ] {
            let read = p.parse_san(text).or_else(|e| p.parse_uci(text).ok_or(e));
            assert_eq!(read.unwrap().to_string(), expected, "{text}");
        }
    }

    #[test]
    fn ambiguity_is_reported() {
        let p = pos("4k3/8/8/8/8/5N2/8/1N2K3 w - - 0 1");
        assert!(matches!(p.parse_san("Nd2"), Err(SanError::Ambiguous(_))));
    }

    /// Every legal move must survive a round trip through its own notation.
    #[test]
    fn every_move_round_trips() {
        for fen in [
            crate::START_FEN,
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
            "R6R/3Q4/1Q4Q1/4Q3/2Q4Q/Q4Q2/pp1Q4/kBNN1KB1 w - - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
        ] {
            let p = pos(fen);
            for mv in &p.legal_moves() {
                let san = p.san(*mv);
                assert_eq!(p.parse_san(&san), Ok(*mv), "{san} in {fen}");
                assert_eq!(p.parse_uci(&mv.to_string()), Some(*mv));
            }
        }
    }
}
