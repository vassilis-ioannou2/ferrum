//! Training data from games Ferrum plays against itself.
//!
//! The network learns to predict two things about quiet positions: what a
//! search says about them and how the game ended. No other engine, database or
//! human game is involved.

use crate::args::Args;
use crate::data::{Record, Writer};
use crate::openings::random_position;
use crate::rng::Rng;
use ferrum_core::{Color, Outcome, Piece, PieceType, Position, Setup, Square};
use ferrum_engine::{Engine, Limits, Score};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Where a game started from. Stored with each record.
pub mod origin {
    /// A few random moves from the initial position.
    pub const OPENING: u8 = 0;
    /// Such a position with some pieces removed, added or exchanged.
    pub const EDITED: u8 = 1;
    /// Arbitrary armies on arbitrary squares.
    pub const SCATTERED: u8 = 2;
    /// Few pieces on arbitrary squares.
    pub const ENDGAME: u8 = 3;
}

const HEAVY_FIRST: [PieceType; 5] =
    [PieceType::Queen, PieceType::Rook, PieceType::Bishop, PieceType::Knight, PieceType::Pawn];

fn random_square(rng: &mut Rng, setup: &Setup, kind: PieceType) -> Square {
    loop {
        let sq = Square::new(rng.below(64) as u8);
        let last_rank = sq.rank() == 0 || sq.rank() == 7;
        if setup.board[sq.idx()].is_none() && !(kind == PieceType::Pawn && last_rank) {
            return sq;
        }
    }
}

fn random_color(rng: &mut Rng) -> Color {
    Color::ALL[rng.below(2)]
}

/// A normal position after some surgery.
fn edited(rng: &mut Rng) -> Option<Position> {
    let plies = 6 + rng.below(30);
    let mut setup = random_position(rng, plies)?.to_setup();
    for _ in 0..1 + rng.below(6) {
        let sq = Square::new(rng.below(64) as u8);
        match (rng.below(4), setup.board[sq.idx()]) {
            (0..=1, Some(p)) if p.kind() != PieceType::King => setup.board[sq.idx()] = None,
            (2, Some(p)) if p.kind() != PieceType::King => {
                let kind = HEAVY_FIRST[rng.below(4)];
                setup.board[sq.idx()] = Some(Piece::new(p.color(), kind));
            }
            (3, None) => {
                let kind = HEAVY_FIRST[rng.below(5)];
                let sq = random_square(rng, &setup, kind);
                setup.board[sq.idx()] = Some(Piece::new(random_color(rng), kind));
            }
            _ => {}
        }
    }
    setup.turn = random_color(rng);
    setup.en_passant = None;
    Position::from_setup(&setup).ok()
}

/// Two armies with about the same strength in random places.
fn scattered(rng: &mut Rng, most_pieces: usize) -> Option<Position> {
    let mut setup = Setup::empty();
    for color in Color::ALL {
        let piece = Piece::new(color, PieceType::King);
        let sq = random_square(rng, &setup, PieceType::King);
        setup.board[sq.idx()] = Some(piece);
    }
    // Fill up whichever side is behind, with occasional exceptions.
    let value = |kind| [1, 3, 3, 5, 9, 0][PieceType::idx(kind)];
    let mut strength = [0i32; 2];
    let pieces = 1 + rng.below(most_pieces - 2);
    let pawns_only = rng.below(8) == 0;
    for _ in 0..pieces {
        let behind = if strength[0] <= strength[1] { Color::White } else { Color::Black };
        let color = if rng.below(10) == 0 { random_color(rng) } else { behind };
        let kind = if pawns_only || rng.below(100) < 45 {
            PieceType::Pawn
        } else {
            HEAVY_FIRST[rng.below(4)]
        };
        let sq = random_square(rng, &setup, kind);
        setup.board[sq.idx()] = Some(Piece::new(color, kind));
        strength[color.idx()] += value(kind);
    }
    setup.turn = random_color(rng);
    Position::from_setup(&setup).ok()
}

fn starting_position(rng: &mut Rng) -> Option<(Position, u8)> {
    match rng.below(100) {
        0..80 => {
            let plies = 8 + rng.below(2);
            Some((random_position(rng, plies)?, origin::OPENING))
        }
        80..87 => Some((edited(rng)?, origin::EDITED)),
        87..92 => Some((scattered(rng, 32)?, origin::SCATTERED)),
        _ => Some((scattered(rng, 9)?, origin::ENDGAME)),
    }
}

struct Settings {
    nodes: u64,
}

/// From here on, the outcome is certain and there is hardly anything to learn.
const DECIDED: i32 = 1200;

