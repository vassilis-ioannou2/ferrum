//! Balanced openings made by playing random moves.
//!
//! This avoids depending on an opening book: a few random moves lead to
//! positions that are varied, and a quick search throws out the lopsided ones.

use crate::args::Args;
use crate::rng::Rng;
use ferrum_core::Position;
use ferrum_engine::{Engine, Limits, Score};
use std::collections::HashSet;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Plays `plies` random legal moves. Returns `None` if the game ended.
pub fn random_position(rng: &mut Rng, plies: usize) -> Option<Position> {
    let mut pos = Position::start();
    for _ in 0..plies {
        let moves = pos.legal_moves();
        if moves.is_empty() {
            return None;
        }
        pos.play(moves[rng.below(moves.len())]);
    }
    (!pos.legal_moves().is_empty()).then_some(pos)
}

/// `openings --count N --plies P --max-score CP --out FILE`
pub fn command(mut args: Args) {
    let count: usize = args.get("--count", 5000);
    let plies: usize = args.get("--plies", 8);
    let max_score: i32 = args.get("--max-score", 90);
    let depth: u32 = args.get("--depth", 9);
    let threads: usize = args.get("--threads", 6);
    let seed: u64 = args.get("--seed", 1);
    let path = args.text("--out").unwrap_or_else(|| "openings.epd".into());
    args.done();

    let found = Mutex::new((HashSet::new(), Vec::new()));
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for t in 0..threads {
            let (found, done) = (&found, &done);
            let search = move || {
                let mut rng = Rng::new(seed.wrapping_mul(1000).wrapping_add(t as u64));
                let mut engine = Engine::new(1, 8);
                let limits = Limits { depth: Some(depth), ..Limits::default() };
                while !done.load(Relaxed) {
                    let extra = rng.below(2);
                    let Some(pos) = random_position(&mut rng, plies + extra) else { continue };
                    let never = AtomicBool::new(false);
                    let result = engine.search(&pos, &[], &limits, &never, &mut |_| {});
                    let balanced = matches!(
                        result.lines.first().map(|l| l.score),
                        Some(Score::Cp(cp)) if cp.abs() <= max_score
                    );
                    if !balanced {
                        continue;
                    }
                    let mut found = found.lock().unwrap();
                    if found.1.len() < count && found.0.insert(pos.hash()) {
                        found.1.push(pos.fen());
                    }
                    if found.1.len() >= count {
                        done.store(true, Relaxed);
                    }
                }
            };
            std::thread::Builder::new()
                .stack_size(ferrum_engine::STACK_SIZE)
                .spawn_scoped(scope, search)
                .expect("cannot start a thread");
        }
    });
    let positions = found.into_inner().unwrap().1;
    let mut file = std::fs::File::create(&path).expect("cannot create the output file");
    file.write_all((positions.join("\n") + "\n").as_bytes()).expect("cannot write");
    println!("wrote {} openings to {path}", positions.len());
}
