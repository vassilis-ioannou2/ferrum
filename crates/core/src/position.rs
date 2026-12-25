//! A legal chess position with incrementally updated hashes.

use crate::attacks;
use crate::bitboard::Bitboard;
use crate::moves::{Move, MoveList};
use crate::setup::{Problem, Setup};
use crate::types::{CastlingRights, Color, Piece, PieceType, Square};
use crate::zobrist;
use std::fmt;

/// Why a game is drawn without a stalemate.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DrawReason {
    InsufficientMaterial,
    FiftyMoves,
    Repetition,
}

/// How a game has ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Checkmate { winner: Color },
    Stalemate,
    Draw(DrawReason),
}

impl Outcome {
    /// PGN result token.
    pub const fn result(self) -> &'static str {
        match self {
            Outcome::Checkmate { winner: Color::White } => "1-0",
            Outcome::Checkmate { winner: Color::Black } => "0-1",
            _ => "1/2-1/2",
        }
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Outcome::Checkmate { winner } => write!(f, "Checkmate - {} wins", winner.name()),
            Outcome::Stalemate => f.write_str("Stalemate - draw"),
            Outcome::Draw(DrawReason::InsufficientMaterial) => {
                f.write_str("Draw - insufficient material")
            }
            Outcome::Draw(DrawReason::FiftyMoves) => f.write_str("Draw - fifty-move rule"),
            Outcome::Draw(DrawReason::Repetition) => f.write_str("Draw - threefold repetition"),
        }
    }
}

/// A position with exactly one king per side in which the side that just moved
/// is not in check (but see [`Position::with_turn`]).
///
/// The struct is `Copy` and about 200 bytes, so the search simply copies it
/// instead of undoing moves.
#[derive(Clone, Copy)]
pub struct Position {
    kinds: [Bitboard; 6],
    colors: [Bitboard; 2],
    board: [Option<Piece>; 64],
    hash: u64,
    pawn_hash: u64,
    minor_hash: u64,
    nonpawn_hash: [u64; 2],
    /// Enemy pieces giving check.
    checkers: Bitboard,
    /// Own pieces that shield the king from a slider.
    pinned: Bitboard,
    /// Squares attacked by the enemy, looking through our king.
    threats: Bitboard,
    turn: Color,
    castling: CastlingRights,
    /// Only set when an en passant capture is actually legal, which makes the
    /// hash agree with the rules' definition of a repeated position.
    en_passant: Option<Square>,
    halfmove_clock: u16,
    fullmove_number: u16,
}

/// Castling rights that survive a move from or to each square.
const CASTLING_KEPT: [CastlingRights; 64] = {
    let mut kept = [CastlingRights::ALL; 64];
    let mut i = 0;
    while i < 4 {
        let right = CastlingRights::EACH[i];
        if let Some((_, king, rook)) = right.home_squares() {
            kept[king.idx()] = kept[king.idx()].without(right);
            kept[rook.idx()] = kept[rook.idx()].without(right);
        }
        i += 1;
    }
    kept
};

/// Where the rook moves from and to when the king lands on `king_to`.
#[inline(always)]
pub(crate) const fn castling_rook(king_to: Square) -> (Square, Square) {
    let rank = king_to.rank();
    if king_to.file() == 6 {
        (Square::at(7, rank), Square::at(5, rank))
    } else {
        (Square::at(0, rank), Square::at(3, rank))
    }
}

impl Position {
    /// The standard starting position.
    pub fn start() -> Position {
        Position::from_setup(&Setup::standard()).expect("the starting position is legal")
    }

    /// Validates a board description. Castling rights and en passant squares
    /// that cannot apply are dropped silently; see [`Setup::warnings`].
    pub fn from_setup(setup: &Setup) -> Result<Position, Vec<Problem>> {
        let problems = setup.problems();
        if problems.is_empty() { Ok(Position::build(setup)) } else { Err(problems) }
    }

