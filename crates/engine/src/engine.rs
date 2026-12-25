//! The public interface of the engine.

use crate::brilliant::{Opponent, Sacrifice};
use crate::endgame;
use crate::history::History;
use crate::nnue::Evaluator;
use crate::score::Score;
use crate::search::{Control, Counter, MAX_DEPTH, RootMove, Searcher, Shared, in_order, lines};
use crate::time::{Budget, Clock};
use crate::tt::Table;
use crate::{MAX_MULTIPV, MAX_THREADS};
use ferrum_core::{Move, Position};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Recommended stack size for threads that call [`Engine::search`].
pub const STACK_SIZE: usize = 16 << 20;

/// When to end a search. Without any limit it runs until it is stopped.
#[derive(Clone, Debug)]
pub struct Limits {
    pub depth: Option<u32>,
    /// Stop after about this many nodes.
    pub nodes: Option<u64>,
    /// Do not start another iteration after this many nodes.
    pub soft_nodes: Option<u64>,
    /// Think for exactly this long.
    pub move_time: Option<Duration>,
    /// Think until it is clear which move is best, but not longer than this.
    pub until_clear: Option<Duration>,
    /// Decide how long to think based on a chess clock.
    pub clock: Option<Clock>,
    /// Kept in reserve for delays outside of the engine.
    pub overhead: Duration,
    /// How many of the best moves to analyse.
    pub multipv: usize,
    /// Only consider these moves; empty means all.
    pub only: Vec<Move>,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            depth: None,
            nodes: None,
            soft_nodes: None,
            move_time: None,
            until_clear: None,
            clock: None,
            overhead: Duration::ZERO,
            multipv: 1,
            only: Vec::new(),
        }
    }
}

impl Limits {
    /// Does the search end by itself?
    pub fn is_limited(&self) -> bool {
        self.depth.is_some()
            || self.nodes.is_some()
            || self.soft_nodes.is_some()
            || self.move_time.is_some()
            || self.until_clear.is_some()
            || self.clock.is_some()
    }
}

/// One of the searches it takes to find a move. Normally there is only one.
#[derive(Clone)]
pub(crate) struct Job {
    /// The time counts from here.
    pub start: Instant,
    pub budget: Budget,
    pub depth: Option<u32>,
    pub nodes: Option<u64>,
    pub soft_nodes: Option<u64>,
    pub multipv: usize,
    /// Several lines are a list for somebody to look at, and have to fit together. If
    /// not, the latest news about each of them matter more.
    pub list: bool,
    /// Only consider these moves; empty means all.
    pub only: Vec<Move>,
}

/// A candidate move with its evaluation and expected continuation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub mv: Move,
    /// From the point of view of the side to move.
    pub score: Score,
    /// The expected continuation, starting with `mv`.
    pub pv: Vec<Move>,
    pub depth: i32,
    pub seldepth: usize,
}

/// A progress report.
#[derive(Clone, Copy, Debug)]
pub struct Info<'a> {
    /// The iteration being worked on.
    pub depth: i32,
    pub seldepth: usize,
    pub nodes: u64,
    pub time: Duration,
    pub hash_permille: usize,
    /// Best line first. Empty until the first iteration is done.
    pub lines: &'a [Line],
    /// Whether the first line begins with a sound sacrifice, and which one. Only known
    /// in [`Engine::search_for_brilliance`].
    pub sacrifice: Option<&'a Sacrifice>,
    /// Whether `lines` changed since the last report. If not, only the counters
    /// moved on.
    pub new_lines: bool,
}

impl Info<'_> {
    pub fn nodes_per_second(&self) -> u64 {
        nodes_per_second(self.nodes, self.time)
    }
}

pub(crate) fn nodes_per_second(nodes: u64, time: Duration) -> u64 {
    (nodes as f64 / time.as_secs_f64().max(1e-6)) as u64
}

