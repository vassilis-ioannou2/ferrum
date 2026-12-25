//! Matches between UCI engines.
//!
//! Used to find out whether a change makes Ferrum stronger, and to compare it
//! with other engines. This is the only place where other engines are involved
//! in any way, and only as opponents.

use crate::args::{Args, fail};
use crate::rng::Rng;
use crate::stats::Tally;
use ferrum_core::{Color, Outcome, Position};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Contestant {
    pub name: String,
    pub command: String,
    pub options: Vec<(String, String)>,
    pub pace: Pace,
}

/// How much an engine may think per move.
#[derive(Clone, Copy, Debug)]
pub enum Pace {
    Nodes(u64),
    Clock { base: Duration, increment: Duration },
    MoveTime(Duration),
}

impl Pace {
    /// Understands `nodes=N`, `ms=N` and `SECONDS+INCREMENT`.
    pub fn parse(text: &str) -> Option<Pace> {
        if let Some(nodes) = text.strip_prefix("nodes=") {
            return Some(Pace::Nodes(nodes.parse().ok()?));
        }
        if let Some(ms) = text.strip_prefix("ms=") {
            return Some(Pace::MoveTime(Duration::from_millis(ms.parse().ok()?)));
        }
        let (base, increment) = text.split_once('+')?;
        Some(Pace::Clock {
            base: Duration::try_from_secs_f64(base.parse().ok()?).ok()?,
            increment: Duration::try_from_secs_f64(increment.parse().ok()?).ok()?,
        })
    }
}

/// A running engine process.
pub struct Player {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    line: String,
    /// The options the engine offers, as it described them.
    pub offers: Vec<String>,
}

struct Answer {
    mv: String,
    /// From the engine's own point of view; mates count as large values.
    score: Option<i32>,
    depth: u32,
    nps: u64,
}

impl Player {
    pub fn start(contestant: &Contestant) -> std::io::Result<Player> {
        let mut words = contestant.command.split_whitespace();
        let mut child = Command::new(words.next().unwrap_or(""))
            .args(words)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take().expect("piped");
        let output = BufReader::new(child.stdout.take().expect("piped"));
        let mut player = Player { child, input, output, line: String::new(), offers: Vec::new() };
        player.send("uci")?;
        loop {
            let line = player.read()?.to_string();
            if line == "uciok" {
                break;
            }
            if let Some(option) = line.strip_prefix("option ") {
                player.offers.push(option.to_string());
            }
        }
        for (name, value) in &contestant.options {
            player.set(name, value)?;
        }
        player.send("isready")?;
        player.wait_for("readyok")?;
        Ok(player)
    }

    pub fn set(&mut self, name: &str, value: &str) -> std::io::Result<()> {
        self.send(&format!("setoption name {name} value {value}"))
    }

    fn send(&mut self, text: &str) -> std::io::Result<()> {
        self.input.write_all(format!("{text}\n").as_bytes())?;
        self.input.flush()
    }

    fn read(&mut self) -> std::io::Result<&str> {
        self.line.clear();
        if self.output.read_line(&mut self.line)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        Ok(self.line.trim())
    }

    fn wait_for(&mut self, word: &str) -> std::io::Result<()> {
        while self.read()?.split_whitespace().next() != Some(word) {}
        Ok(())
    }