    /// Needs exactly one king per side and no pawns on the back ranks.
    fn build(setup: &Setup) -> Position {
        let mut pos = Position {
            kinds: [Bitboard::EMPTY; 6],
            colors: [Bitboard::EMPTY; 2],
            board: [None; 64],
            hash: 0,
            pawn_hash: 0,
            minor_hash: 0,
            nonpawn_hash: [0; 2],
            checkers: Bitboard::EMPTY,
            pinned: Bitboard::EMPTY,
            threats: Bitboard::EMPTY,
            turn: setup.turn,
            castling: setup.effective_castling(),
            en_passant: None,
            halfmove_clock: setup.halfmove_clock.min(u16::MAX as u32 / 2) as u16,
            fullmove_number: setup.fullmove_number.clamp(1, u16::MAX as u32 / 2) as u16,
        };
        for sq in Square::all() {
            if let Some(piece) = setup.get(sq) {
                pos.toggle(piece, sq);
                pos.board[sq.idx()] = Some(piece);
            }
        }
        pos.hash ^= zobrist::castling(pos.castling) ^ zobrist::turn(pos.turn);
        if let Some(sq) = setup.en_passant
            && setup.en_passant_plausible(sq)
            && pos.en_passant_is_legal(sq)
        {
            pos.en_passant = Some(sq);
            pos.hash ^= zobrist::en_passant(sq);
        }
        pos.refresh_checks();
        pos
    }

    /// The same board with `turn` to move, so that the analysis board can offer
    /// moves for either colour at any time.
    ///
    /// The result may break the rule that the opponent is not in check. Its
    /// moves are still generated correctly and never capture the king, but it
    /// must not be searched; the position after such a move is fine again.
    pub fn with_turn(&self, turn: Color) -> Position {
        if self.turn == turn {
            return *self;
        }
        Position::build(&Setup { turn, en_passant: None, ..self.to_setup() })
    }

    pub fn to_setup(&self) -> Setup {
        Setup {
            board: self.board,
            turn: self.turn,
            castling: self.castling,
            en_passant: self.en_passant,
            halfmove_clock: self.halfmove_clock as u32,
            fullmove_number: self.fullmove_number as u32,
        }
    }

    // ----- accessors -------------------------------------------------------

    #[inline(always)]
    pub fn turn(&self) -> Color {
        self.turn
    }

    #[inline(always)]
    pub fn piece_at(&self, sq: Square) -> Option<Piece> {
        self.board[sq.idx()]
    }

    #[inline(always)]
    pub fn occupied(&self) -> Bitboard {
        self.colors[0] | self.colors[1]
    }

    /// All pieces of one colour.
    #[inline(always)]
    pub fn color(&self, color: Color) -> Bitboard {
        self.colors[color.idx()]
    }

    /// All pieces of one kind, both colours.
    #[inline(always)]
    pub fn kind(&self, kind: PieceType) -> Bitboard {
        self.kinds[kind.idx()]
    }

    #[inline(always)]
    pub fn pieces(&self, color: Color, kind: PieceType) -> Bitboard {
        self.colors[color.idx()] & self.kinds[kind.idx()]
    }

    #[inline(always)]
    pub fn king(&self, color: Color) -> Square {
        self.pieces(color, PieceType::King).first()
    }

    #[inline(always)]
    pub fn castling(&self) -> CastlingRights {
        self.castling
    }

    /// The en passant target, present only if a capture there is legal.
    #[inline(always)]
    pub fn en_passant(&self) -> Option<Square> {
        self.en_passant
    }

    #[inline(always)]
    pub fn halfmove_clock(&self) -> u32 {
        self.halfmove_clock as u32
    }

    #[inline(always)]
    pub fn fullmove_number(&self) -> u32 {
        self.fullmove_number as u32
    }

    #[inline(always)]
    pub fn hash(&self) -> u64 {
        self.hash
    }

    /// Hash of the pawn structure alone.
    #[inline(always)]
    pub fn pawn_hash(&self) -> u64 {
        self.pawn_hash
    }

    /// Hash of the knights, bishops and kings.
    #[inline(always)]
    pub fn minor_hash(&self) -> u64 {
        self.minor_hash
    }

    /// Hash of everything but the pawns of one side.
    #[inline(always)]
    pub fn nonpawn_hash(&self, color: Color) -> u64 {
        self.nonpawn_hash[color.idx()]
    }

    #[inline(always)]
    pub fn checkers(&self) -> Bitboard {
        self.checkers
    }

    #[inline(always)]
    pub fn in_check(&self) -> bool {
        self.checkers.any()
    }

    /// Own pieces that are pinned to the king.
    #[inline(always)]
    pub fn pinned(&self) -> Bitboard {
        self.pinned
    }

    /// Squares the opponent attacks.
    #[inline(always)]
    pub fn threats(&self) -> Bitboard {
        self.threats
    }