#[derive(Clone, Debug)]
pub struct SearchResult {
    /// `None` only if there is no legal move.
    pub best: Option<Move>,
    pub lines: Vec<Line>,
    /// The last completed iteration.
    pub depth: i32,
    pub nodes: u64,
    pub time: Duration,
    /// Whether the best move is a sound sacrifice, and which one. Only known after
    /// [`Engine::search_for_brilliance`].
    pub sacrifice: Option<Sacrifice>,
}

impl SearchResult {
    /// Is it a brilliant move, whatever the opponent does?
    pub fn is_brilliant(&self) -> bool {
        self.sacrifice.as_ref().is_some_and(|sacrifice| sacrifice.is_brilliant(None))
    }
}

/// What a thread remembers between searches.
struct ThreadState {
    history: Box<History>,
    evaluator: Evaluator,
}

impl ThreadState {
    fn new() -> ThreadState {
        ThreadState { history: History::new(), evaluator: Evaluator::new() }
    }

    /// What the position is worth at first sight, for the side to move.
    fn static_evaluation(&mut self, pos: &Position) -> i32 {
        endgame::probe(pos).unwrap_or_else(|| {
            self.evaluator.reset(pos);
            self.evaluator.evaluate(pos)
        })
    }
}

/// A chess engine with its hash table and threads.
///
/// ```
/// use ferrum_core::Position;
/// use ferrum_engine::{Engine, Limits, Score};
/// use std::sync::atomic::AtomicBool;
///
/// let mut engine = Engine::new(1, 16);
/// let pos = Position::from_fen("6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1").unwrap();
/// let limits = Limits { depth: Some(5), ..Limits::default() };
/// let result = engine.search(&pos, &[], &limits, &AtomicBool::new(false), &mut |_| {});
/// assert_eq!(result.best.unwrap().to_string(), "a1a8");
/// assert_eq!(result.lines[0].score, Score::Mate(1));
/// ```
pub struct Engine {
    table: Table,
    threads: Vec<ThreadState>,
    considerate: bool,
    pub(crate) opponent: Opponent,
}

impl Engine {
    pub fn new(threads: usize, hash_mb: usize) -> Engine {
        endgame::prepare();
        let table = Table::new(hash_mb);
        let opponent = Opponent::default();
        let mut engine = Engine { table, threads: Vec::new(), considerate: false, opponent };
        engine.set_threads(threads);
        engine
    }

    pub fn threads(&self) -> usize {
        self.threads.len()
    }

    pub fn set_threads(&mut self, count: usize) {
        self.threads.resize_with(count.clamp(1, MAX_THREADS), ThreadState::new);
    }

    /// Whether the threads that help with a search let other programs go first.
    /// The thread that calls [`Engine::search`] decides for itself, with
    /// [`crate::system::give_way`].
    pub fn set_considerate(&mut self, on: bool) {
        self.considerate = on;
    }

    /// Size of the hash table that was actually allocated.
    pub fn hash_mb(&self) -> usize {
        self.table.megabytes()
    }

    /// Memory in bytes that each thread needs for what it learns.
    pub fn thread_memory(&self) -> usize {
        size_of::<History>() + self.threads[0].evaluator.memory()
    }

    /// Replaces the hash table. Its previous content is lost.
    pub fn set_hash_mb(&mut self, megabytes: usize) {
        if megabytes != self.table.megabytes() {
            self.replace_table(megabytes);
        }
    }

    fn replace_table(&mut self, megabytes: usize) {
        // Free the old one first; both together might not fit.
        self.table = Table::new(1);
        self.table = Table::new(megabytes);
    }

    /// Forgets everything learnt so far, for a new and unrelated game.
    pub fn clear(&mut self) {
        self.replace_table(self.table.megabytes());
        for thread in &mut self.threads {
            thread.history.clear();
        }
        self.opponent = Opponent::default();
    }