/// Plays one game and returns its usable positions.
fn play_game(
    engine: &mut Engine,
    rng: &mut Rng,
    settings: &Settings,
    stop: &AtomicBool,
) -> Option<Vec<Record>> {
    let (mut pos, origin) = starting_position(rng)?;
    if pos.outcome().is_some() {
        return None;
    }
    engine.clear();
    let limits = Limits {
        soft_nodes: Some(settings.nodes),
        nodes: Some(settings.nodes * 10),
        ..Limits::default()
    };
    let mut hashes: Vec<u64> = Vec::new();
    let mut records: Vec<(Record, Color)> = Vec::new();
    let (mut decided, mut level) = (0i32, 0);

    let mut result = None;
    for ply in 0..500 {
        if let Some(outcome) = pos.outcome() {
            result = Some(match outcome {
                Outcome::Checkmate { winner } => Some(winner),
                _ => None,
            });
            break;
        }
        if hashes.iter().filter(|h| **h == pos.hash()).count() >= 2 {
            result = Some(None);
            break;
        }
        let found = engine.search(&pos, &hashes, &limits, stop, &mut |_| {});
        if stop.load(Relaxed) {
            return None;
        }
        let best = found.best?;
        let score = match found.lines.first()?.score {
            Score::Cp(cp) => cp,
            Score::Mate(n) => {
                // Mates are trusted.
                let winner = if n > 0 { pos.turn() } else { !pos.turn() };
                result = Some(Some(winner));
                break;
            }
        };
        // Hopelessly lopsided games teach nothing new.
        if ply == 0 && score.abs() > DECIDED {
            return None;
        }
        if !pos.in_check()
            && !best.is_noisy()
            && let Some(record) = Record::new(&pos, score, origin, ply)
        {
            records.push((record, pos.turn()));
        }

        let white_score = if pos.turn() == Color::White { score } else { -score };
        decided = match white_score {
            s if s >= DECIDED => decided.max(0) + 1,
            s if s <= -DECIDED => decided.min(0) - 1,
            _ => 0,
        };
        level = if score.abs() <= 8 && ply >= 60 { level + 1 } else { 0 };
        if decided.abs() >= 4 {
            result = Some(Some(if decided > 0 { Color::White } else { Color::Black }));
            break;
        }
        if level >= 10 {
            result = Some(None);
            break;
        }
        hashes.push(pos.hash());
        pos.play(best);
        if pos.halfmove_clock() == 0 {
            hashes.clear();
        }
    }
    // Games that never end are most likely drawn.
    let winner = result.unwrap_or(None);
    let label = |(mut record, turn): (Record, Color)| {
        record.result = match winner {
            None => 1,
            Some(color) if color == turn => 2,
            Some(_) => 0,
        };
        record
    };
    Some(records.into_iter().map(label).collect())
}

/// `selfplay --out FILE --positions N --nodes N --threads T --seed S`
pub fn command(mut args: Args) {
    let path = PathBuf::from(args.text("--out").unwrap_or_else(|| "selfplay.pack".into()));
    let target: u64 = args.get("--positions", 1_000_000);
    let nodes: u64 = args.get("--nodes", 600);
    let threads: usize = args.get("--threads", 6);
    let minutes: f64 = args.get("--minutes", 1e9);
    let seed: u64 = args.get("--seed", Rng::from_time().next() >> 1);
    args.done();

    let out = Writer::open(&path)
        .unwrap_or_else(|e| crate::args::fail(format!("cannot open {}: {e}", path.display())));
    let out = Mutex::new(out);
    let written = AtomicU64::new(0);
    let games = AtomicU64::new(0);
    let stop = AtomicBool::new(false);
    let start = Instant::now();
    let deadline = start + Duration::from_secs_f64((minutes * 60.0).min(1e9));

    std::thread::scope(|scope| {
        for t in 0..threads {
            let (out, written, games, stop) = (&out, &written, &games, &stop);
            let work = move || {
                let mut rng = Rng::new(seed.wrapping_mul(4096).wrapping_add(t as u64));
                let mut engine = Engine::new(1, 8);
                let settings = Settings { nodes };
                while !stop.load(Relaxed) {
                    let Some(records) = play_game(&mut engine, &mut rng, &settings, stop) else {
                        continue;
                    };
                    if let Err(e) = out.lock().unwrap().add(&records) {
                        eprintln!("cannot write: {e}");
                        stop.store(true, Relaxed);
                    }
                    games.fetch_add(1, Relaxed);
                    let total = written.fetch_add(records.len() as u64, Relaxed);
                    if total >= target || Instant::now() >= deadline {
                        stop.store(true, Relaxed);
                    }
                }
            };
            std::thread::Builder::new()
                .stack_size(ferrum_engine::STACK_SIZE)
                .spawn_scoped(scope, work)
                .expect("cannot start a thread");
        }
        let mut last = Instant::now();
        while !stop.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(200));
            if last.elapsed() >= Duration::from_secs(60) {
                last = Instant::now();
                let n = written.load(Relaxed);
                let rate = n as f64 / start.elapsed().as_secs_f64();
                println!("{n} positions, {} games, {rate:.0}/s", games.load(Relaxed));
            }
        }
    });
    out.into_inner().unwrap().finish().expect("cannot write");
    let n = written.load(Relaxed);
    println!(
        "done: {n} positions from {} games in {:.0}s",
        games.load(Relaxed),
        start.elapsed().as_secs_f64()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_kinds_of_starting_positions_come_up() {
        let mut rng = Rng::new(5);
        let mut kinds = [0; 4];
        for _ in 0..3000 {
            if let Some((pos, origin)) = starting_position(&mut rng) {
                kinds[origin as usize] += 1;
                let fits = pos.occupied().count() as usize <= crate::data::MAX_PIECES;
                assert_eq!(Record::new(&pos, 0, origin, 0).is_some(), fits);
            }
        }
        assert!(kinds.iter().all(|n| *n > 50), "{kinds:?}");
    }
}
