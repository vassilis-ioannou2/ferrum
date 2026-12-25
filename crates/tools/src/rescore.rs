//! Judges stored training positions again.
//!
//! The scores in a file come from the engine as it was when the games were played. A
//! stronger engine knows better, and asking it again takes much less time than playing
//! new games. How the games ended stays as it is.

use crate::args::{Args, fail};
use crate::data::{self, Record, Writer};
use ferrum_core::{Position, Setup};
use ferrum_engine::{Engine, Limits, Score};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

/// The record with a new score, if the position is still a quiet one.
fn rescored(engine: &mut Engine, record: &Record, limits: &Limits) -> Option<Record> {
    let mut setup = Setup::empty();
    for (piece, sq) in record.pieces() {
        setup.set(sq, Some(piece));
    }
    setup.halfmove_clock = record.halfmove_clock.into();
    let pos = Position::from_setup(&setup).ok()?;
    let found = engine.search(&pos, &[], limits, &AtomicBool::new(false), &mut |_| {});
    match found.lines.first()?.score {
        Score::Cp(score) if !found.best?.is_noisy() => {
            let mut record = *record;
            record.score = score as i16;
            Some(record)
        }
        _ => None,
    }
}

/// `rescore --data FILE --out FILE --nodes N --threads T`
pub fn command(mut args: Args) {
    let data = PathBuf::from(args.text("--data").unwrap_or_else(|| fail("--data: file missing")));
    let out = PathBuf::from(args.text("--out").unwrap_or_else(|| fail("--out: file missing")));
    let nodes: u64 = args.get("--nodes", 400);
    let threads: usize = args.get("--threads", 6);
    args.done();

    let unusable = |e: std::io::Error| -> ! { fail(format!("cannot use the files: {e}")) };
    let blocks = data::open(&data).unwrap_or_else(|e| unusable(e));
    let writer = Mutex::new((Writer::open(&out).unwrap_or_else(|e| unusable(e)), 0));
    let limits = Limits { soft_nodes: Some(nodes), nodes: Some(nodes * 10), ..Limits::default() };
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let work = || {
                let mut engine = Engine::new(1, 8);
                let mut records = Vec::new();
                while let Some(block) = blocks.get(next.fetch_add(1, Relaxed)) {
                    records.clear();
                    block.unpack(&mut records).unwrap_or_else(|e| unusable(e));
                    let new: Vec<Record> =
                        records.iter().filter_map(|r| rescored(&mut engine, r, &limits)).collect();
                    let (writer, written) = &mut *writer.lock().unwrap();
                    writer.add(&new).unwrap_or_else(|e| unusable(e));
                    *written += new.len();
                    let rate = *written as f64 / start.elapsed().as_secs_f64();
                    println!("{written} positions, {rate:.0}/s");
                }
            };
            std::thread::Builder::new()
                .stack_size(ferrum_engine::STACK_SIZE)
                .spawn_scoped(scope, work)
                .expect("cannot start a thread");
        }
    });
    let (writer, written) = writer.into_inner().unwrap();
    writer.finish().unwrap_or_else(|e| unusable(e));
    println!("done: {written} positions in {:.0}s", start.elapsed().as_secs_f64());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_score_is_corrected() {
        let judge = |fen: &str| {
            let pos = Position::from_fen(fen).unwrap();
            let mut record = Record::new(&pos, -700, 1, 30).unwrap();
            record.result = 2;
            let limits = Limits { nodes: Some(1_000), ..Limits::default() };
            let new = std::thread::Builder::new()
                .stack_size(ferrum_engine::STACK_SIZE)
                .spawn(move || rescored(&mut Engine::new(1, 1), &record, &limits));
            new.unwrap().join().unwrap().map(|new| (new, record))
        };
        // Black is a rook ahead and to move.
        let (mut new, old) = judge("r5k1/5ppp/8/8/8/7P/5PP1/6K1 b - - 3 40").unwrap();
        assert!(new.score > 300, "{}", new.score);
        new.score = old.score;
        assert_eq!(new, old, "the rest stays as it is");
        // The best move is a capture, so this is not a quiet position.
        assert!(judge("6k1/5ppp/8/3q4/4P3/8/5PPP/6K1 w - - 0 1").is_none());
    }
}