    /// Searches `pos` until a limit is reached or `stop` becomes true.
    ///
    /// `game_history` contains the hashes of the preceding positions, oldest
    /// first, at least back to the last capture or pawn move. It is needed to
    /// recognise repetitions. `report` is called on this thread with progress
    /// information, at least a few times per second.
    ///
    /// The search recurses deeply; call it on a thread with a stack of
    /// [`STACK_SIZE`].
    pub fn search(
        &mut self,
        pos: &Position,
        game_history: &[u64],
        limits: &Limits,
        stop: &AtomicBool,
        report: &mut dyn FnMut(&Info),
    ) -> SearchResult {
        let job = self.begin(limits);
        self.run(pos, game_history, &job, stop, report)
    }

    /// Prepares for a new move.
    pub(crate) fn begin(&mut self, limits: &Limits) -> Job {
        self.table.next_generation();
        let budget = match (limits.move_time, limits.until_clear, &limits.clock) {
            (Some(time), ..) => Budget::fixed(time, limits.overhead),
            (None, Some(longest), _) => Budget::until_clear(longest),
            (None, None, Some(clock)) => Budget::from_clock(clock, limits.overhead),
            (None, None, None) => Budget::UNLIMITED,
        };
        Job {
            start: Instant::now(),
            budget,
            depth: limits.depth,
            nodes: limits.nodes,
            soft_nodes: limits.soft_nodes,
            multipv: limits.multipv,
            list: true,
            only: limits.only.clone(),
        }
    }

    pub(crate) fn run(
        &mut self,
        pos: &Position,
        game_history: &[u64],
        job: &Job,
        stop: &AtomicBool,
        report: &mut dyn FnMut(&Info),
    ) -> SearchResult {
        self.run_along(pos, game_history, job, stop, report, None)
    }

