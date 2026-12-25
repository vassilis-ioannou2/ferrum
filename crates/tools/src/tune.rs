//! Finds good search parameters by self-play.
//!
//! There are two ways. `screen` compares two alternatives for each of several
//! settings at the same time: in every pair of games it is decided at random
//! which engine gets which alternative, so that each game contributes to the
//! verdict on every setting.
//!
//! `tune` optimises numbers by simultaneous perturbation stochastic
//! approximation (SPSA). In every pair of games, all parameters are moved a bit
//! in random directions for one engine and in the opposite directions for the
//! other. Whichever wins, the parameters take a small step its way. A single
//! pair says next to nothing, but over thousands of them the steps in useless
//! directions cancel out.
//!
//! The engine has to be built with the feature `tune`, which turns the
//! parameters into UCI options.

use crate::arena::{Contestant, Observations, Pace, Player, play_pair, read_openings};
use crate::args::{Args, fail};
use crate::rng::Rng;
use crate::stats::Tally;
use ferrum_core::Position;
use std::fmt::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// How fast steps and perturbations shrink; the values generally recommended.
const ALPHA: f64 = 0.602;
const GAMMA: f64 = 0.101;

struct Parameter {
    name: String,
    start: f64,
    value: f64,
    min: f64,
    max: f64,
    /// Size of the perturbation at the end of the tuning.
    spread: f64,
}

impl Parameter {
    /// Parses the description of a UCI option. Regular options, which do not
    /// influence the playing style, start with a capital letter.
    fn from_option(text: &str) -> Option<Parameter> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let after = |key: &str| {
            let at = words.iter().position(|w| *w == key)?;
            words.get(at + 1).copied()
        };
        let name = after("name")?;
        if after("type") != Some("spin") || !name.starts_with(|c: char| c.is_ascii_lowercase()) {
            return None;
        }
        let number = |key| after(key)?.parse::<f64>().ok();
        let (start, min, max) = (number("default")?, number("min")?, number("max")?);
        // Smaller steps are lost in the noise of a few ten thousand games.
        let spread = ((max - min) / 10.0).max(0.5);
        Some(Parameter { name: name.to_string(), start, value: start, min, max, spread })
    }
}

struct Progress {
    parameters: Vec<Parameter>,
    pairs: usize,
    rng: Rng,
    /// Results of the perturbed engines; a sanity check, as they should be even.
    points: u64,
    last_report: Instant,
}

impl Progress {
    /// The state as a file: comments, then one `name value` line each.
    fn to_text(&self) -> String {
        let mut text = format!("# {} pairs\n", self.pairs);
        for p in &self.parameters {
            let _ = writeln!(text, "{} {:.3}", p.name, p.value);
        }
        text
    }

    /// Continues from an earlier state.
    fn restore(&mut self, text: &str) {
        for line in text.lines() {
            if let Some(comment) = line.strip_prefix('#') {
                if let Some(pairs) = comment.split_whitespace().next().and_then(|w| w.parse().ok())
                {
                    self.pairs = pairs;
                }
                continue;
            }
            let Some((name, value)) = line.split_once(' ') else { continue };
            if let Some(p) = self.parameters.iter_mut().find(|p| p.name == name)
                && let Ok(value) = value.trim().parse()
            {
                p.value = value;
            }
        }
    }
}

/// Rounds up or down at random so that the average is right.
fn round_randomly(value: f64, rng: &mut Rng) -> i64 {
    let floor = value.floor();
    floor as i64 + i64::from(f64::from(rng.unit()) < value - floor)
}

/// How the games are played, which is the same for both commands.
struct Setup {
    engine: Contestant,
    openings: Vec<Position>,
    concurrency: usize,
    /// The first pair and the one after the last.
    pairs: std::ops::Range<usize>,
    /// Stop after this time even if there are pairs left.
    seconds: f64,
}

/// Option names with their values for the first and the second engine.
type Assignment = Vec<(String, [String; 2])>;

impl Setup {
    fn from_args(args: &mut Args, seed: u64) -> Setup {
        let command = args.text("--engine").unwrap_or_else(|| fail("--engine: command missing"));
        let openings = args.text("--openings").unwrap_or_else(|| fail("--openings: file missing"));
        let pace = args.text("--tc").unwrap_or_else(|| "nodes=10000".into());
        let hash: usize = args.get("--hash", 8);
        Setup {
            engine: Contestant {
                name: "engine".into(),
                command,
                options: vec![("Hash".into(), hash.to_string())],
                pace: Pace::parse(&pace).unwrap_or_else(|| fail(format!("bad pace {pace}"))),
            },
            openings: read_openings(&openings, seed),
            concurrency: args.get("--concurrency", 6),
            pairs: 0..args.get("--pairs", 10_000),
            seconds: args.get("--seconds", f64::INFINITY),
        }
    }

    fn launch(&self) -> Player {
        Player::start(&self.engine)
            .unwrap_or_else(|e| fail(format!("cannot start the engine: {e}")))
    }