    /// Does `color` have anything besides pawns and the king?
    #[inline(always)]
    pub fn has_pieces(&self, color: Color) -> bool {
        (self.color(color) & !(self.kind(PieceType::Pawn) | self.kind(PieceType::King))).any()
    }

    // ----- attacks ---------------------------------------------------------

    /// Pieces of both colours attacking `sq`, given an occupancy.
    #[inline]
    pub fn attackers_to(&self, sq: Square, occ: Bitboard) -> Bitboard {
        let queens = self.kind(PieceType::Queen);
        (attacks::pawn(Color::Black, sq) & self.pieces(Color::White, PieceType::Pawn))
            | (attacks::pawn(Color::White, sq) & self.pieces(Color::Black, PieceType::Pawn))
            | (attacks::knight(sq) & self.kind(PieceType::Knight))
            | (attacks::king(sq) & self.kind(PieceType::King))
            | (attacks::rook(sq, occ) & (self.kind(PieceType::Rook) | queens))
            | (attacks::bishop(sq, occ) & (self.kind(PieceType::Bishop) | queens))
    }

    #[inline]
    pub fn is_attacked(&self, sq: Square, by: Color) -> bool {
        (self.attackers_to(sq, self.occupied()) & self.color(by)).any()
    }

    /// Union of the squares attacked by `color` with a given occupancy.
    #[inline]
    pub fn attacked_by(&self, color: Color, occ: Bitboard) -> Bitboard {
        let own = self.color(color);
        let queens = self.kind(PieceType::Queen);
        let mut set = attacks::pawns(color, own & self.kind(PieceType::Pawn));
        for sq in own & self.kind(PieceType::Knight) {
            set |= attacks::knight(sq);
        }
        for sq in own & (self.kind(PieceType::Bishop) | queens) {
            set |= attacks::bishop(sq, occ);
        }
        for sq in own & (self.kind(PieceType::Rook) | queens) {
            set |= attacks::rook(sq, occ);
        }
        for sq in own & self.kind(PieceType::King) {
            set |= attacks::king(sq);
        }
        set
    }

    /// Pieces of `color` that are the only thing standing between their king and
    /// an enemy slider, together with those sliders.
    fn pins(&self, color: Color, occ: Bitboard) -> (Bitboard, Bitboard) {
        let king = self.king(color);
        let own = self.color(color);
        let queens = self.kind(PieceType::Queen);
        let straight = self.kind(PieceType::Rook) | queens;
        let diagonal = self.kind(PieceType::Bishop) | queens;
        let enemy = self.color(!color) & occ;
        // Sliders that would see the king if our own pieces were gone.
        let screen = occ & !own;
        let snipers = enemy
            & ((attacks::rook(king, screen) & straight)
                | (attacks::bishop(king, screen) & diagonal));
        let (mut pinned, mut pinners) = (Bitboard::EMPTY, Bitboard::EMPTY);
        for sniper in snipers {
            let blockers = attacks::between(king, sniper) & occ;
            if blockers.any() && !blockers.many() {
                pinned |= blockers & own;
                pinners = pinners.with(sniper);
            }
        }
        (pinned, pinners)
    }

    fn refresh_checks(&mut self) {
        let us = self.turn;
        let king = self.king(us);
        self.threats = self.attacked_by(!us, self.occupied().without(king));
        self.checkers = if self.threats.has(king) {
            self.attackers_to(king, self.occupied()) & self.color(!us)
        } else {
            Bitboard::EMPTY
        };
        self.pinned = self.pins(us, self.occupied()).0;
    }

    /// Can the side to move legally capture en passant on `sq`?
    fn en_passant_is_legal(&self, sq: Square) -> bool {
        let us = self.turn;
        let capturers = attacks::pawn(!us, sq) & self.pieces(us, PieceType::Pawn);
        capturers.into_iter().any(|from| self.en_passant_keeps_king_safe(from, sq))
    }

    #[inline]
    pub(crate) fn en_passant_keeps_king_safe(&self, from: Square, to: Square) -> bool {
        let us = self.turn;
        let victim = Bitboard::of(Square::at(to.file(), from.rank()));
        let occ = (self.occupied().without(from) & !victim).with(to);
        let attackers = self.attackers_to(self.king(us), occ) & self.color(!us) & !victim;
        attackers.is_empty()
    }

    // ----- making moves ----------------------------------------------------

