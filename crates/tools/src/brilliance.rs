//! Measures what the mode for brilliant moves achieves: how many of them there
//! are in a game, and what they cost.
//!
//! The same openings are played with the mode and without it. What counts is not
//! what the engine thinks but what happens in the game: the opponent has to take
//! what is offered, it must not come back soon, and a separate and deeper search
//! has to find the sacrifice sound.

use crate::args::{Args, fail};
use crate::openings::random_position;
use crate::rng::Rng;
use ferrum_core::{Color, Move, Outcome, Position};
use ferrum_engine::brilliant::{Sacrifice, is_sacrifice};
use ferrum_engine::{Engine, Limits, STACK_SIZE, Score};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

/// Longer games count as draws.
const MOST_PLIES: usize = 400;

#[derive(Clone, Copy)]
struct Settings {
    /// Per move of the engine under test.
    nodes: u64,
    /// Per judged move.
    judge: u64,
    opponent: Opponent,
    /// Random plies at the beginning of each game.
    plies: usize,
    /// Memory for the engine under test and for the judge, in megabytes.
    hash: usize,
    /// Print what every sacrifice was worth.
    raw: bool,
}

#[derive(Clone, Copy)]
struct Opponent {
    nodes: u64,
    /// How carelessly it chooses between its best moves, in centipawns. A value
    /// of zero always takes the best one.
    whim: f64,
    /// How often it plays just any move.
    blunders: f64,
}

/// What came out of the games in one of the modes.
#[derive(Default, Clone)]
struct Tally {
    games: usize,
    won: usize,
    drawn: usize,
    lost: usize,
    moves: usize,
    /// Everything that was offered, and how it ended.
    offers: usize,
    untaken: usize,
    regained: usize,
    unsound: usize,
    /// The sound sacrifices with which something was really lost for a while.
    real: usize,
    games_with_one: usize,
    /// Moves that the engine called brilliant, and how many of them were real ones.
    called: usize,
    called_real: usize,
    examples: Vec<String>,
}

impl Tally {
    fn add(&mut self, other: Tally) {
        self.games += other.games;
        self.won += other.won;
        self.drawn += other.drawn;
        self.lost += other.lost;
        self.moves += other.moves;
        self.offers += other.offers;
        self.untaken += other.untaken;
        self.regained += other.regained;
        self.unsound += other.unsound;
        self.real += other.real;
        self.games_with_one += other.games_with_one;
        self.called += other.called;
        self.called_real += other.called_real;
        self.examples.extend(other.examples);
    }

    fn print(&self, name: &str) {
        let games = self.games.max(1) as f64;
        let points = self.won as f64 + self.drawn as f64 / 2.0;
        let per_game = |count: usize| count as f64 / games;
        println!(
            "{name:<10} {:>4} games, {:.0} moves each: +{} ={} -{} ({:.1} %)",
            self.games,
            self.moves as f64 / games,
            self.won,
            self.drawn,
            self.lost,
            100.0 * points / games,
        );
        println!(
            "           real sacrifices: {:.2} per game, in {:.0} % of the games; of {:.2} offers \
             {:.2} were not taken, {:.2} came back soon, {:.2} were unsound",
            per_game(self.real),
            100.0 * per_game(self.games_with_one),
            per_game(self.offers),
            per_game(self.untaken),
            per_game(self.regained),
            per_game(self.unsound),
        );
        println!(
            "           called brilliant: {:.2} per game, of those real: {:.2}",
            per_game(self.called),
            per_game(self.called_real),
        );
    }
}

/// A sacrifice in a game.
struct Offer {
    /// How many half-moves had been played before.
    at: usize,
    san: String,
    fen: String,
    /// What the player thought of it.
    verdict: Option<Sacrifice>,
    /// What the judge says about it, and about the best of the other moves.
    ours: Score,
    other: Score,
}

impl Offer {
    /// Is it about as good as anything else, and the position still good afterwards?
    fn is_sound(&self) -> bool {
        // As people would feel it, on the scale of the websites.
        let chances = |score: Score| {
            let value = match score {
                Score::Cp(value) => value.clamp(-1500, 1500),
                Score::Mate(n) => 1500 * n.signum(),
            };
            (1.0 / (1.0 + (-0.00368208 * f64::from(value)).exp()), value)
        };
        let ((ours, value), (other, _)) = (chances(self.ours), chances(self.other));
        let misses_mate = matches!(self.other, Score::Mate(n) if n > 0) && value < 900;
        other - ours <= 0.05 && value >= -50 && !misses_mate
    }
}

/// How a sacrifice ended.
enum Ending {
    Untaken,
    Regained,
    Real,
}

