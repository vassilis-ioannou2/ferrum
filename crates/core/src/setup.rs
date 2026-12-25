//! Unrestricted board descriptions for the position editor.

use crate::attacks;
use crate::bitboard::Bitboard;
use crate::types::{CastlingRights, Color, Piece, PieceType, Square};
use std::fmt;

/// Any arrangement of pieces together with the rest of the game state.
///
/// Unlike [`crate::Position`] this type enforces nothing, so the editor can
/// pass through arbitrary intermediate states. [`Setup::problems`] lists what
/// prevents it from being analysed.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Setup {
    pub board: [Option<Piece>; 64],
    pub turn: Color,
    pub castling: CastlingRights,
    pub en_passant: Option<Square>,
    /// Half-moves since the last capture or pawn move.
    pub halfmove_clock: u32,
    pub fullmove_number: u32,
}

/// Something that makes a [`Setup`] impossible to analyse.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Problem {
    MissingKing(Color),
    TooManyKings(Color, u32),
    PawnsOnBackRank(Vec<Square>),
    KingsTouching,
    /// The side that is *not* to move is in check.
    OpponentInCheck(Color),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::MissingKing(c) => write!(f, "{} has no king.", c.name()),
            Problem::TooManyKings(c, n) => {
                write!(f, "{} has {n} kings; exactly one is needed.", c.name())
            }
            Problem::PawnsOnBackRank(squares) => {
                let list: Vec<String> = squares.iter().map(Square::to_string).collect();
                write!(f, "Pawns cannot stand on the first or last rank ({}).", list.join(", "))
            }
            Problem::KingsTouching => {
                f.write_str("The kings are next to each other, so one could capture the other.")
            }
            Problem::OpponentInCheck(c) => write!(
                f,
                "{} is in check, but it is {}'s turn: the king could simply be captured. \
                 Give {} the move or stop the check.",
                c.name(),
                c.flip().name(),
                c.name()
            ),
        }
    }
}

/// Part of a [`Setup`] that has no effect and is ignored during analysis.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Warning {
    /// A castling right whose king or rook is not on its home square.
    CastlingIgnored(CastlingRights),
    /// No pawn could have just moved two squares over this square.
    EnPassantImpossible(Square),
    /// The square is plausible, but no enemy pawn can legally capture on it.
    EnPassantUnusable(Square),
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Warning::CastlingIgnored(right) => {
                let Some((color, king, rook)) = right.home_squares() else {
                    return f.write_str("Some castling rights are ignored.");
                };
                let side = if rook.file() == 7 { "kingside" } else { "queenside" };
                write!(
                    f,
                    "{} {side} castling is ignored: it needs the king on {king} and a rook on {rook}.",
                    color.name(),
                )
            }
            Warning::EnPassantImpossible(sq) => {
                write!(
                    f,
                    "En passant on {sq} is ignored: no pawn can have just passed that square."
                )
            }
            Warning::EnPassantUnusable(sq) => {
                write!(f, "En passant on {sq} has no effect: no pawn can capture there.")
            }
        }
    }
}

impl Default for Setup {
    fn default() -> Self {
        Self::standard()
    }
}

impl Setup {
    /// A completely empty board with White to move.
    pub const fn empty() -> Setup {
        Setup {
            board: [None; 64],
            turn: Color::White,
            castling: CastlingRights::NONE,
            en_passant: None,
            halfmove_clock: 0,
            fullmove_number: 1,
        }
    }

    /// The normal starting position.
    pub fn standard() -> Setup {
        const BACK: [PieceType; 8] = [
            PieceType::Rook,
            PieceType::Knight,
            PieceType::Bishop,
            PieceType::Queen,
            PieceType::King,
            PieceType::Bishop,
            PieceType::Knight,
            PieceType::Rook,
        ];
        let mut setup = Setup { castling: CastlingRights::ALL, ..Setup::empty() };
        for (file, kind) in BACK.into_iter().enumerate() {
            setup.board[file] = Some(Piece::new(Color::White, kind));
            setup.board[file + 8] = Some(Piece::WhitePawn);
            setup.board[file + 48] = Some(Piece::BlackPawn);
            setup.board[file + 56] = Some(Piece::new(Color::Black, kind));
        }
        setup
    }

    #[inline]
    pub fn get(&self, sq: Square) -> Option<Piece> {
        self.board[sq.idx()]
    }