    /// Flips a piece in the bitboards and hashes, but not in the mailbox.
    #[inline(always)]
    fn toggle(&mut self, piece: Piece, sq: Square) {
        let bit = Bitboard::of(sq);
        self.kinds[piece.kind().idx()] ^= bit;
        self.colors[piece.color().idx()] ^= bit;
        let key = zobrist::piece(piece, sq);
        self.hash ^= key;
        match piece.kind() {
            PieceType::Pawn => self.pawn_hash ^= key,
            kind => {
                self.nonpawn_hash[piece.color().idx()] ^= key;
                if matches!(kind, PieceType::Knight | PieceType::Bishop | PieceType::King) {
                    self.minor_hash ^= key;
                }
            }
        }
    }

    /// Plays a legal move in place.
    #[inline]
    pub fn play(&mut self, mv: Move) {
        let us = self.turn;
        let (from, to) = (mv.from(), mv.to());
        let Some(piece) = self.board[from.idx()] else {
            debug_assert!(false, "no piece on {from}");
            return;
        };

        if let Some(sq) = self.en_passant.take() {
            self.hash ^= zobrist::en_passant(sq);
        }
        self.halfmove_clock = self.halfmove_clock.saturating_add(1);

        if mv.is_capture() {
            let victim_sq =
                if mv.is_en_passant() { Square::at(to.file(), from.rank()) } else { to };
            if let Some(victim) = self.board[victim_sq.idx()].take() {
                self.toggle(victim, victim_sq);
            }
            self.halfmove_clock = 0;
        }

        self.toggle(piece, from);
        self.board[from.idx()] = None;
        let landed = match mv.promoted() {
            Some(kind) => Piece::new(us, kind),
            None => piece,
        };
        self.toggle(landed, to);
        self.board[to.idx()] = Some(landed);

        if piece.kind() == PieceType::Pawn {
            self.halfmove_clock = 0;
        } else if mv.is_castle() {
            let (rook_from, rook_to) = castling_rook(to);
            let rook = Piece::new(us, PieceType::Rook);
            self.toggle(rook, rook_from);
            self.toggle(rook, rook_to);
            self.board[rook_from.idx()] = None;
            self.board[rook_to.idx()] = Some(rook);
        }

        let castling =
            self.castling.intersect(CASTLING_KEPT[from.idx()]).intersect(CASTLING_KEPT[to.idx()]);
        if castling != self.castling {
            self.hash ^= zobrist::castling(self.castling) ^ zobrist::castling(castling);
            self.castling = castling;
        }

        self.pass_turn();
        if mv.is_double_push() {
            let skipped = Square::at(from.file(), (from.rank() + to.rank()) / 2);
            if self.en_passant_is_legal(skipped) {
                self.en_passant = Some(skipped);
                self.hash ^= zobrist::en_passant(skipped);
            }
        }
        self.refresh_checks();
    }

    #[inline(always)]
    fn pass_turn(&mut self) {
        if self.turn == Color::Black {
            self.fullmove_number = self.fullmove_number.saturating_add(1);
        }
        self.turn = !self.turn;
        self.hash ^= zobrist::side();
    }

    /// The position after a legal move.
    #[inline]
    pub fn after(&self, mv: Move) -> Position {
        let mut next = *self;
        next.play(mv);
        next
    }

    /// The position after passing. Must not be called while in check.
    #[inline]
    pub fn after_null(&self) -> Position {
        debug_assert!(!self.in_check());
        let mut next = *self;
        if let Some(sq) = next.en_passant.take() {
            next.hash ^= zobrist::en_passant(sq);
        }
        next.halfmove_clock = next.halfmove_clock.saturating_add(1);
        next.pass_turn();
        next.refresh_checks();
        next
    }

    /// The hash after `mv`, ignoring castling and en passant subtleties.
    /// Only good for prefetching.
    #[inline(always)]
    pub fn approximate_hash_after(&self, mv: Move) -> u64 {
        let mut key = self.hash ^ zobrist::side();
        if let Some(piece) = self.board[mv.from().idx()] {
            key ^= zobrist::piece(piece, mv.from()) ^ zobrist::piece(piece, mv.to());
        }
        if let Some(victim) = self.board[mv.to().idx()] {
            key ^= zobrist::piece(victim, mv.to());
        }
        key
    }

