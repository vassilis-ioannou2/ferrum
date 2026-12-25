//! Measures how fast the engine is on this computer.

use crate::args::{Args, fail};
use ferrum_core::{Position, perft, perft_divide};
use ferrum_engine::uci::with_large_stack;
use ferrum_engine::{Engine, Info, Limits, Score, nnue::Evaluator};
use std::hint::black_box;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

const POSITIONS: [(&str, &str); 12] = [
    ("Starting position", "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"),
    ("Sicilian opening", "r1bqkb1r/pp3ppp/2nppn2/8/3NP3/2N1B3/PPP1BPPP/R2QK2R b KQkq - 3 7"),
    ("Closed middlegame", "r1bq1rk1/pp1nppbp/3p1np1/2pP4/2P1P3/2N2N2/PP2BPPP/R1BQ1RK1 w - - 0 9"),
    ("Open middlegame", "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10"),
    ("Many captures", "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1"),
    ("Attack on the king", "r1b2rk1/2q1b1pp/p2ppn2/1p6/3QP3/1BN1B3/PPP3PP/R4RK1 w - - 2 15"),
    ("Queen ending", "8/1p3pk1/p5p1/2q4p/5Q2/6P1/PP3P1P/6K1 w - - 0 32"),
    ("Rook ending", "8/5pk1/p3p1p1/1p1rP2p/1P1R1P1P/P4KP1/8/8 w - - 4 38"),
    ("Minor piece ending", "8/3k1pp1/2p1p2p/p1P1P3/Pn1N1PP1/4K2P/8/8 w - - 0 35"),
    ("Pawn ending", "8/8/1p1k4/p1p2p2/P1P2P2/1P1K4/8/8 b - - 0 45"),
    ("Three queens each", "qqq1k3/8/8/8/8/8/8/QQQ1K3 w - - 0 1"),
    ("Knights only", "nnnnknnn/8/8/8/8/8/8/NNNNKNNN w - - 0 1"),
];

/// For comparing the time that the same amount of work takes.
const MILESTONES: [i32; 2] = [10, 15];

struct Measurement {
    depth: i32,
    seldepth: usize,
    score: Score,
    nodes: u64,
    time: Duration,
    milestones: [Option<Duration>; MILESTONES.len()],
}

fn per_second(count: u64, time: Duration) -> f64 {
    count as f64 / time.as_secs_f64().max(1e-9)
}

fn measure(engine: &mut Engine, fen: &str, time: Duration) -> Measurement {
    let pos = Position::from_fen(fen).expect("the positions are legal");
    engine.clear();
    let limits = Limits { move_time: Some(time), ..Limits::default() };
    let mut milestones = [None; MILESTONES.len()];
    let mut report = |info: &Info| {
        let reached = info.lines.first().map_or(0, |l| l.depth);
        for (milestone, depth) in milestones.iter_mut().zip(MILESTONES) {
            if reached >= depth && milestone.is_none() {
                *milestone = Some(info.time);
            }
        }
    };
    let result = engine.search(&pos, &[], &limits, &AtomicBool::new(false), &mut report);
    let line = &result.lines[0];
    Measurement {
        depth: result.depth,
        seldepth: line.seldepth,
        score: line.score,
        nodes: result.nodes,
        time: result.time,
        milestones,
    }
}

/// Most memory the process has used so far, where the system tells.
fn peak_memory() -> Option<usize> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"))?;
    let kilobytes: usize = line.split_whitespace().next()?.parse().ok()?;
    Some(kilobytes << 10)
}

fn score_text(score: Score) -> String {
    match score {
        Score::Cp(value) => format!("{:+.2}", f64::from(value) / 100.0),
        Score::Mate(moves) => format!("mate {moves}"),
    }
}

fn megabytes(bytes: usize) -> f64 {
    bytes as f64 / f64::from(1 << 20)
}

/// `bench [--seconds S] [--threads N] [--hash MB]`
pub fn command(mut args: Args) {
    let available = std::thread::available_parallelism().map_or(1, |n| n.get());
    let seconds: f64 = args.get("--seconds", 1.0);
    let most_threads: usize = args.get("--threads", available);
    let hash: usize = args.get("--hash", 64);
    args.done();
    let Ok(time) = Duration::try_from_secs_f64(seconds) else {
        fail("--seconds must be a positive number");
    };
    with_large_stack(move || run(time, most_threads.max(1), hash));
}