    /// The same, while the `companion` uses one of the threads for something else. It has
    /// to stop as soon as its worker does, which is when the search is over.
    pub(crate) fn run_along(
        &mut self,
        pos: &Position,
        game_history: &[u64],
        job: &Job,
        stop: &AtomicBool,
        report: &mut dyn FnMut(&Info),
        companion: Option<&(dyn Fn(&mut Worker) + Sync)>,
    ) -> SearchResult {
        let root_moves: Vec<RootMove> = pos
            .legal_moves()
            .iter()
            .filter(|mv| job.only.is_empty() || job.only.contains(mv))
            .map(|mv| RootMove::new(*mv))
            .collect();
        if root_moves.is_empty() {
            let (lines, time) = (Vec::new(), job.start.elapsed());
            return SearchResult { best: None, lines, depth: 0, nodes: 0, time, sacrifice: None };
        }
        let max_depth = job.depth.map_or(MAX_DEPTH, |d| d.clamp(1, MAX_DEPTH as u32) as i32);
        let multipv = job.multipv.clamp(1, MAX_MULTIPV);

        let mut counters = Vec::new();
        counters.resize_with(self.threads.len(), Counter::default);
        let shared = Shared { table: &self.table, stop: AtomicBool::new(false), counters };

        let considerate = self.considerate;
        let (main_state, mut helper_states) = self.threads.split_first_mut().expect("never empty");
        // A single thread is not enough for two things at once.
        let mut additional = None;
        let companion = companion.map(|work| match std::mem::take(&mut helper_states) {
            [helpers @ .., last] => {
                helper_states = helpers;
                (work, last)
            }
            [] => (work, additional.insert(ThreadState::new())),
        });
        let (results, last_lines) = std::thread::scope(|scope| {
            if let Some((work, state)) = companion {
                let mut worker = Worker { table: &self.table, state, stop: &shared.stop, nodes: 0 };
                let work = move || {
                    if considerate {
                        crate::system::give_way();
                    }
                    work(&mut worker);
                };
                // If this does not work, there is nothing brilliant to see.
                let _ = std::thread::Builder::new()
                    .name("companion".into())
                    .stack_size(STACK_SIZE)
                    .spawn_scoped(scope, work);
            }
            let mut helpers = Vec::new();
            for (i, state) in helper_states.iter_mut().enumerate() {
                let (shared, root_moves) = (&shared, root_moves.clone());
                let search = move || {
                    if considerate {
                        crate::system::give_way();
                    }
                    let ThreadState { history, evaluator } = state;
                    let mut searcher = Searcher::new(
                        i + 1,
                        shared,
                        history,
                        evaluator,
                        pos,
                        game_history,
                        root_moves,
                        None,
                    );
                    searcher.run(pos, MAX_DEPTH, multipv);
                    (searcher.completed_depth, searcher.root_moves)
                };
                let thread = std::thread::Builder::new()
                    .name(format!("search {}", i + 1))
                    .stack_size(STACK_SIZE)
                    .spawn_scoped(scope, search);
                // Running out of threads is no reason to fail; search with less.
                helpers.extend(thread);
            }

            let control = Control {
                start: job.start,
                budget: job.budget,
                max_nodes: job.nodes,
                soft_nodes: job.soft_nodes,
                stop,
                report: &mut *report,
                lines: Vec::new(),
                last_report: job.start,
            };
            // Whatever happens on this thread, the others must not run forever.
            let _stop_helpers = StopOnDrop(&shared.stop);
            let mut searcher = Searcher::new(
                0,
                &shared,
                &mut main_state.history,
                &mut main_state.evaluator,
                pos,
                game_history,
                root_moves,
                Some(control),
            );
            searcher.run(pos, max_depth, multipv);
            shared.stop.store(true, Relaxed);
            let last_lines = searcher.last_reported_lines();
            let mut results = vec![(searcher.completed_depth, searcher.root_moves)];
            for helper in helpers {
                match helper.join() {
                    Ok(result) => results.push(result),
                    Err(panic) => std::panic::resume_unwind(panic),
                }
            }
            (results, last_lines)
        });

        let choice = if multipv == 1 && job.depth.is_none() { vote(&results) } else { 0 };
        let (depth, moves) = &results[choice];
        let nodes = shared.total_nodes();
        let time = job.start.elapsed();
        let best = moves[0].mv;
        // The last iteration may have been interrupted after improving a line.
        let mut lines = lines(moves, multipv, *depth);
        if job.list && multipv > 1 {
            // Then the list stays as it was, unless there is a new best move.
            let unchanged = last_lines.first().is_some_and(|line| line.mv == best);
            lines = if unchanged { last_lines.clone() } else { in_order(lines) };
        }
        report(&Info {
            depth: *depth,
            seldepth: lines.first().map_or(0, |l| l.seldepth),
            nodes,
            time,
            hash_permille: shared.table.permille_full(),
            lines: &lines,
            sacrifice: None,
            new_lines: choice != 0 || lines != last_lines,
        });
        SearchResult { best: Some(best), lines, depth: *depth, nodes, time, sacrifice: None }
    }

    pub(crate) fn static_evaluation(&mut self, pos: &Position) -> i32 {
        self.threads[0].static_evaluation(pos)
    }

    /// Does independent pieces of work on all threads at once. Returns their
    /// results in the same order and the number of nodes they took. Skips what is
    /// left when `stop` becomes true or the deadline has passed.
    pub(crate) fn spread<T: Sync, R: Send>(
        &mut self,
        tasks: &[T],
        stop: &AtomicBool,
        deadline: Option<Instant>,
        work: impl Fn(&mut Worker, &T) -> R + Sync,
    ) -> (Vec<Option<R>>, u64) {
        let (table, considerate) = (&self.table, self.considerate);
        let next = AtomicUsize::new(0);
        let results = Mutex::new((Vec::new(), 0));
        results.lock().expect("not in use yet").0.resize_with(tasks.len(), || None);
        let (main_state, helper_states) = self.threads.split_first_mut().expect("never empty");
        let run = |state: &mut ThreadState| {
            let mut worker = Worker { table, state, stop, nodes: 0 };
            while !stop.load(Relaxed) && deadline.is_none_or(|end| Instant::now() < end) {
                let index = next.fetch_add(1, Relaxed);
                let Some(task) = tasks.get(index) else { break };
                let result = work(&mut worker, task);
                results.lock().expect("no thread panics here").0[index] = Some(result);
            }
            results.lock().expect("no thread panics here").1 += worker.nodes;
        };
        std::thread::scope(|scope| {
            // More threads than tasks would be of no use.
            for state in helper_states.iter_mut().take(tasks.len().saturating_sub(1)) {
                let help = || {
                    if considerate {
                        crate::system::give_way();
                    }
                    run(state);
                };
                // Running out of threads is no reason to fail.
                let _ = std::thread::Builder::new()
                    .name("outlook".into())
                    .stack_size(STACK_SIZE)
                    .spawn_scoped(scope, help);
            }
            run(main_state);
        });
        results.into_inner().expect("all threads are done")
    }

