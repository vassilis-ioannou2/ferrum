//! Chess rules for Ferrum.
//!
//! This crate knows everything about *what is legal* in chess and nothing about
//! *what is good*. It provides:
//!
//! * [`Position`] - a compact bitboard position with incremental hashing and a
//!   fully legal move generator, designed for the engine's hot loop.
//! * [`Setup`] - an unrestricted board description used by the position editor.
//!   It can represent any arrangement of pieces and explains why it cannot be
//!   analysed when it is not a legal position.
//! * [`Game`] - a move tree with variations, null moves and board edits.
//! * FEN, SAN, UCI and PGN reading and writing.

pub mod attacks;
mod bitboard;
mod fen;
mod game;
mod magics;
mod movegen;
mod moves;
pub mod pgn;
mod position;
mod san;
mod setup;
mod types;
pub mod zobrist;

pub use bitboard::Bitboard;
pub use fen::FenError;
pub use game::{Game, Node, NodeId, NodeKind};
pub use movegen::{perft, perft_divide};
pub use moves::{Move, MoveList};
pub use position::{DrawReason, Outcome, Position};
pub use san::SanError;
pub use setup::{Problem, Setup, Warning};
pub use types::{CastlingRights, Color, Piece, PieceType, Square};

/// The standard chess starting position.
pub const START_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
