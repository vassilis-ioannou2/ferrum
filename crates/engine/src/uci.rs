//! The Universal Chess Interface, spoken by chess GUIs and match runners.
//!
//! The desktop application uses [`Engine`] directly and does not need this. It
//! exists so that Ferrum can be tested against other engines and used in other
//! programs.

use crate::engine::{Engine, Info, Limits, STACK_SIZE, nodes_per_second};
use crate::time::Clock;
use crate::{DEFAULT_HASH_MB, MAX_MULTIPV, MAX_THREADS, Score};
use ferrum_core::{Position, perft_divide};
use std::io::{BufRead, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const MAX_HASH_MB: usize = 65_536;

/// Positions for [`bench`], covering openings, middlegames, endings and boards
/// that could never come up in a game.
pub const BENCH_POSITIONS: [&str; 24] = [
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    "r1bqkbnr/pp1ppppp/2n5/2p5/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3",
    "r1bq1rk1/ppp2ppp/2np1n2/2b1p3/2B1P3/2PP1N2/PP3PPP/RNBQR1K1 b - - 1 7",
    "rnbq1rk1/pp2ppbp/3p1np1/2p5/2PPP3/2N2N2/PP2BPPP/R1BQK2R w KQ - 0 7",
    "r2qkb1r/pb1n1ppp/2p1pn2/1p6/3P4/2NBPN2/PP3PPP/R1BQ1RK1 b kq - 3 9",
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
    "2rq1rk1/pb1n1ppN/4p3/1pb5/3P1Pn1/P1N5/1PQ1B1PP/R1B2RK1 b - - 0 16",
    "1r1q1rk1/3nbppp/p2pbn2/1p2p3/4P3/PNN1BP2/1PPQ2PP/2KR1B1R w - - 1 14",
    "r2q1rk1/pp1bbppp/2n1pn2/3p4/3P1B2/2NBPN2/PP3PPP/2RQ1RK1 w - - 4 11",
    "3r1rk1/1bq1bppp/p3pn2/1p6/3BP3/P1N2P2/1PQ3PP/2R2BKR b - - 2 18",
    "2r3k1/pp3ppp/2n1b3/3p4/3P4/2P1BN2/r4PPP/1R2R1K1 w - - 0 20",
    "8/5pk1/p3p1p1/1p1rP2p/1P1R1P1P/P4KP1/8/8 w - - 4 38",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "8/8/1p1k4/p1p2p2/P1P2P2/1P1K4/8/8 b - - 0 45",
    "4r1k1/5pp1/7p/p1pP4/P1P2q2/1P3P2/3Q2PP/4R1K1 b - - 0 31",
    "8/3k4/1p2p3/pPp1Pp2/P1P2Pp1/3KN1P1/8/2b5 w - - 0 50",
    "5k2/8/8/3B4/4N3/8/8/K7 w - - 0 1",
    "8/8/4kpp1/3p1b2/p6P/2B5/6P1/6K1 b - - 0 47",
    "r1b2rk1/2q1b1pp/p2ppn2/1p6/3QP3/1BN1B3/PPP3PP/R4RK1 w - - 2 15",
    "3rr1k1/pp3pp1/1qn2np1/8/3p4/PP1R1P2/2P1NQPP/R1B3K1 b - - 0 22",
    "2k5/3n4/8/8/1QQQ4/8/8/3K4 b - - 0 1",
    "nnnnknnn/pppppppp/8/8/8/8/PPPPPPPP/2BQKB2 w - - 0 1",
    "4k3/1r1r1r2/8/8/8/8/2B1B1B1/4K3 w - - 0 1",
];

/// Searches the bench positions one after another to a fixed depth. The number
/// of nodes only changes when the behaviour of the engine changes.
pub fn bench(depth: u32, threads: usize, hash_mb: usize) -> (u64, Duration) {
    let mut engine = Engine::new(threads, hash_mb);
    let limits = Limits { depth: Some(depth), ..Limits::default() };
    let mut nodes = 0;
    let start = Instant::now();
    for fen in BENCH_POSITIONS {
        let pos = Position::from_fen(fen).expect("bench positions are legal");
        engine.clear();
        nodes += engine.search(&pos, &[], &limits, &AtomicBool::new(false), &mut |_| {}).nodes;
    }
    (nodes, start.elapsed())
}

/// The engine is handed to a thread for the duration of a search.
enum State {
    Idle(Box<Engine>),
    Searching {
        thread: JoinHandle<Box<Engine>>,
        stop: Arc<AtomicBool>,
        /// It may never come to an end by itself.
        endless: bool,
    },
    /// Only while switching between the other two.
    Gone,
}

struct Session {
    state: State,
    pos: Position,
    /// The position before the last move, if there was one.
    before: Option<Position>,
    hashes: Vec<u64>,
    threads: usize,
    hash_mb: usize,
    multipv: usize,
    overhead: Duration,
    brilliant: bool,
}

/// Prints a line and flushes, as the other side waits for it.
fn say(text: std::fmt::Arguments) {
    let mut out = std::io::stdout().lock();
    // There is nobody left to tell if writing fails.
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

/// Reads commands from standard input until `quit` or the end of input.
pub fn run() {
    let mut session = Session {
        state: State::Idle(Box::new(Engine::new(1, DEFAULT_HASH_MB))),
        pos: Position::start(),
        before: None,
        hashes: Vec::new(),
        threads: 1,
        hash_mb: DEFAULT_HASH_MB,
        multipv: 1,
        overhead: Duration::from_millis(20),
        brilliant: false,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        session.command(&args.join(" "));
        session.finish(false);
        return;
    }
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if !session.command(&line) {
            session.finish(true);
            return;
        }
    }
    // The input ended. Let a limited search finish, so that commands can be
    // piped into the engine.
    let endless = matches!(session.state, State::Searching { endless: true, .. });
    session.finish(endless);
}

impl Session {
    /// Waits for a running search, interrupting it if `interrupt` is set.
    fn finish(&mut self, interrupt: bool) {
        if let State::Searching { .. } = self.state {
            let State::Searching { thread, stop, .. } =
                std::mem::replace(&mut self.state, State::Gone)
            else {
                return;
            };
            if interrupt {
                stop.store(true, Relaxed);
            }
            let engine = thread.join().unwrap_or_else(|_| {
                say(format_args!("info string the search failed; starting afresh"));
                Box::new(Engine::new(self.threads, self.hash_mb))
            });
            self.state = State::Idle(engine);
        }
    }

    fn engine(&mut self) -> &mut Engine {
        self.finish(true);
        match &mut self.state {
            State::Idle(engine) => engine,
            _ => unreachable!("the search has just been finished"),
        }
    }

    /// Returns false when it is time to quit.
    fn command(&mut self, line: &str) -> bool {
        let mut words = line.split_whitespace();
        let Some(command) = words.next() else { return true };
        match command {
            "uci" => {
                say(format_args!("id name Ferrum {}", env!("CARGO_PKG_VERSION")));
                say(format_args!("id author the Ferrum developers"));
                let hash = DEFAULT_HASH_MB;
                say(format_args!(
                    "option name Hash type spin default {hash} min 1 max {MAX_HASH_MB}"
                ));
                say(format_args!(
                    "option name Threads type spin default 1 min 1 max {MAX_THREADS}"
                ));
                say(format_args!(
                    "option name MultiPV type spin default 1 min 1 max {MAX_MULTIPV}"
                ));
                say(format_args!("option name Move Overhead type spin default 20 min 0 max 5000"));
                say(format_args!("option name Clear Hash type button"));
                say(format_args!("option name Brilliant type check default false"));
                #[cfg(feature = "tune")]
                for p in crate::params::ALL {
                    say(format_args!(
                        "option name {} type spin default {} min {} max {}",
                        p.name, p.value, p.min, p.max
                    ));
                }
                say(format_args!("uciok"));
            }
            "isready" => say(format_args!("readyok")),
            "ucinewgame" => self.engine().clear(),
            "setoption" => self.set_option(line),
            "position" => {
                self.finish(true);
                if let Err(problem) = self.set_position(line) {
                    say(format_args!("info string {problem}"));
                }
            }
            "go" => self.go(&words.collect::<Vec<_>>()),
            "stop" => self.finish(true),
            "quit" => return false,
            "bench" => {
                let mut number =
                    |default: usize| words.next().and_then(|w| w.parse().ok()).unwrap_or(default);
                let (depth, threads, hash) = (number(12), number(1), number(16));
                let (nodes, time) = with_large_stack(move || bench(depth as u32, threads, hash));
                say(format_args!("{nodes} nodes {} nps", nodes_per_second(nodes, time)));
            }
            "d" => {
                say(format_args!("{}\n{}\nkey {:016x}", self.pos, self.pos.fen(), self.pos.hash()));
            }
            "eval" => {
                let mut evaluator = crate::nnue::Evaluator::new();
                evaluator.reset(&self.pos);
                let score = Score::Cp(evaluator.evaluate(&self.pos));
                say(format_args!("{score} for the side to move"));
            }
            _ => say(format_args!("info string unknown command: {command}")),
        }
        true
    }

    fn set_option(&mut self, line: &str) {
        let rest = line.trim_start().strip_prefix("setoption").unwrap_or("").trim();
        let rest = rest.strip_prefix("name").unwrap_or(rest).trim();
        let (name, value) = match rest.split_once(" value ") {
            Some((name, value)) => (name.trim(), value.trim()),
            None => (rest, ""),
        };
        let number = value.parse::<usize>();
        match (name.to_ascii_lowercase().as_str(), number) {
            ("hash", Ok(n)) => {
                self.hash_mb = n.clamp(1, MAX_HASH_MB);
                let megabytes = self.hash_mb;
                self.engine().set_hash_mb(megabytes);
            }
            ("threads", Ok(n)) => {
                self.threads = n;
                self.engine().set_threads(n);
            }
            ("multipv", Ok(n)) => self.multipv = n.clamp(1, MAX_MULTIPV),
            ("move overhead", Ok(n)) => self.overhead = Duration::from_millis(n.min(5000) as u64),
            ("clear hash", _) => self.engine().clear(),
            ("brilliant", _) if value == "true" || value == "false" => {
                self.brilliant = value == "true";
            }
            #[cfg(feature = "tune")]
            _ if value.parse().is_ok_and(|v| crate::params::set(name, v)) => {}
            _ => say(format_args!("info string cannot set option {name} to {value:?}")),
        }
    }

    fn set_position(&mut self, line: &str) -> Result<(), String> {
        let rest = line.trim_start().strip_prefix("position").unwrap_or("").trim();
        let (setup, moves) = match rest.split_once("moves") {
            Some((setup, moves)) => (setup.trim(), moves),
            None => (rest, ""),
        };
        let mut pos = match setup.strip_prefix("fen") {
            Some(fen) => Position::from_fen(fen.trim()).map_err(|e| e.to_string())?,
            None if setup == "startpos" => Position::start(),
            None => return Err(format!("cannot understand position {setup:?}")),
        };
        let mut hashes = Vec::new();
        let mut before = None;
        for text in moves.split_whitespace() {
            let mv = pos.parse_uci(text).ok_or_else(|| format!("illegal move {text}"))?;
            hashes.push(pos.hash());
            before = Some(pos);
            pos.play(mv);
            if pos.halfmove_clock() == 0 {
                hashes.clear();
            }
        }
        self.pos = pos;
        self.before = before;
        self.hashes = hashes;
        Ok(())
    }

    fn go(&mut self, words: &[&str]) {
        let value = |name: &str| -> Option<i64> {
            let at = words.iter().position(|w| *w == name)?;
            words.get(at + 1)?.parse().ok()
        };
        if let Some(depth) = value("perft") {
            let start = Instant::now();
            let mut total = 0;
            for (mv, nodes) in perft_divide(&self.pos, depth.clamp(1, 20) as u32) {
                say(format_args!("{mv}: {nodes}"));
                total += nodes;
            }
            say(format_args!("\n{total} nodes in {} ms", start.elapsed().as_millis()));
            return;
        }
        let ms = |n: i64| Duration::from_millis(n.max(0) as u64);
        let white = self.pos.turn().is_white();
        let remaining = value(if white { "wtime" } else { "btime" });
        let limits = Limits {
            depth: value("depth").map(|n| n.clamp(1, 1000) as u32),
            nodes: value("nodes").map(|n| n.max(1) as u64),
            soft_nodes: value("softnodes").map(|n| n.max(1) as u64),
            move_time: value("movetime").map(ms),
            until_clear: None,
            clock: remaining.map(|n| Clock {
                remaining: ms(n),
                increment: ms(value(if white { "winc" } else { "binc" }).unwrap_or(0)),
                moves_to_go: value("movestogo").map(|n| n.clamp(1, 1000) as u32),
            }),
            overhead: self.overhead,
            multipv: self.multipv,
            only: match words.iter().position(|w| *w == "searchmoves") {
                Some(at) => words[at + 1..].iter().map_while(|w| self.pos.parse_uci(w)).collect(),
                None => Vec::new(),
            },
        };
        // How soon the mate has to come that is being looked for.
        let mate = value("mate").map(|n| n.clamp(1, 1000) as i32);
        let endless = !limits.is_limited() || words.contains(&"infinite");

        self.finish(true);
        let State::Idle(mut engine) = std::mem::replace(&mut self.state, State::Gone) else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (pos, hashes, flag) = (self.pos, self.hashes.clone(), stop.clone());
        let (before, brilliant) = (self.before, self.brilliant);
        let work = move || {
            let mut last_counters = Instant::now();
            let mut report = |info: &Info| {
                let score = info.lines.first().map(|line| line.score);
                if matches!(score, Some(Score::Mate(n)) if n > 0 && mate.is_some_and(|m| n <= m)) {
                    flag.store(true, Relaxed);
                }
                if info.new_lines {
                    print_info(info);
                } else if last_counters.elapsed() >= Duration::from_secs(1) {
                    last_counters = Instant::now();
                    say(format_args!(
                        "info depth {} nodes {} nps {} hashfull {} time {}",
                        info.depth,
                        info.nodes,
                        info.nodes_per_second(),
                        info.hash_permille,
                        info.time.as_millis(),
                    ));
                }
            };
            let result = if brilliant {
                let before = before.as_ref();
                engine.search_for_brilliance(&pos, before, &hashes, &limits, &flag, &mut report)
            } else {
                engine.search(&pos, &hashes, &limits, &flag, &mut report)
            };
            if result.is_brilliant() {
                say(format_args!("info string brilliant"));
            }
            // The protocol does not allow an answer before `stop`.
            while endless && mate.is_none() && !flag.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
            }
            match (result.best, result.lines.first().and_then(|l| l.pv.get(1))) {
                (Some(best), Some(reply)) => say(format_args!("bestmove {best} ponder {reply}")),
                (Some(best), None) => say(format_args!("bestmove {best}")),
                (None, _) => say(format_args!("bestmove (none)")),
            }
            engine
        };
        let thread = std::thread::Builder::new()
            .name("search".into())
            .stack_size(STACK_SIZE)
            .spawn(work)
            .expect("the system can start a thread");
        self.state = State::Searching { thread, stop, endless };
    }
}

fn print_info(info: &Info) {
    use std::fmt::Write;
    let mut text = String::new();
    for (i, line) in info.lines.iter().enumerate() {
        if i > 0 {
            text.push('\n');
        }
        let _ = write!(
            text,
            "info depth {} seldepth {} multipv {} score {} nodes {} nps {} hashfull {} time {} pv",
            line.depth,
            line.seldepth,
            i + 1,
            line.score,
            info.nodes,
            info.nodes_per_second(),
            info.hash_permille,
            info.time.as_millis(),
        );
        for mv in &line.pv {
            let _ = write!(text, " {mv}");
        }
    }
    if !text.is_empty() {
        say(format_args!("{text}"));
    }
}

/// Runs `work` on a thread whose stack is large enough for a search.
pub fn with_large_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(work)
        .expect("the system can start a thread")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}