    /// Does this legal move give check?
    #[inline]
    pub fn gives_check(&self, mv: Move) -> bool {
        let us = self.turn;
        let king = self.king(!us);
        let (from, to) = (mv.from(), mv.to());
        let Some(piece) = self.board[from.idx()] else { return false };
        let mut occ = self.occupied().without(from).with(to);

        let kind = mv.promoted().unwrap_or(piece.kind());
        let direct = match kind {
            PieceType::Pawn => attacks::pawn(us, to).has(king),
            PieceType::King => false,
            kind => attacks::piece(kind, to, occ).has(king),
        };
        if direct {
            return true;
        }
        if mv.is_castle() {
            let (rook_from, rook_to) = castling_rook(to);
            occ = occ.without(rook_from).with(rook_to);
            return attacks::rook(rook_to, occ).has(king);
        }
        if mv.is_en_passant() {
            occ = occ.without(Square::at(to.file(), from.rank()));
        } else if attacks::line(king, from).is_empty() || attacks::line(king, from).has(to) {
            // Neither the mover's line to the king opens nor anything else.
            return false;
        }
        let own = self.color(us).without(from);
        let queens = self.kind(PieceType::Queen);
        (attacks::rook(king, occ) & own & (self.kind(PieceType::Rook) | queens)).any()
            || (attacks::bishop(king, occ) & own & (self.kind(PieceType::Bishop) | queens)).any()
    }

    /// Static exchange evaluation: does the capture sequence started by `mv` on
    /// its target square win at least `threshold`, using `values` per piece kind?
    /// The king's value must be zero, as it can never be exchanged.
    pub fn see_ge(&self, mv: Move, threshold: i32, values: &[i32; 6]) -> bool {
        debug_assert_eq!(values[PieceType::King.idx()], 0);
        if mv.is_castle() {
            return threshold <= 0;
        }
        let (from, to) = (mv.from(), mv.to());
        let Some(piece) = self.board[from.idx()] else { return false };

        let mut gain = match (mv.is_en_passant(), self.board[to.idx()]) {
            (true, _) => values[PieceType::Pawn.idx()],
            (false, Some(victim)) => values[victim.kind().idx()],
            (false, None) => 0,
        };
        let mut next_victim = values[piece.kind().idx()];
        if let Some(kind) = mv.promoted() {
            gain += values[kind.idx()] - values[PieceType::Pawn.idx()];
            next_victim = values[kind.idx()];
        }

        // Even keeping everything we grabbed is not enough.
        let mut balance = gain - threshold;
        if balance < 0 {
            return false;
        }
        // Even losing the moved piece for nothing is enough.
        balance -= next_victim;
        if balance >= 0 {
            return true;
        }

        let mut occ = self.occupied().without(from).with(to);
        if mv.is_en_passant() {
            occ = occ.without(Square::at(to.file(), from.rank()));
        }
        let queens = self.kind(PieceType::Queen);
        let diagonal = self.kind(PieceType::Bishop) | queens;
        let straight = self.kind(PieceType::Rook) | queens;
        let mut attackers = self.attackers_to(to, occ) & occ;
        let mut pins: [Option<(Bitboard, Bitboard)>; 2] = [None; 2];
        let mut side = !self.turn;

        loop {
            let mut mine = attackers & self.color(side);
            if mine.is_empty() {
                break;
            }
            // Pinned pieces may only join in along their pin line, and only
            // while every pinning piece is still in place.
            let (pinned, pinners) = *pins[side.idx()].get_or_insert_with(|| self.pins(side, occ));
            if (pinners & !occ).is_empty() {
                for sq in mine & pinned {
                    if !attacks::line(self.king(side), sq).has(to) {
                        mine = mine.without(sq);
                    }
                }
                if mine.is_empty() {
                    break;
                }
            }
            let (kind, sq) = self.least_valuable(mine);
            occ = occ.without(sq);
            if matches!(kind, PieceType::Pawn | PieceType::Bishop | PieceType::Queen) {
                attackers |= attacks::bishop(to, occ) & diagonal;
            }
            if matches!(kind, PieceType::Rook | PieceType::Queen) {
                attackers |= attacks::rook(to, occ) & straight;
            }
            attackers &= occ;
            side = !side;

            balance = -balance - 1 - values[kind.idx()];
            if balance >= 0 {
                // A king cannot recapture into a defended square.
                if kind == PieceType::King && (attackers & self.color(side)).any() {
                    side = !side;
                }
                break;
            }
        }
        side != self.turn
    }

    #[inline(always)]
    fn least_valuable(&self, set: Bitboard) -> (PieceType, Square) {
        for kind in PieceType::ALL {
            let subset = set & self.kind(kind);
            if subset.any() {
                return (kind, subset.first());
            }
        }
        (PieceType::King, set.first())
    }

