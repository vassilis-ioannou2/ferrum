//! The Ferrum chess engine.
//!
//! A principal variation search with a shared hash table, and a small neural
//! network that judges positions. The network was trained on games the engine
//! played against itself. See [`Engine`] for the entry point.

pub mod brilliant;
mod cycle;
mod endgame;
mod engine;
mod history;
mod kbnk;
mod kpk;
mod movepick;
pub mod nnue;
pub mod params;
mod score;
mod search;
pub mod system;
mod time;
mod tt;
pub mod uci;

pub use engine::{Engine, Info, Limits, Line, STACK_SIZE, SearchResult};
pub use score::Score;
pub use time::Clock;

/// Hash table size used when nothing else is asked for.
pub const DEFAULT_HASH_MB: usize = 64;
pub const MAX_THREADS: usize = 256;
/// Largest number of candidate moves that can be analysed at once.
pub const MAX_MULTIPV: usize = 64;