/// `later` is what we have won after each half-move that followed it.
fn ending(later: &[i32]) -> Ending {
    if later.first().is_none_or(|won| *won > -120) {
        return Ending::Untaken;
    }
    let missing = later.iter().take(3).all(|won| *won <= -80);
    // Whoever wins a lot more than was given up may do so a little earlier.
    if missing && later.get(4).is_none_or(|won| *won <= -80 || *won >= 150) {
        Ending::Real
    } else {
        Ending::Regained
    }
}

struct Players {
    tested: Engine,
    opponent: Engine,
    judge: Engine,
}

fn opponent_move(
    engine: &mut Engine,
    rng: &mut Rng,
    pos: &Position,
    hashes: &[u64],
    opponent: &Opponent,
) -> Option<Move> {
    if f64::from(rng.unit()) < opponent.blunders {
        let moves = pos.legal_moves();
        return Some(moves[rng.below(moves.len())]);
    }
    let multipv = if opponent.whim > 0.0 { 6 } else { 1 };
    let limits = Limits { nodes: Some(opponent.nodes), multipv, ..Limits::default() };
    let found = engine.search(pos, hashes, &limits, &AtomicBool::new(false), &mut |_| {});
    let value = |score: Score| match score {
        Score::Cp(cp) => f64::from(cp),
        Score::Mate(n) if n > 0 => 3000.0,
        Score::Mate(_) => -3000.0,
    };
    let best = value(found.lines.first()?.score);
    let weights: Vec<f64> = found
        .lines
        .iter()
        .map(|line| ((value(line.score) - best) / opponent.whim.max(1e-3)).exp())
        .collect();
    let mut pick = f64::from(rng.unit()) * weights.iter().sum::<f64>();
    for (line, weight) in found.lines.iter().zip(&weights) {
        pick -= weight;
        if pick < 0.0 {
            return Some(line.mv);
        }
    }
    found.best
}

fn play(
    players: &mut Players,
    rng: &mut Rng,
    start: &Position,
    side: Color,
    on: bool,
    settings: &Settings,
) -> Tally {
    let never = AtomicBool::new(false);
    let limits = Limits { nodes: Some(settings.nodes), ..Limits::default() };
    let mut tally = Tally { games: 1, ..Tally::default() };
    players.tested.clear();
    players.opponent.clear();
    let mut pos = *start;
    let mut before: Option<Position> = None;
    let mut hashes: Vec<u64> = Vec::new();
    let mut winner = None;
    // What was on the board, for the side under test, and its sacrifices.
    let mut balances = vec![balance(start, side)];
    let mut moves: Vec<Move> = Vec::new();
    let mut offers: Vec<Offer> = Vec::new();
    for _ in 0..MOST_PLIES {
        if let Some(outcome) = pos.outcome() {
            if let Outcome::Checkmate { winner: color } = outcome {
                winner = Some(color);
            }
            break;
        }
        if hashes.iter().filter(|h| **h == pos.hash()).count() >= 2 {
            break;
        }
        let mv = if pos.turn() == side {
            let engine = &mut players.tested;
            let last = before.as_ref();
            let found = if on {
                engine.search_for_brilliance(&pos, last, &hashes, &limits, &never, &mut |_| {})
            } else {
                engine.search(&pos, &hashes, &limits, &never, &mut |_| {})
            };
            let Some(mv) = found.best else { break };
            tally.moves += 1;
            if is_sacrifice(&pos, mv, last) {
                let judge = &mut players.judge;
                judge.clear();
                let legal = pos.legal_moves();
                let others = legal.iter().copied().filter(|other| *other != mv).collect();
                let mut worth = |only: Vec<Move>| {
                    let limits = Limits { only, nodes: Some(settings.judge), ..Limits::default() };
                    let found = judge.search(&pos, &hashes, &limits, &never, &mut |_| {});
                    found.lines.first().map_or(Score::Cp(0), |line| line.score)
                };
                offers.push(Offer {
                    at: moves.len(),
                    san: pos.san(mv),
                    fen: pos.fen(),
                    ours: worth(vec![mv]),
                    other: worth(others),
                    verdict: found.sacrifice,
                });
            }
            mv
        } else {
            let engine = &mut players.opponent;
            match opponent_move(engine, rng, &pos, &hashes, &settings.opponent) {
                Some(mv) => mv,
                None => break,
            }
        };
        hashes.push(pos.hash());
        before = Some(pos);
        pos.play(mv);
        moves.push(mv);
        balances.push(balance(&pos, side));
        if pos.halfmove_clock() == 0 {
            hashes.clear();
        }
    }
    match winner {
        Some(color) if color == side => tally.won = 1,
        Some(_) => tally.lost = 1,
        None => tally.drawn = 1,
    }
    for offer in offers {
        let at = offer.at;
        let later = balances.iter().skip(at + 2).map(|now| now - balances[at]);
        let later: Vec<i32> = later.take(16).collect();
        // It may only turn out to be brilliant when the opponent takes it.
        let verdict = offer.verdict.as_ref();
        let reply = moves.get(at + 1).copied();
        let called = verdict.is_some_and(|sacrifice| sacrifice.is_brilliant(reply));
        let real = match ending(&later) {
            Ending::Untaken => {
                tally.untaken += 1;
                false
            }
            Ending::Regained => {
                tally.regained += 1;
                false
            }
            Ending::Real => {
                tally.unsound += usize::from(!offer.is_sound());
                offer.is_sound()
            }
        };
        tally.offers += 1;
        tally.called += usize::from(called);
        tally.real += usize::from(real);
        tally.called_real += usize::from(called && real);
        let Offer { san, fen, ours, other, .. } = &offer;
        if real {
            tally.examples.push(format!("{san:<8}{ours:<9} instead of {other:<9} {fen}"));
        }
        if settings.raw {
            let chance = verdict.map_or(0, |sacrifice| sacrifice.chance);
            let later: Vec<String> = later.iter().map(i32::to_string).collect();
            println!(
                "RAW {} {} {} {chance} | {ours} | {other} | {san} | {fen} | {} | {}",
                u8::from(on),
                u8::from(called),
                u8::from(real),
                later.join(" "),
                u8::from(winner == Some(side))
            );
        }
    }
    tally.games_with_one = usize::from(tally.real > 0);
    tally
}