fn run(time: Duration, most_threads: usize, hash: usize) {
    println!("Move generation");
    for (name, fen, depth) in
        [("Starting position", POSITIONS[0].1, 5), ("Many captures", POSITIONS[4].1, 4)]
    {
        let pos = Position::from_fen(fen).expect("the positions are legal");
        let start = Instant::now();
        let nodes = perft(&pos, depth);
        let speed = per_second(nodes, start.elapsed()) / 1e6;
        println!("  {name:<20} perft {depth} = {nodes:<9} {speed:>7.0} million/s");
    }

    // The incremental update is part of the search speed below; this is the
    // cost of evaluating from scratch.
    let positions: Vec<Position> =
        POSITIONS.iter().filter_map(|(_, fen)| Position::from_fen(fen).ok()).collect();
    let mut evaluator = Evaluator::new();
    let start = Instant::now();
    let mut evaluations = 0;
    while start.elapsed() < Duration::from_millis(300) {
        for pos in &positions {
            evaluator.reset(pos);
            black_box(evaluator.evaluate(pos));
            evaluations += 1;
        }
    }
    let speed = per_second(evaluations, start.elapsed()) / 1e6;
    println!("  Evaluation {speed:>37.1} million/s");

    println!("\nSearch with 1 thread, {hash} MB hash, {:.1} s per position", time.as_secs_f64());
    println!(
        "  {:<20} {:>5} {:>8} {:>11} {:>10} {:>10} {:>10} {:>8}",
        "", "depth", "seldepth", "nodes", "nodes/s", "to depth 10", "to depth 15", "score"
    );
    let mut engine = Engine::new(1, hash);
    let (mut nodes, mut spent, mut depths) = (0, Duration::ZERO, 0);
    for (name, fen) in POSITIONS {
        let m = measure(&mut engine, fen, time);
        let [first, second] = m.milestones.map(|t| match t {
            Some(t) => format!("{:.0} ms", t.as_secs_f64() * 1000.0),
            None => "-".to_string(),
        });
        println!(
            "  {name:<20} {:>5} {:>8} {:>11} {:>10.0} {first:>11} {second:>11} {:>8}",
            m.depth,
            m.seldepth,
            m.nodes,
            per_second(m.nodes, m.time),
            score_text(m.score),
        );
        nodes += m.nodes;
        spent += m.time;
        depths += m.depth;
    }
    println!(
        "  {:<20} {:>5.1} {:>8} {nodes:>11} {:>10.0}",
        "Average",
        f64::from(depths) / POSITIONS.len() as f64,
        "",
        per_second(nodes, spent)
    );

    println!("\nSeveral threads (open middlegame)");
    let mut single = 0.0;
    let mut threads = 1;
    loop {
        engine.set_threads(threads);
        let m = measure(&mut engine, POSITIONS[3].1, time);
        let speed = per_second(m.nodes, m.time);
        if threads == 1 {
            single = speed;
        }
        println!(
            "  {threads:>3} threads  depth {:>3}  {speed:>10.0} nodes/s  {:.1} times one thread",
            m.depth,
            speed / single
        );
        if threads == most_threads {
            break;
        }
        threads = (threads * 2).min(most_threads);
    }

    println!("\nMemory");
    println!("  Hash table      {:>7.1} MB", engine.hash_mb() as f64);
    println!("  Per thread      {:>7.1} MB", megabytes(engine.thread_memory()));
    if let Some(peak) = peak_memory() {
        println!("  Process at most {:>7.1} MB", megabytes(peak));
    }
}

/// `perft DEPTH [--fen FEN] [--divide]`
pub fn perft_command(mut args: Args) {
    let divide = args.flag("--divide");
    let fen = args.text("--fen").unwrap_or_else(|| ferrum_core::START_FEN.to_string());
    let depth: u32 = match args.positional().map(|text| text.parse()) {
        Some(Ok(depth)) if depth <= 20 => depth,
        _ => fail("usage: perft DEPTH [--fen FEN] [--divide]"),
    };
    args.done();
    let pos = Position::from_fen(&fen).unwrap_or_else(|e| fail(e));
    let start = Instant::now();
    let nodes = if divide {
        let moves = perft_divide(&pos, depth);
        for (mv, nodes) in &moves {
            println!("{mv}: {nodes}");
        }
        moves.iter().map(|(_, nodes)| nodes).sum()
    } else {
        perft(&pos, depth)
    };
    let time = start.elapsed();
    println!(
        "{nodes} positions in {:.2} s, {:.0} million/s",
        time.as_secs_f64(),
        per_second(nodes, time) / 1e6
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_are_legal_and_distinct() {
        let mut hashes: Vec<u64> = POSITIONS
            .iter()
            .map(|(name, fen)| match Position::from_fen(fen) {
                Ok(pos) => {
                    assert!(!pos.legal_moves().is_empty(), "{name}");
                    pos.hash()
                }
                Err(e) => panic!("{name}: {e}"),
            })
            .collect();
        hashes.sort_unstable();
        hashes.dedup();
        assert_eq!(hashes.len(), POSITIONS.len());
    }

    #[test]
    fn scores_are_shown_in_pawns() {
        assert_eq!(score_text(Score::Cp(-123)), "-1.23");
        assert_eq!(score_text(Score::Mate(4)), "mate 4");
    }
}