    #[inline]
    pub fn set(&mut self, sq: Square, piece: Option<Piece>) {
        self.board[sq.idx()] = piece;
    }

    /// Squares occupied by `piece`.
    pub fn squares_of(&self, piece: Piece) -> Bitboard {
        Square::all().filter(|sq| self.get(*sq) == Some(piece)).collect()
    }

    pub fn occupied(&self) -> Bitboard {
        Square::all().filter(|sq| self.get(*sq).is_some()).collect()
    }

    /// Is `sq` attacked by any piece of `by`?
    pub fn is_attacked(&self, sq: Square, by: Color) -> bool {
        let occ = self.occupied();
        occ.into_iter().any(|from| match self.get(from) {
            Some(p) if p.color() == by => match p.kind() {
                PieceType::Pawn => attacks::pawn(by, from).has(sq),
                kind => attacks::piece(kind, from, occ).has(sq),
            },
            _ => false,
        })
    }

    /// Is this right backed by a king and rook on their home squares?
    pub fn castling_possible(&self, right: CastlingRights) -> bool {
        right.home_squares().is_some_and(|(color, king, rook)| {
            self.get(king) == Some(Piece::new(color, PieceType::King))
                && self.get(rook) == Some(Piece::new(color, PieceType::Rook))
        })
    }

    /// The castling rights that actually mean something on this board.
    pub fn effective_castling(&self) -> CastlingRights {
        let mut rights = CastlingRights::NONE;
        for right in CastlingRights::EACH {
            if self.castling.contains(right) && self.castling_possible(right) {
                rights = rights.with(right);
            }
        }
        rights
    }

    /// Could the side that just moved have pushed a pawn two squares over `sq`?
    pub fn en_passant_plausible(&self, sq: Square) -> bool {
        let pusher = self.turn.flip();
        let rank = if pusher.is_white() { 2 } else { 5 };
        if sq.rank() != rank || self.get(sq).is_some() {
            return false;
        }
        let (Some(front), Some(origin)) = (sq.forward(pusher), sq.forward(self.turn)) else {
            return false;
        };
        self.get(front) == Some(Piece::new(pusher, PieceType::Pawn)) && self.get(origin).is_none()
    }

    /// Squares that could be chosen as the en passant square right now.
    pub fn en_passant_candidates(&self) -> Vec<Square> {
        Square::all().filter(|sq| self.en_passant_plausible(*sq)).collect()
    }

    /// Everything that prevents this board from being analysed. An empty list
    /// means [`crate::Position::from_setup`] will succeed.
    pub fn problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut kings = [None; 2];
        for color in Color::ALL {
            let set = self.squares_of(Piece::new(color, PieceType::King));
            kings[color.idx()] = set.single();
            match set.count() {
                0 => problems.push(Problem::MissingKing(color)),
                1 => {}
                n => problems.push(Problem::TooManyKings(color, n)),
            }
        }

        let pawns = self.squares_of(Piece::WhitePawn) | self.squares_of(Piece::BlackPawn);
        let misplaced = pawns & (Bitboard::RANK_1 | Bitboard::RANK_8);
        if misplaced.any() {
            problems.push(Problem::PawnsOnBackRank(misplaced.into_iter().collect()));
        }

        if let [Some(white), Some(black)] = kings {
            if white.distance(black) <= 1 {
                problems.push(Problem::KingsTouching);
            } else {
                let waiting = self.turn.flip();
                if self.is_attacked(kings[waiting.idx()].unwrap_or(white), self.turn) {
                    problems.push(Problem::OpponentInCheck(waiting));
                }
            }
        }
        problems
    }

    /// Settings that do not prevent analysis but have no effect.
    pub fn warnings(&self) -> Vec<Warning> {
        let mut warnings = Vec::new();
        for right in CastlingRights::EACH {
            if self.castling.contains(right) && !self.castling_possible(right) {
                warnings.push(Warning::CastlingIgnored(right));
            }
        }
        if let Some(sq) = self.en_passant {
            if !self.en_passant_plausible(sq) {
                warnings.push(Warning::EnPassantImpossible(sq));
            } else if let Ok(pos) = crate::Position::from_setup(self)
                && pos.en_passant().is_none()
            {
                warnings.push(Warning::EnPassantUnusable(sq));
            }
        }
        warnings
    }
}

impl fmt::Debug for Setup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Setup({})", self.to_fen())
    }
}