    // ----- game end --------------------------------------------------------

    /// Neither side has the material to ever deliver checkmate.
    pub fn insufficient_material(&self) -> bool {
        let heavy =
            self.kind(PieceType::Pawn) | self.kind(PieceType::Rook) | self.kind(PieceType::Queen);
        if heavy.any() {
            return false;
        }
        let minors = self.kind(PieceType::Knight) | self.kind(PieceType::Bishop);
        if !minors.many() {
            return true;
        }
        let bishops = self.kind(PieceType::Bishop);
        self.kind(PieceType::Knight).is_empty()
            && ((bishops & Bitboard::LIGHT_SQUARES).is_empty()
                || (bishops & Bitboard::DARK_SQUARES).is_empty())
    }

    pub fn legal_moves(&self) -> MoveList {
        let mut list = MoveList::new();
        self.generate_all(&mut list);
        list
    }

    /// Checkmate, stalemate, dead position or fifty-move rule. Repetitions need
    /// the game history and are handled by [`crate::Game`].
    pub fn outcome(&self) -> Option<Outcome> {
        if self.legal_moves().is_empty() {
            return Some(if self.in_check() {
                Outcome::Checkmate { winner: !self.turn }
            } else {
                Outcome::Stalemate
            });
        }
        if self.insufficient_material() {
            return Some(Outcome::Draw(DrawReason::InsufficientMaterial));
        }
        if self.halfmove_clock >= 100 {
            return Some(Outcome::Draw(DrawReason::FiftyMoves));
        }
        None
    }

    /// Finds the legal move with the given coordinates. Promotions default to
    /// a queen when `promotion` is `None`.
    pub fn find_move(
        &self,
        from: Square,
        to: Square,
        promotion: Option<PieceType>,
    ) -> Option<Move> {
        self.legal_moves().iter().copied().find(|mv| {
            mv.from() == from
                && mv.to() == to
                && (!mv.is_promotion()
                    || mv.promoted() == Some(promotion.unwrap_or(PieceType::Queen)))
        })
    }

    /// Parses coordinate notation such as `e2e4` or `e7e8q`.
    pub fn parse_uci(&self, text: &str) -> Option<Move> {
        let from = text.get(0..2)?.parse().ok()?;
        let to = text.get(2..4)?.parse().ok()?;
        let promotion = match text.get(4..)? {
            "" => None,
            p if p.len() == 1 => Some(PieceType::from_letter(p.chars().next()?)?),
            _ => return None,
        };
        let mv = self.find_move(from, to, promotion)?;
        (mv.promoted().is_some() == promotion.is_some()).then_some(mv)
    }

    /// The same position with the colours swapped and the board mirrored.
    pub fn color_flipped(&self) -> Position {
        let mut setup = self.to_setup();
        for sq in Square::all() {
            setup.board[sq.flip_rank().idx()] =
                self.piece_at(sq).map(|p| Piece::new(!p.color(), p.kind()));
        }
        setup.turn = !setup.turn;
        setup.en_passant = setup.en_passant.map(Square::flip_rank);
        setup.castling = CastlingRights::NONE;
        for color in Color::ALL {
            if self.castling.contains(CastlingRights::king_side(color)) {
                setup.castling = setup.castling.with(CastlingRights::king_side(!color));
            }
            if self.castling.contains(CastlingRights::queen_side(color)) {
                setup.castling = setup.castling.with(CastlingRights::queen_side(!color));
            }
        }
        Position::from_setup(&setup).expect("a mirrored legal position is legal")
    }
}

/// Two positions are equal when the rules consider them the same: identical
/// placement, side to move, castling rights and en passant possibilities.
impl PartialEq for Position {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash
            && self.board == other.board
            && self.turn == other.turn
            && self.castling == other.castling
            && self.en_passant == other.en_passant
    }
}

impl Eq for Position {}

impl fmt::Debug for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Position({})", self.fen())
    }
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for rank in (0..8).rev() {
            write!(f, "{} ", rank + 1)?;
            for file in 0..8 {
                let c = self.piece_at(Square::at(file, rank)).map_or('.', Piece::letter);
                write!(f, " {c}")?;
            }
            writeln!(f)?;
        }
        writeln!(f, "   a b c d e f g h")?;
        write!(f, "{}", self.fen())
    }
}
