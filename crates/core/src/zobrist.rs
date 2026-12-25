//! Zobrist keys for incremental position hashing.

use crate::types::{CastlingRights, Color, Piece, Square};

struct Keys {
    pieces: [[u64; 64]; 12],
    castling: [u64; 16],
    ep_file: [u64; 8],
    black_to_move: u64,
}

const fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

const fn generate() -> Keys {
    let mut state = 0x4645_5252_554D_2026; // "FERRUM", 2026
    let mut keys =
        Keys { pieces: [[0; 64]; 12], castling: [0; 16], ep_file: [0; 8], black_to_move: 0 };
    let mut i = 0;
    while i < 12 * 64 {
        keys.pieces[i / 64][i % 64] = splitmix64(&mut state);
        i += 1;
    }
    i = 0;
    while i < 16 {
        keys.castling[i] = splitmix64(&mut state);
        i += 1;
    }
    i = 0;
    while i < 8 {
        keys.ep_file[i] = splitmix64(&mut state);
        i += 1;
    }
    keys.black_to_move = splitmix64(&mut state);
    keys
}

static KEYS: Keys = generate();

#[inline(always)]
pub fn piece(piece: Piece, sq: Square) -> u64 {
    KEYS.pieces[piece.idx()][sq.idx()]
}

#[inline(always)]
pub fn castling(rights: CastlingRights) -> u64 {
    KEYS.castling[rights.bits() & 15]
}

#[inline(always)]
pub fn en_passant(sq: Square) -> u64 {
    KEYS.ep_file[sq.file() as usize]
}

/// Key that toggles the side to move.
#[inline(always)]
pub fn side() -> u64 {
    KEYS.black_to_move
}

#[inline(always)]
pub fn turn(color: Color) -> u64 {
    match color {
        Color::White => 0,
        Color::Black => KEYS.black_to_move,
    }
}
