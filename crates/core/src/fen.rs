//! Forsyth-Edwards Notation.

use crate::pgn::with_hyphens;
use crate::position::Position;
use crate::setup::Setup;
use crate::types::{CastlingRights, Color, Piece, Square};
use std::fmt;

/// Why a FEN string could not be read.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FenError {
    Empty,
    RankCount(usize),
    /// Rank number (8 down to 1) and how many files it described.
    RankWidth(u8, u32),
    UnknownPiece(char),
    Turn(String),
    Castling(String),
    EnPassant(String),
    Clock(String),
    TrailingData(String),
    /// Syntactically fine, but not a position that can be analysed.
    Illegal(String),
}

impl fmt::Display for FenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FenError::Empty => f.write_str("The FEN is empty."),
            FenError::RankCount(n) => {
                write!(f, "The board part must describe 8 ranks separated by '/', but has {n}.")
            }
            FenError::RankWidth(rank, n) => {
                write!(f, "Rank {rank} describes {n} squares instead of 8.")
            }
            FenError::UnknownPiece(c) => {
                write!(f, "'{c}' is not a piece letter or a digit from 1 to 8.")
            }
            FenError::Turn(s) => write!(f, "The side to move must be 'w' or 'b', not '{s}'."),
            FenError::Castling(s) => {
                write!(f, "The castling field must be '-' or a combination of KQkq, not '{s}'.")
            }
            FenError::EnPassant(s) => {
                write!(f, "The en passant field must be '-' or a square on rank 3 or 6, not '{s}'.")
            }
            FenError::Clock(s) => write!(f, "'{s}' is not a valid move counter."),
            FenError::TrailingData(s) => write!(f, "Unexpected text after the FEN: '{s}'."),
            FenError::Illegal(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for FenError {}

impl Setup {
    /// Parses a FEN. Only the syntax is checked, so impossible positions load
    /// fine and can be repaired in the editor. Trailing fields may be omitted.
    pub fn from_fen(fen: &str) -> Result<Setup, FenError> {
        let fen = with_hyphens(fen);
        let mut fields = fen.split_whitespace();
        let placement = fields.next().ok_or(FenError::Empty)?;
        let mut setup = Setup::empty();

        let ranks: Vec<&str> = placement.split('/').collect();
        if ranks.len() != 8 {
            return Err(FenError::RankCount(ranks.len()));
        }
        for (i, text) in ranks.into_iter().enumerate() {
            let rank = 7 - i as u8;
            let mut file = 0u32;
            for c in text.chars() {
                match c {
                    '1'..='8' => file += c as u32 - '0' as u32,
                    _ => {
                        let piece = Piece::from_letter(c).ok_or(FenError::UnknownPiece(c))?;
                        if file < 8 {
                            setup.set(Square::at(file as u8, rank), Some(piece));
                        }
                        file += 1;
                    }
                }
            }
            if file != 8 {
                return Err(FenError::RankWidth(rank + 1, file));
            }
        }

        match fields.next() {
            None | Some("w" | "W") => {}
            Some("b" | "B") => setup.turn = Color::Black,
            Some(other) => return Err(FenError::Turn(other.into())),
        }

        if let Some(text) = fields.next()
            && text != "-"
        {
            for c in text.chars() {
                // The file letters are the X-FEN spelling of the same rights.
                let right = match c {
                    'K' | 'H' => CastlingRights::WHITE_KING,
                    'Q' | 'A' => CastlingRights::WHITE_QUEEN,
                    'k' | 'h' => CastlingRights::BLACK_KING,
                    'q' | 'a' => CastlingRights::BLACK_QUEEN,
                    _ => return Err(FenError::Castling(text.into())),
                };
                setup.castling = setup.castling.with(right);
            }
        }

        if let Some(text) = fields.next()
            && text != "-"
        {
            match text.to_ascii_lowercase().parse::<Square>() {
                Ok(sq) if sq.rank() == 2 || sq.rank() == 5 => setup.en_passant = Some(sq),
                _ => return Err(FenError::EnPassant(text.into())),
            }
        }

        let mut counter = |default: u32| match fields.next() {
            None | Some("-") => Ok(default),
            Some(text) => match text.parse::<u32>() {
                Ok(n) if n <= 100_000 => Ok(n),
                _ => Err(FenError::Clock(text.into())),
            },
        };
        setup.halfmove_clock = counter(0)?;
        setup.fullmove_number = counter(1)?.max(1);

        match fields.next() {
            None => Ok(setup),
            Some(extra) => Err(FenError::TrailingData(extra.into())),
        }
    }

    pub fn to_fen(&self) -> String {
        let mut out = String::with_capacity(90);
        for rank in (0..8).rev() {
            let mut gap = 0;
            for file in 0..8 {
                match self.get(Square::at(file, rank)) {
                    None => gap += 1,
                    Some(piece) => {
                        if gap > 0 {
                            out.push((b'0' + gap) as char);
                            gap = 0;
                        }
                        out.push(piece.letter());
                    }
                }
            }
            if gap > 0 {
                out.push((b'0' + gap) as char);
            }
            if rank > 0 {
                out.push('/');
            }
        }
        let turn = if self.turn.is_white() { 'w' } else { 'b' };
        let ep = self.en_passant.map_or("-".to_string(), |sq| sq.to_string());
        out.push_str(&format!(
            " {turn} {} {ep} {} {}",
            self.castling, self.halfmove_clock, self.fullmove_number
        ));
        out
    }
}

impl Position {
    /// Parses a FEN and requires it to be a legal position.
    pub fn from_fen(fen: &str) -> Result<Position, FenError> {
        let setup = Setup::from_fen(fen)?;
        Position::from_setup(&setup).map_err(|problems| {
            let text: Vec<String> = problems.iter().map(ToString::to_string).collect();
            FenError::Illegal(text.join(" "))
        })
    }

    pub fn fen(&self) -> String {
        self.to_setup().to_fen()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::START_FEN;

    #[test]
    fn standard_setup_matches_the_start_fen() {
        assert_eq!(Setup::standard().to_fen(), START_FEN);
        assert_eq!(Setup::from_fen(START_FEN).unwrap(), Setup::standard());
    }

    #[test]
    fn round_trips() {
        for fen in [
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 12 34",
            "rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR w KQkq f6 0 3",
            "8/8/8/8/8/8/8/8 w - - 0 1",
            "QQQQQQQQ/8/8/3k4/8/8/8/K7 b - - 0 1",
        ] {
            assert_eq!(Setup::from_fen(fen).unwrap().to_fen(), fen);
        }
    }

    #[test]
    fn missing_fields_get_defaults() {
        let setup = Setup::from_fen("4k3/8/8/8/8/8/8/4K3").unwrap();
        assert_eq!(setup.to_fen(), "4k3/8/8/8/8/8/8/4K3 w - - 0 1");
        let setup = Setup::from_fen("  4k3/8/8/8/8/8/8/4K3   b  –  − ").unwrap();
        assert_eq!(setup.to_fen(), "4k3/8/8/8/8/8/8/4K3 b - - 0 1");
    }

    #[test]
    fn syntax_errors_are_specific() {
        let err = |fen: &str| Setup::from_fen(fen).unwrap_err();
        assert_eq!(err("   "), FenError::Empty);
        assert_eq!(err("8/8/8/8 w - - 0 1"), FenError::RankCount(4));
        assert_eq!(err("9/8/8/8/8/8/8/8 w - - 0 1"), FenError::UnknownPiece('9'));
        assert_eq!(err("8/8/7/8/8/8/8/8 w - - 0 1"), FenError::RankWidth(6, 7));
        assert_eq!(err("8/8/8/8/8/ppppppppp/8/8 w - - 0 1"), FenError::RankWidth(3, 9));
        assert_eq!(err("8/8/8/x7/8/8/8/8 w - - 0 1"), FenError::UnknownPiece('x'));
        assert_eq!(err("8/8/8/8/8/8/8/8 white - - 0 1"), FenError::Turn("white".into()));
        assert_eq!(err("8/8/8/8/8/8/8/8 w KX - 0 1"), FenError::Castling("KX".into()));
        assert_eq!(err("8/8/8/8/8/8/8/8 w - e4 0 1"), FenError::EnPassant("e4".into()));
        assert_eq!(err("8/8/8/8/8/8/8/8 w - z9 0 1"), FenError::EnPassant("z9".into()));
        assert_eq!(err("8/8/8/8/8/8/8/8 w - - x 1"), FenError::Clock("x".into()));
        assert_eq!(err("8/8/8/8/8/8/8/8 w - - 0 -4"), FenError::Clock("-4".into()));
        assert_eq!(err("8/8/8/8/8/8/8/8 w - - 0 1 foo"), FenError::TrailingData("foo".into()));
        // Non-ASCII input must not panic.
        assert!(Setup::from_fen("♔♕/8/8/8/8/8/8/8 w").is_err());
    }
}