    /// Plays all pairs. `prepare` chooses the options for a pair, `finish`
    /// receives what it chose and the points of the first engine, `0..=4`.
    fn run<T>(
        &self,
        prepare: impl Fn(usize) -> (Assignment, T) + Sync,
        finish: impl Fn(usize, T, u32) + Sync,
    ) {
        let next = AtomicUsize::new(self.pairs.start);
        let seen = Observations::default();
        let start = Instant::now();
        std::thread::scope(|scope| {
            for _ in 0..self.concurrency.max(1) {
                scope.spawn(|| {
                    let mut players = [self.launch(), self.launch()];
                    while start.elapsed().as_secs_f64() < self.seconds {
                        let index = next.fetch_add(1, Relaxed);
                        if index >= self.pairs.end {
                            break;
                        }
                        let (options, note) = prepare(index);
                        let opening = &self.openings[index % self.openings.len()];
                        let result = (|| {
                            for (name, values) in &options {
                                for (player, value) in players.iter_mut().zip(values) {
                                    player.set(name, value)?;
                                }
                            }
                            play_pair(&mut players, [self.engine.pace; 2], opening, &seen, None)
                        })();
                        match result {
                            Ok(points) => finish(index, note, points[0] + points[1]),
                            Err(e) => {
                                eprintln!("a game was aborted: {e}");
                                players = [self.launch(), self.launch()];
                            }
                        }
                    }
                });
            }
        });
    }
}

/// `screen --engine CMD --openings FILE --vary NAME=LOW:HIGH,... --tc nodes=N ...`
///
/// Settings that are joined by `+` instead of a comma are always changed together.
pub fn screen_command(mut args: Args) {
    let vary = args.text("--vary").unwrap_or_else(|| fail("--vary: settings missing"));
    let seed: u64 = args.get("--seed", 1);
    let setup = Setup::from_args(&mut args, seed);
    args.done();

    struct Setting {
        options: Assignment,
        /// Results of the second values against the first ones.
        tally: Tally,
    }
    let parse = |text: &str| {
        let (name, values) = text.split_once('=')?;
        let (low, high) = values.split_once(':')?;
        Some((name.trim().to_string(), [low.to_string(), high.to_string()]))
    };
    let expect =
        |text| parse(text).unwrap_or_else(|| fail(format!("expected NAME=LOW:HIGH, not {text}")));
    let settings: Vec<Setting> = vary
        .split(',')
        .map(|text| Setting {
            options: text.split('+').map(expect).collect(),
            tally: Tally::default(),
        })
        .collect();

    let start = Instant::now();
    let state = Mutex::new((settings, Rng::new(seed)));
    setup.run(
        |_| {
            let (settings, rng) = &mut *state.lock().unwrap();
            let mut options = Vec::new();
            let mut swapped = Vec::new();
            for setting in settings {
                let swap = rng.below(2) == 0;
                for (name, [low, high]) in setting.options.iter().cloned() {
                    options.push((name, if swap { [low, high] } else { [high, low] }));
                }
                swapped.push(swap);
            }
            (options, swapped)
        },
        |_, swapped, points| {
            let (settings, _) = &mut *state.lock().unwrap();
            for (setting, swap) in settings.iter_mut().zip(swapped) {
                setting.tally.add_points(if swap { 4 - points } else { points });
            }
        },
    );

    let (settings, _) = state.into_inner().unwrap();
    let pairs: u64 = settings.first().map_or(0, |s| s.tally.pairs.iter().sum());
    println!("{} games in {:.0}s", 2 * pairs, start.elapsed().as_secs_f64());
    for s in &settings {
        let (elo, margin) = s.tally.elo();
        let (name, [low, high]) = &s.options[0];
        let more = match s.options.len() {
            1 => String::new(),
            n => format!("  with {} more", n - 1),
        };
        println!("{name:<24} {high:>6} against {low:<6} {elo:+6.1} ±{margin:.1}{more}");
    }
}