    fn think(&mut self, position: &str, go: &str) -> std::io::Result<Answer> {
        self.send(position)?;
        self.send(go)?;
        let mut answer = Answer { mv: String::new(), score: None, depth: 0, nps: 0 };
        loop {
            let line = self.read()?;
            let mut words = line.split_whitespace();
            match words.next() {
                Some("bestmove") => {
                    answer.mv = words.next().unwrap_or("").to_string();
                    return Ok(answer);
                }
                Some("info") => {
                    while let Some(word) = words.next() {
                        match word {
                            "string" | "pv" => break,
                            "depth" => {
                                answer.depth =
                                    words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
                            }
                            "nps" => {
                                answer.nps = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
                            }
                            "score" => {
                                let kind = words.next();
                                let value: i32 =
                                    words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
                                answer.score = Some(match kind {
                                    Some("mate") if value > 0 => 100_000 - value,
                                    Some("mate") => -100_000 - value,
                                    _ => value,
                                });
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.send("quit");
        // Give it a moment to leave on its own before insisting.
        for _ in 0..50 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Win(Color),
    Draw,
}

#[derive(Default)]
pub struct Observations {
    moves: [AtomicU64; 2],
    depth: [AtomicU64; 2],
    nps: [AtomicU64; 2],
    time_losses: [AtomicU64; 2],
    failures: [AtomicU64; 2],
}

/// Reads the starting positions for games, in random order.
pub fn read_openings(path: &str, seed: u64) -> Vec<Position> {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|e| fail(format!("cannot read {path}: {e}")));
    let mut positions: Vec<Position> =
        text.lines().filter_map(|line| Position::from_fen(line.trim()).ok()).collect();
    if positions.is_empty() {
        fail(format!("no usable openings in {path}"));
    }
    Rng::new(seed).shuffle(&mut positions);
    positions
}

/// Plays an opening twice with swapped colours. Returns the points of the first
/// player in each game, in half points.
pub fn play_pair(
    players: &mut [Player; 2],
    paces: [Pace; 2],
    opening: &Position,
    seen: &Observations,
    mut record: Option<&mut Vec<String>>,
) -> std::io::Result<[u32; 2]> {
    let mut points = [0; 2];
    for (white, points) in points.iter_mut().enumerate() {
        *points = match play(players, paces, white, opening, seen, record.as_deref_mut())? {
            Ending::Draw => 1,
            Ending::Win(color) if (color == Color::White) == (white == 0) => 2,
            Ending::Win(_) => 0,
        };
    }
    Ok(points)
}

/// Plays one game. `white` is the index of the contestant with the white
/// pieces.
fn play(
    players: &mut [Player; 2],
    paces: [Pace; 2],
    white: usize,
    opening: &Position,
    seen: &Observations,
    pgn: Option<&mut Vec<String>>,
) -> std::io::Result<Ending> {
    for player in players.iter_mut() {
        player.send("ucinewgame")?;
        player.send("isready")?;
        player.wait_for("readyok")?;
    }
    let mut pos = *opening;
    let mut hashes = vec![pos.hash()];
    let start = format!("position fen {} moves", opening.fen());
    let mut moves = String::new();
    let mut clocks = [Duration::ZERO; 2];
    for (clock, pace) in clocks.iter_mut().zip(paces) {
        if let Pace::Clock { base, .. } = pace {
            *clock = base;
        }
    }
    let mut record = Vec::new();
    // Consecutive plies with a decided or a dead equal evaluation.
    let (mut decided, mut level) = (0i32, 0);

    let ending = 'game: {
        for ply in 0.. {
            if let Some(outcome) = pos.outcome() {
                break 'game match outcome {
                    Outcome::Checkmate { winner } => Ending::Win(winner),
                    _ => Ending::Draw,
                };
            }
            let repeated = hashes.iter().filter(|h| **h == pos.hash()).count();
            if repeated >= 3 || ply >= 600 {
                break 'game Ending::Draw;
            }

            let side = pos.turn();
            let who = if side == Color::White { white } else { 1 - white };
            let go = match paces[who] {
                Pace::Nodes(n) => format!("go nodes {n}"),
                Pace::MoveTime(t) => format!("go movetime {}", t.as_millis()),
                Pace::Clock { increment, .. } => {
                    let (w, b) = (clocks[white], clocks[1 - white]);
                    let inc = increment.as_millis();
                    format!(
                        "go wtime {} btime {} winc {inc} binc {inc}",
                        w.as_millis(),
                        b.as_millis()
                    )
                }
            };
            let position = if moves.is_empty() {
                start.trim_end_matches(" moves").to_string()
            } else {
                format!("{start}{moves}")
            };
            let begin = Instant::now();
            let answer = match players[who].think(&position, &go) {
                Ok(answer) => answer,
                Err(e) => {
                    seen.failures[who].fetch_add(1, Relaxed);
                    return Err(e);
                }
            };
            let took = begin.elapsed();
            if let Pace::Clock { increment, .. } = paces[who] {
                if took > clocks[who] + Duration::from_millis(5) {
                    seen.time_losses[who].fetch_add(1, Relaxed);
                    break 'game Ending::Win(!side);
                }
                clocks[who] = clocks[who].saturating_sub(took) + increment;
            }
            seen.moves[who].fetch_add(1, Relaxed);
            seen.depth[who].fetch_add(u64::from(answer.depth), Relaxed);
            seen.nps[who].fetch_add(answer.nps, Relaxed);

            let Some(mv) = pos.parse_uci(&answer.mv) else {
                eprintln!("illegal move {} in {}", answer.mv, pos.fen());
                seen.failures[who].fetch_add(1, Relaxed);
                break 'game Ending::Win(!side);
            };
            record.push(pos.san(mv));
            moves.push(' ');
            moves.push_str(&answer.mv);
            pos.play(mv);
            if pos.halfmove_clock() == 0 {
                hashes.clear();
            }
            hashes.push(pos.hash());

            // Stop when both sides agree about the result for a while.
            let score = answer.score.unwrap_or(0) * if side == Color::White { 1 } else { -1 };
            decided = match score {
                s if s >= 1000 => decided.max(0) + 1,
                s if s <= -1000 => decided.min(0) - 1,
                _ => 0,
            };
            level = if score.abs() <= 8 && ply >= 60 { level + 1 } else { 0 };
            if decided.abs() >= 6 {
                break 'game Ending::Win(if decided > 0 { Color::White } else { Color::Black });
            }
            if level >= 10 {
                break 'game Ending::Draw;
            }
        }
        unreachable!("the loop only ends by leaving the block")
    };
    if let Some(pgn) = pgn {
        pgn.push(format!("[FEN \"{}\"] {} {ending:?}", opening.fen(), record.join(" ")));
    }
    Ok(ending)
}

/// Reads `name value` lines as written by the tuner.
fn read_params(path: &str) -> Vec<(String, String)> {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|e| fail(format!("cannot read {path}: {e}")));
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let (name, value) = (words.next()?, words.next()?.parse::<f64>().ok()?);
            Some((name.to_string(), format!("{value:.0}")))
        })
        .collect()
}

/// `match --a CMD --b CMD --tc nodes=N|ms=N|BASE+INC [--sprt ELO0,ELO1] ...`
pub fn command(mut args: Args) {
    let a = args.text("--a").unwrap_or_else(|| fail("--a: engine command missing"));
    let b = args.text("--b").unwrap_or_else(|| fail("--b: engine command missing"));
    let pace = args.text("--tc").unwrap_or_else(|| "nodes=10000".into());
    let pace_a = args.text("--tc-a").unwrap_or_else(|| pace.clone());
    let pace_b = args.text("--tc-b").unwrap_or_else(|| pace.clone());
    let games: usize = args.get("--games", 1000);
    let concurrency: usize = args.get("--concurrency", 6);
    let hash: usize = args.get("--hash", 16);
    let openings = args.text("--openings").unwrap_or_else(|| fail("--openings: file missing"));
    let sprt = args.text("--sprt").map(|text| {
        text.split_once(',')
            .and_then(|(x, y)| Some((x.parse::<f64>().ok()?, y.parse::<f64>().ok()?)))
            .unwrap_or_else(|| fail("--sprt expects ELO0,ELO1"))
    });
    let seed: u64 = args.get("--seed", 7);
    let pgn = args.text("--record");
    let mut options = [Vec::new(), Vec::new()];
    for (i, flag) in ["--option-a", "--option-b"].into_iter().enumerate() {
        options[i].push(("Hash".to_string(), hash.to_string()));
        while let Some(text) = args.text(flag) {
            match text.split_once('=') {
                Some((name, value)) => options[i].push((name.into(), value.into())),
                None => fail(format!("{flag} expects NAME=VALUE")),
            }
        }
    }
    for (options, flag) in options.iter_mut().zip(["--params-a", "--params-b"]) {
        if let Some(path) = args.text(flag) {
            options.extend(read_params(&path));
        }
    }
    let seconds: f64 = args.get("--seconds", f64::INFINITY);
    let quiet = args.flag("--quiet");
    args.done();

    let parse = |text: &str| Pace::parse(text).unwrap_or_else(|| fail(format!("bad pace {text}")));
    let [options_a, options_b] = options;
    let contestants = [
        Contestant { name: "A".into(), command: a, options: options_a, pace: parse(&pace_a) },
        Contestant { name: "B".into(), command: b, options: options_b, pace: parse(&pace_b) },
    ];
    let positions = read_openings(&openings, seed);

    let tally = Mutex::new((Tally::default(), Instant::now()));
    let records = Mutex::new(Vec::new());
    let next = AtomicUsize::new(0);
    let over = AtomicBool::new(false);
    let seen = Observations::default();
    let start = Instant::now();
    let bound = 0.95f64 / 0.05;
    let summary = |tally: &Tally| {
        let (elo, margin) = tally.elo();
        let mut text = format!(
            "{} games  +{} ={} -{}  Elo {elo:+.1} ±{margin:.1}  pairs {:?}",
            tally.games(),
            tally.wins,
            tally.draws,
            tally.losses,
            tally.pairs
        );
        if let Some((e0, e1)) = sprt {
            text += &format!("  LLR {:+.2} [{e0}, {e1}]", tally.llr(e0, e1));
        }
        text + &format!("  {:.0}s", start.elapsed().as_secs_f64())
    };

    std::thread::scope(|scope| {
        for _ in 0..concurrency.max(1) {
            scope.spawn(|| {
                let paces = [contestants[0].pace, contestants[1].pace];
                let launch = || {
                    let start = |c: &Contestant| {
                        Player::start(c).unwrap_or_else(|e| {
                            fail(format!("cannot start engine {} ({}): {e}", c.name, c.command))
                        })
                    };
                    [start(&contestants[0]), start(&contestants[1])]
                };
                let mut players = launch();
                while !over.load(Relaxed) && start.elapsed().as_secs_f64() < seconds {
                    let pair = next.fetch_add(1, Relaxed);
                    if pair * 2 >= games {
                        break;
                    }
                    let opening = &positions[pair % positions.len()];
                    let mut lines = Vec::new();
                    let log = pgn.is_some().then_some(&mut lines);
                    let points = match play_pair(&mut players, paces, opening, &seen, log) {
                        Ok(points) => points,
                        Err(e) => {
                            eprintln!("a game was aborted: {e}");
                            players = launch();
                            continue;
                        }
                    };
                    if pgn.is_some() {
                        records.lock().unwrap().append(&mut lines);
                    }
                    let mut state = tally.lock().unwrap();
                    state.0.add(points[0], points[1]);
                    if let Some((e0, e1)) = sprt
                        && state.0.games() >= 40
                    {
                        let llr = state.0.llr(e0, e1);
                        if llr.abs() >= bound.ln() {
                            over.store(true, Relaxed);
                        }
                    }
                    if !quiet && state.1.elapsed() >= Duration::from_secs(20) {
                        state.1 = Instant::now();
                        println!("{}", summary(&state.0));
                    }
                }
            });
        }
    });

    let tally = tally.into_inner().unwrap().0;
    println!("final: {}", summary(&tally));
    if let Some((e0, e1)) = sprt {
        let llr = tally.llr(e0, e1);
        let verdict = if llr >= bound.ln() {
            "ACCEPTED"
        } else if llr <= -bound.ln() {
            "REJECTED"
        } else {
            "undecided"
        };
        println!("SPRT: {verdict}");
    }
    for (i, c) in contestants.iter().enumerate() {
        let moves = seen.moves[i].load(Relaxed).max(1);
        println!(
            "{}: depth {:.1}, {:.0} knps, {} losses on time, {} failures  ({})",
            c.name,
            seen.depth[i].load(Relaxed) as f64 / moves as f64,
            seen.nps[i].load(Relaxed) as f64 / moves as f64 / 1000.0,
            seen.time_losses[i].load(Relaxed),
            seen.failures[i].load(Relaxed),
            c.command,
        );
    }
    if let Some(path) = pgn {
        let text = records.into_inner().unwrap().join("\n") + "\n";
        if let Err(e) = std::fs::write(&path, text) {
            eprintln!("cannot write {path}: {e}");
        }
    }
}