/// The material of one side minus that of the other, in centipawns.
fn balance(pos: &Position, side: Color) -> i32 {
    use ferrum_core::PieceType::{Bishop, Knight, Pawn, Queen, Rook};
    [(Pawn, 100), (Knight, 300), (Bishop, 310), (Rook, 500), (Queen, 950)]
        .into_iter()
        .map(|(kind, value)| {
            let count = |color| pos.pieces(color, kind).count() as i32;
            value * (count(side) - count(!side))
        })
        .sum()
}

/// `brilliant --games N --nodes N --opponent equal|club|beginner --threads T`
pub fn command(mut args: Args) {
    let games: usize = args.get("--games", 100);
    let nodes: u64 = args.get("--nodes", 20_000);
    let judge: u64 = args.get("--judge", nodes * 10);
    let threads: usize = args.get("--threads", 10);
    let seed: u64 = args.get("--seed", 1);
    let kind = args.text("--opponent").unwrap_or_else(|| "equal".into());
    let (mut opponent, plies) = match kind.as_str() {
        "equal" => (Opponent { nodes, whim: 0.0, blunders: 0.0 }, 8),
        "club" => (Opponent { nodes: 2000, whim: 60.0, blunders: 0.01 }, 0),
        "beginner" => (Opponent { nodes: 500, whim: 120.0, blunders: 0.06 }, 0),
        _ => fail(format!("unknown opponent {kind:?}")),
    };
    opponent.nodes = args.get("--opponent-nodes", opponent.nodes);
    let plies = args.get("--plies", plies);
    let hash: usize = args.get("--hash", 16);
    let show: usize = args.get("--show", 0);
    let only = args.text("--only");
    let raw = args.get("--raw", 0u8) == 1;
    args.done();
    let settings = Settings { nodes, judge, opponent, plies, hash, raw };

    let next = AtomicUsize::new(0);
    let totals = Mutex::new([Tally::default(), Tally::default()]);
    let begin = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            let (next, totals) = (&next, &totals);
            let only = only.as_deref();
            let work = move || {
                let mut players = Players {
                    tested: Engine::new(1, settings.hash),
                    opponent: Engine::new(1, 8),
                    judge: Engine::new(1, settings.hash),
                };
                loop {
                    let game = next.fetch_add(1, Relaxed);
                    if game >= games * 2 {
                        break;
                    }
                    let on = game % 2 == 0;
                    if only.is_some_and(|only| only != if on { "on" } else { "off" }) {
                        continue;
                    }
                    // Both modes get the same openings and colours.
                    let mut rng = Rng::new(seed.wrapping_mul(1_000_003) + (game / 2) as u64);
                    let start = loop {
                        if let Some(pos) = random_position(&mut rng, settings.plies) {
                            break pos;
                        }
                    };
                    let side = Color::ALL[game / 2 % 2];
                    let tally = play(&mut players, &mut rng, &start, side, on, &settings);
                    totals.lock().unwrap()[usize::from(on)].add(tally);
                }
            };
            std::thread::Builder::new()
                .stack_size(STACK_SIZE)
                .spawn_scoped(scope, work)
                .expect("cannot start a thread");
        }
    });
    let totals = totals.into_inner().unwrap();
    let time = begin.elapsed().as_secs_f64();
    println!("{nodes} nodes per move against {kind}, {time:.0} s");
    for (tally, name) in totals.iter().zip(["normal", "brilliant"]) {
        if tally.games > 0 {
            tally.print(name);
        }
        for example in tally.examples.iter().take(show) {
            println!("    {example}");
        }
    }
}