/// `tune --engine CMD --state FILE --openings FILE --tc nodes=N --pairs N ...`
pub fn command(mut args: Args) {
    let state_file = args.text("--state").unwrap_or_else(|| fail("--state: file missing"));
    let rate: f64 = args.get("--rate", 0.002);
    let only = args.text("--only");
    let seed: u64 = args.get("--seed", 1);
    let mut setup = Setup::from_args(&mut args, seed);
    args.done();

    let mut parameters: Vec<Parameter> =
        setup.launch().offers.iter().filter_map(|o| Parameter::from_option(o)).collect();
    if let Some(only) = &only {
        let wanted: Vec<&str> = only.split(',').map(str::trim).collect();
        for name in &wanted {
            if !parameters.iter().any(|p| p.name == *name) {
                fail(format!("the engine has no parameter {name}"));
            }
        }
        parameters.retain(|p| wanted.contains(&p.name.as_str()));
    }
    if parameters.is_empty() {
        fail("the engine has no parameters; build it with --features tune");
    }
    let mut progress = Progress {
        parameters,
        pairs: 0,
        rng: Rng::new(seed),
        points: 0,
        last_report: Instant::now(),
    };
    if let Ok(text) = std::fs::read_to_string(&state_file) {
        progress.restore(&text);
        progress.rng = Rng::new(seed ^ progress.pairs as u64);
        println!("continuing after {} pairs", progress.pairs);
    }
    let first = progress.pairs;
    let total = setup.pairs.end as f64;
    let stability = total / 10.0;
    setup.pairs.start = first;
    println!("{} parameters, {total} pairs of games", progress.parameters.len());

    let save = |progress: &Progress| {
        // Write a new file first: an interruption must not destroy the state.
        let temporary = format!("{state_file}.new");
        let written = std::fs::write(&temporary, progress.to_text())
            .and_then(|()| std::fs::rename(&temporary, &state_file));
        if let Err(e) = written {
            eprintln!("cannot write {state_file}: {e}");
        }
    };
    let start = Instant::now();
    let progress = Mutex::new(progress);
    // Perturbations are large at first and shrink to `spread` at the end.
    let widening = |index: usize| (total / (index + 1) as f64).powf(GAMMA);
    setup.run(
        |index| {
            let state = &mut *progress.lock().unwrap();
            let mut options = Vec::new();
            let mut directions = Vec::new();
            for p in &state.parameters {
                let direction = if state.rng.below(2) == 0 { 1.0 } else { -1.0 };
                let offset = direction * p.spread * widening(index);
                let mut pick = |value: f64| {
                    round_randomly(value.clamp(p.min, p.max), &mut state.rng).to_string()
                };
                options.push((p.name.clone(), [pick(p.value + offset), pick(p.value - offset)]));
                directions.push(direction);
            }
            (options, directions)
        },
        |index, directions, points| {
            let mut state = progress.lock().unwrap();
            let result = f64::from(points) - 2.0;
            let cooling = ((stability + total) / (stability + (index + 1) as f64)).powf(ALPHA);
            let step = rate * cooling / widening(index);
            for (p, direction) in state.parameters.iter_mut().zip(directions) {
                p.value = (p.value + step * p.spread * result * direction).clamp(p.min, p.max);
            }
            state.pairs += 1;
            state.points += u64::from(points);
            if state.last_report.elapsed() >= Duration::from_secs(60) {
                state.last_report = Instant::now();
                save(&state);
                let done = state.pairs - first;
                println!(
                    "{} pairs, {:.1} games/s, first side {:.1}%",
                    state.pairs,
                    2.0 * done as f64 / start.elapsed().as_secs_f64(),
                    state.points as f64 / (4 * done) as f64 * 100.0,
                );
            }
        },
    );

    let state = progress.into_inner().unwrap();
    save(&state);
    println!("finished {} pairs in {:.0}s", state.pairs - first, start.elapsed().as_secs_f64());
    for p in &state.parameters {
        let change = (p.value - p.start) / p.spread;
        println!("{:<24} {:>7.0} -> {:>9.1}  ({change:+.2} steps)", p.name, p.start, p.value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_understood() {
        let p = Parameter::from_option("name rfp_margin type spin default 78 min 30 max 150")
            .expect("a parameter");
        assert_eq!((p.name.as_str(), p.start, p.min, p.max), ("rfp_margin", 78.0, 30.0, 150.0));
        assert!((p.spread - 12.0).abs() < 1e-9);
        // Regular options must not be tuned.
        for option in [
            "name Hash type spin default 64 min 1 max 65536",
            "name Move Overhead type spin default 10 min 0 max 5000",
            "name Clear Hash type button",
        ] {
            assert!(Parameter::from_option(option).is_none(), "{option}");
        }
    }

    #[test]
    fn random_rounding_is_right_on_average() {
        let mut rng = Rng::new(3);
        let sum: i64 = (0..20_000).map(|_| round_randomly(2.3, &mut rng)).sum();
        assert!((sum as f64 / 20_000.0 - 2.3).abs() < 0.02);
        assert_eq!(round_randomly(-4.0, &mut rng), -4);
    }

    #[test]
    fn state_survives_saving() {
        let parameter = |name: &str, value| Parameter {
            name: name.into(),
            start: 1.0,
            value,
            min: 0.0,
            max: 10.0,
            spread: 1.0,
        };
        let progress = |a, b, pairs| Progress {
            parameters: vec![parameter("a", a), parameter("b", b)],
            pairs,
            rng: Rng::new(1),
            points: 0,
            last_report: Instant::now(),
        };
        let text = progress(2.5, 7.125, 42).to_text();
        let mut other = progress(0.0, 0.0, 0);
        other.restore(&text);
        assert_eq!(other.pairs, 42);
        assert_eq!(other.parameters[0].value, 2.5);
        assert_eq!(other.parameters[1].value, 7.125);
    }
}
