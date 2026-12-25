//! Development tools for the Ferrum engine. None of this is needed to use the
//! application.

mod arena;
mod args;
mod bench;
mod brilliance;
mod data;
mod notices;
mod openings;
mod rescore;
mod rng;
mod selfplay;
mod stats;
mod train;
mod tune;

use args::Args;

const HELP: &str = "\
Development tools for the Ferrum chess engine.

  bench      measure speed, depth and memory use on this computer
  perft      count the positions reachable in a number of moves
  openings   create balanced starting positions for matches
  match      play a match between two UCI engines and report the Elo difference
  screen     compare alternatives for several settings of an engine at once
  tune       optimise the search parameters by self-play
  brilliant  measure how often the mode for brilliant moves finds one, and the cost
  selfplay   generate training positions from games against itself
  rescore    judge such positions again, after the engine has become stronger
  train      train the evaluation network
  validate   measure the error of a network on games it does not know
  notices    collect the licences of all libraries in the application
";

fn main() {
    let mut args = Args::new(std::env::args().skip(1));
    match args.positional().as_deref() {
        Some("bench") => bench::command(args),
        Some("perft") => bench::perft_command(args),
        Some("openings") => openings::command(args),
        Some("match") => arena::command(args),
        Some("screen") => tune::screen_command(args),
        Some("tune") => tune::command(args),
        Some("brilliant") => brilliance::command(args),
        Some("selfplay") => selfplay::command(args),
        Some("rescore") => rescore::command(args),
        Some("train") => train::command(args),
        Some("validate") => train::validate_command(args),
        Some("notices") => notices::command(args),
        _ => print!("{HELP}"),
    }
}