    /// How full the hash table is.
    pub(crate) fn hash_permille(&self) -> usize {
        self.table.permille_full()
    }
}

/// Does small searches on one thread, see [`Engine::spread`].
pub(crate) struct Worker<'a> {
    table: &'a Table,
    state: &'a mut ThreadState,
    stop: &'a AtomicBool,
    pub nodes: u64,
}

impl Worker<'_> {
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }

    /// The best `multipv` of the moves in `only`, or of all if it is empty.
    pub fn search(
        &mut self,
        pos: &Position,
        game_history: &[u64],
        nodes: u64,
        multipv: usize,
        only: &[Move],
    ) -> Vec<Line> {
        let moves = pos.legal_moves();
        let moves = moves.iter().filter(|mv| only.is_empty() || only.contains(mv));
        let root_moves: Vec<RootMove> = moves.map(|mv| RootMove::new(*mv)).collect();
        if root_moves.is_empty() {
            return Vec::new();
        }
        let counters = vec![Counter::default()];
        let shared = Shared { table: self.table, stop: AtomicBool::new(false), counters };
        let now = Instant::now();
        let control = Control {
            start: now,
            budget: Budget::UNLIMITED,
            max_nodes: Some(nodes),
            soft_nodes: None,
            stop: self.stop,
            report: &mut |_| {},
            lines: Vec::new(),
            last_report: now,
        };
        let ThreadState { history, evaluator } = &mut *self.state;
        let mut searcher = Searcher::new(
            0,
            &shared,
            history,
            evaluator,
            pos,
            game_history,
            root_moves,
            Some(control),
        );
        searcher.run(pos, MAX_DEPTH, multipv);
        self.nodes += searcher.nodes;
        lines(&searcher.root_moves, multipv, searcher.completed_depth)
    }

    pub fn static_evaluation(&mut self, pos: &Position) -> i32 {
        self.state.static_evaluation(pos)
    }
}

/// Picks the thread whose best move has the most support, weighted by how deep
/// and how promising each thread's result is.
fn vote(results: &[(i32, Vec<RootMove>)]) -> usize {
    let score = |i: usize| results[i].1[0].known_score();
    let finished = |i: usize| results[i].0 > 0;
    let worst = (0..results.len()).filter(|i| finished(*i)).map(score).min().unwrap_or(0);
    let weight = |i: usize| i64::from(score(i) - worst + 14) * i64::from(results[i].0);
    let support = |mv: Move| -> i64 {
        (0..results.len()).filter(|i| finished(*i) && results[*i].1[0].mv == mv).map(weight).sum()
    };
    let mut best = 0;
    for i in 1..results.len() {
        if !finished(i) {
            continue;
        }
        if !finished(best) {
            best = i;
            continue;
        }
        let (a, b) = (support(results[i].1[0].mv), support(results[best].1[0].mv));
        // A proven win is worth more than votes.
        let mate = crate::score::MATE_BOUND;
        let better = if score(best) >= mate || score(i) >= mate {
            score(i) > score(best)
        } else {
            a > b || a == b && weight(i) > weight(best)
        };
        if better {
            best = i;
        }
    }
    best
}

struct StopOnDrop<'a>(&'a AtomicBool);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}
