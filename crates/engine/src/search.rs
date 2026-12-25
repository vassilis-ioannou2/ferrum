//! The search of a single thread.
//!
//! This is a principal variation search with iterative deepening: a negamax
//! alpha-beta search which assumes that the first move is the best one and only
//! tries to refute the others with a minimal window. Several threads run it at
//! the same time and help each other through the shared hash table.

use crate::cycle::can_repeat;
use crate::endgame;
use crate::engine::{Info, Line};
use crate::history::{History, NO_MOVE, PieceTo, Previous, QuietSlot, piece_to};
use crate::movepick::{MovePicker, SEE_VALUES, ScoredMove};
use crate::nnue::Evaluator;
use crate::params as p;
use crate::score::{
    DRAW, EVAL_LIMIT, INFINITE, MATE, MATE_BOUND, MAX_PLY, NONE, Score, is_mate, mate_in, mated_in,
};
use crate::time::Budget;
use crate::tt::{Bound, Entry, Table, score_from_table, score_to_table};
use ferrum_core::{Move, Piece, PieceType, Position};
use std::mem::MaybeUninit;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Iterative deepening never goes beyond this.
pub const MAX_DEPTH: i32 = 128;

/// Stack entries in front of the root, so that looking back a few plies is
/// always possible.
const BEFORE_ROOT: usize = 6;

/// Nodes between two looks at the clock.
const POLL_INTERVAL: u64 = 512;

/// How often the counters are refreshed for whoever is watching.
const HEARTBEAT: Duration = Duration::from_millis(100);

/// What the search remembers about each position on the current path.
#[derive(Clone)]
struct Frame {
    /// Corrected static evaluation, [`NONE`] in check.
    eval: i32,
    /// The move being searched from here; none for a null move.
    mv: Move,
    /// The same as a continuation history index.
    moved: PieceTo,
    /// Where the main history keeps the move, if it is quiet.
    slot: QuietSlot,
    /// By how many plies the search of that move was reduced.
    reduction: i32,
    /// How many moves had been tried here, this one included.
    count: usize,
    /// Left out while checking whether the best move is the only good one.
    excluded: Move,
    /// How many of the child nodes failed high.
    cutoffs: i32,
    /// Double extensions on the way here.
    extensions: i32,
    /// How many plies back the position could possibly repeat.
    reversible: usize,
    pv: Vec<Move>,
}

/// The part of the previous frame that says how the position came about.
#[derive(Clone, Copy)]
struct Before {
    eval: i32,
    mv: Move,
    moved: PieceTo,
    slot: QuietSlot,
    reduction: i32,
    count: usize,
}

impl Frame {
    #[inline(always)]
    fn summary(&self) -> Before {
        Before {
            eval: self.eval,
            mv: self.mv,
            moved: self.moved,
            slot: self.slot,
            reduction: self.reduction,
            count: self.count,
        }
    }
}

/// A legal move in the root position and what is known about it.
#[derive(Clone)]
pub(crate) struct RootMove {
    pub mv: Move,
    /// Result of the current iteration; `-INFINITE` if it is not among the best.
    pub score: i32,
    pub previous: i32,
    pub seldepth: usize,
    pub nodes: u64,
    pub pv: Vec<Move>,
}

impl RootMove {
    pub fn new(mv: Move) -> RootMove {
        RootMove { mv, score: -INFINITE, previous: -INFINITE, seldepth: 0, nodes: 0, pv: vec![mv] }
    }

    /// The most recent actual result.
    pub fn known_score(&self) -> i32 {
        if self.score != -INFINITE { self.score } else { self.previous }
    }
}

/// A counter on its own cache line, so that threads do not slow each other down.
#[repr(align(64))]
#[derive(Default)]
pub(crate) struct Counter(AtomicU64);

/// What the threads of one search have in common.
pub(crate) struct Shared<'a> {
    pub table: &'a Table,
    pub stop: AtomicBool,
    pub counters: Vec<Counter>,
}

impl Shared<'_> {
    pub fn total_nodes(&self) -> u64 {
        self.counters.iter().map(|c| c.0.load(Relaxed)).sum()
    }
}

/// The main thread's extra duties: watching the clock and reporting.
pub(crate) struct Control<'a> {
    pub start: Instant,
    pub budget: Budget,
    pub max_nodes: Option<u64>,
    pub soft_nodes: Option<u64>,
    pub stop: &'a AtomicBool,
    pub report: &'a mut dyn FnMut(&Info),
    pub lines: Vec<Line>,
    pub last_report: Instant,
}

trait NodeKind {
    const PV: bool;
    const ROOT: bool;
}
struct Root;
struct Pv;
struct NonPv;
impl NodeKind for Root {
    const PV: bool = true;
    const ROOT: bool = true;
}
impl NodeKind for Pv {
    const PV: bool = true;
    const ROOT: bool = false;
}
impl NodeKind for NonPv {
    const PV: bool = false;
    const ROOT: bool = false;
}

/// Natural logarithms of small numbers in 1024ths, for late move reductions.
fn logarithms() -> &'static [i32; 64] {
    static TABLE: LazyLock<[i32; 64]> = LazyLock::new(|| {
        std::array::from_fn(|i| (f64::from(i.max(1) as u32).ln() * 1024.0).round() as i32)
    });
    &TABLE
}

pub(crate) struct Searcher<'a> {
    id: usize,
    shared: &'a Shared<'a>,
    history: &'a mut History,
    evaluator: &'a mut Evaluator,
    control: Option<Control<'a>>,
    logarithms: &'static [i32; 64],
    frames: Vec<Frame>,
    moves: Vec<ScoredMove>,
    /// Hashes of all positions before the current one, game history included.
    keys: Vec<u64>,
    pub nodes: u64,
    next_poll: u64,
    seldepth: usize,
    pub root_moves: Vec<RootMove>,
    pv_index: usize,
    /// Not all moves are allowed at the root. The best of the others says nothing about
    /// what the position is worth.
    restricted: bool,
    root_depth: i32,
    pub completed_depth: i32,
    /// Null moves are off until this ply while one is being verified.
    null_min_ply: usize,
    /// Width of the window at the root.
    root_delta: i32,
}

impl<'a> Searcher<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: usize,
        shared: &'a Shared<'a>,
        history: &'a mut History,
        evaluator: &'a mut Evaluator,
        pos: &Position,
        game_history: &[u64],
        root_moves: Vec<RootMove>,
        control: Option<Control<'a>>,
    ) -> Searcher<'a> {
        let blank = Frame {
            eval: NONE,
            mv: Move::NONE,
            moved: NO_MOVE,
            slot: QuietSlot::default(),
            reduction: 0,
            count: 0,
            excluded: Move::NONE,
            cutoffs: 0,
            extensions: 0,
            reversible: 0,
            pv: Vec::new(),
        };
        let mut frames = vec![blank; BEFORE_ROOT + MAX_PLY + 2];
        frames[BEFORE_ROOT].reversible = game_history.len().min(pos.halfmove_clock() as usize);
        let next_poll = match &control {
            Some(c) => c.max_nodes.unwrap_or(u64::MAX).min(POLL_INTERVAL),
            None => u64::MAX,
        };
        evaluator.reset(pos);
        if p::x_low_ply() > 0 {
            history.forget_low_plies();
        }
        let restricted = root_moves.len() < pos.legal_moves().len();
        Searcher {
            id,
            shared,
            history,
            evaluator,
            control,
            logarithms: logarithms(),
            frames,
            moves: Vec::with_capacity(4096),
            keys: game_history.to_vec(),
            nodes: 0,
            next_poll,
            seldepth: 0,
            root_moves,
            pv_index: 0,
            restricted,
            root_depth: 0,
            completed_depth: 0,
            null_min_ply: 0,
            root_delta: 1,
        }
    }

    #[inline(always)]
    fn frame(&mut self, ply: usize) -> &mut Frame {
        &mut self.frames[ply + BEFORE_ROOT]
    }

    #[inline(always)]
    fn previous(&self, ply: usize) -> Previous {
        let at = ply + BEFORE_ROOT;
        [1, 2, 4, 6].map(|back| self.frames[at - back].moved)
    }

    /// The same for the position before; the root has none.
    #[inline(always)]
    fn previous_before(&self, ply: usize) -> Previous {
        if ply == 0 { [NO_MOVE; 4] } else { self.previous(ply - 1) }
    }

    // ----- iterative deepening ---------------------------------------------

    pub fn run(&mut self, pos: &Position, max_depth: i32, multipv: usize) {
        let multipv = multipv.min(self.root_moves.len());
        let mut last_best = Move::NONE;
        let mut stable_iterations = 0;
        let mut average = NONE;

        for depth in 1..=max_depth.min(MAX_DEPTH) {
            self.root_depth = depth;
            for m in &mut self.root_moves {
                m.previous = m.score;
                m.score = -INFINITE;
            }
            for index in 0..multipv {
                self.pv_index = index;
                self.seldepth = 0;
                self.aspiration(pos, depth);
                // Best lines first; the sort is stable, so unsearched moves
                // keep their order.
                self.root_moves[..=index].sort_by_key(|m| std::cmp::Reverse(m.score));
                if self.stopped() {
                    break;
                }
                let done = index + 1 == multipv;
                if done {
                    self.completed_depth = depth;
                }
                self.report(multipv, done);
            }
            if self.stopped() {
                break;
            }

            let best = self.root_moves[0].mv;
            let score = self.root_moves[0].score;
            stable_iterations = if best == last_best { stable_iterations + 1 } else { 0 };
            last_best = best;
            let drop = if average == NONE { 0 } else { average - score };
            average = if average == NONE { score } else { (average * 2 + score) / 3 };

            let nodes = self.nodes;
            let best_nodes = self.root_moves[0].nodes;
            let only_move = self.root_moves.len() == 1;
            if let Some(control) = &self.control {
                if control.soft_nodes.is_some_and(|limit| nodes >= limit) {
                    break;
                }
                let limited = control.budget.hard.is_some();
                if limited && is_mate(score) && depth > 2 * (MATE - score.abs()) + 4 {
                    break;
                }
                if let Some(soft) = control.budget.soft {
                    if only_move && depth >= 10 {
                        break;
                    }
                    // Think longer when the choice is not clear: the best move
                    // changed recently, took little of the effort or its score
                    // is falling.
                    let stability = 1.45 - 0.08 * f64::from(stable_iterations.min(8));
                    let share = best_nodes as f64 / nodes.max(1) as f64;
                    let effort = (1.6 - share) * 1.3;
                    let trend = (1.0 + f64::from(drop) / 120.0).clamp(0.85, 1.6);
                    let target = soft.as_secs_f64() * stability * effort * trend;
                    if control.start.elapsed().as_secs_f64() >= target {
                        break;
                    }
                }
            }
        }
    }

    /// Searches the root with a narrow window around the expected score, which
    /// is widened until the result falls inside.
    fn aspiration(&mut self, pos: &Position, depth: i32) {
        let expected = self.root_moves[self.pv_index].previous;
        let mut delta = p::aspiration();
        if expected != -INFINITE && !is_mate(expected) {
            delta += expected.abs() * p::x_aspiration_scale() / 1024;
        }
        let (mut alpha, mut beta) = (-INFINITE, INFINITE);
        if depth >= 4 && !is_mate(expected) {
            alpha = (expected - delta).max(-INFINITE);
            beta = (expected + delta).min(INFINITE);
        }
        let mut reduction = 0;
        loop {
            let depth = (depth - reduction).max(1);
            self.root_delta = beta - alpha;
            let score = self.search::<Root>(pos, 0, alpha, beta, depth, false);
            let index = self.pv_index;
            self.root_moves[index..].sort_by_key(|m| std::cmp::Reverse(m.score));
            if self.stopped() {
                return;
            }
            if score <= alpha {
                beta = (alpha + beta) / 2;
                alpha = (score - delta).max(-INFINITE);
                reduction = 0;
            } else if score >= beta {
                beta = (score + delta).min(INFINITE);
                reduction = (reduction + 1).min(3);
            } else {
                return;
            }
            delta += delta / 2;
            if delta > 600 {
                (alpha, beta) = (-INFINITE, INFINITE);
            }
        }
    }

    // ----- stopping and reporting ------------------------------------------

    #[inline(always)]
    pub fn stopped(&self) -> bool {
        self.shared.stop.load(Relaxed)
    }

    /// Counts a node and returns whether the search has to end.
    #[inline(always)]
    fn enter_node(&mut self) -> bool {
        if self.stopped() {
            return true;
        }
        self.nodes += 1;
        self.shared.counters[self.id].0.store(self.nodes, Relaxed);
        if self.nodes >= self.next_poll {
            self.poll();
            return self.stopped();
        }
        false
    }

    #[cold]
    fn poll(&mut self) {
        let Some(control) = &mut self.control else {
            self.next_poll = u64::MAX;
            return;
        };
        let total = self.shared.total_nodes();
        let now = Instant::now();
        let elapsed = now - control.start;
        if control.stop.load(Relaxed)
            || control.max_nodes.is_some_and(|limit| total >= limit)
            || control.budget.hard.is_some_and(|limit| elapsed >= limit)
        {
            self.shared.stop.store(true, Relaxed);
        }
        self.next_poll = self.nodes + POLL_INTERVAL;
        if let Some(limit) = control.max_nodes {
            self.next_poll = self.next_poll.min(self.nodes + limit.saturating_sub(total).max(1));
        }
        if now - control.last_report >= HEARTBEAT {
            self.send_info(false);
        }
    }

    /// Publishes the current best lines.
    fn report(&mut self, multipv: usize, iteration_done: bool) {
        let depth = self.root_depth;
        let Some(control) = &mut self.control else { return };
        // The first iterations fly by; do not report every line of them. During the very
        // first one, some lines are not known yet.
        let flies_by = depth == 1 || control.start.elapsed() < Duration::from_millis(200);
        if !iteration_done && flies_by {
            return;
        }
        control.lines = in_order(lines(&self.root_moves, multipv, depth));
        self.send_info(true);
    }

    pub fn last_reported_lines(&mut self) -> Vec<Line> {
        self.control.as_mut().map_or(Vec::new(), |c| std::mem::take(&mut c.lines))
    }

    fn send_info(&mut self, new_lines: bool) {
        let Some(control) = &mut self.control else { return };
        control.last_report = Instant::now();
        let info = Info {
            depth: self.root_depth,
            seldepth: control.lines.first().map_or(0, |l| l.seldepth),
            nodes: self.shared.total_nodes(),
            time: control.start.elapsed(),
            hash_permille: self.shared.table.permille_full(),
            lines: &control.lines,
            sacrifice: None,
            new_lines,
        };
        (control.report)(&info);
    }

    // ----- helpers ---------------------------------------------------------

    /// Draws by repetition, the fifty-move rule, lack of material or because the ending
    /// is known to be one.
    fn is_draw(&self, pos: &Position, ply: usize) -> bool {
        if pos.halfmove_clock() >= 100 {
            // Checkmate on the very last move still counts.
            return !pos.in_check() || !pos.legal_moves().is_empty();
        }
        if pos.insufficient_material() || endgame::probe(pos) == Some(DRAW) {
            return true;
        }
        let reversible = self.frames[ply + BEFORE_ROOT].reversible.min(self.keys.len());
        let hash = pos.hash();
        let mut seen = 0;
        let mut back = 4;
        while back <= reversible {
            if self.keys[self.keys.len() - back] == hash {
                // One repetition within the search is enough: whoever could
                // avoid it the first time can do so the second time. Positions
                // from the game itself have to occur three times.
                seen += 1;
                if back < ply || seen == 2 {
                    return true;
                }
            }
            back += 2;
        }
        false
    }

    /// The value of a position that is mate after a known number of half-moves.
    fn solved<N: NodeKind>(&mut self, pos: &Position, ply: usize, plies: usize) -> i32 {
        if pos.halfmove_clock() as usize + plies > 100 {
            // The fifty-move rule comes first.
            return self.draw_score();
        }
        if N::PV {
            self.frame(ply).pv = endgame::mating_line(pos);
        }
        let end = (ply + plies).min(MAX_PLY);
        if plies % 2 == 1 { mate_in(end) } else { mated_in(end) }
    }

    /// Whether the side to move has a draw by repetition within reach.
    #[inline(always)]
    fn can_repeat(&self, pos: &Position, ply: usize) -> bool {
        can_repeat(pos, &self.keys, self.frames[ply + BEFORE_ROOT].reversible, ply)
    }

    /// Draw scores vary minimally so that the search does not treat all
    /// repetitions as equal and overlook a way out.
    #[inline(always)]
    fn draw_score(&self) -> i32 {
        DRAW + 1 - (self.nodes & 2) as i32
    }

    #[inline(always)]
    fn evaluate(&mut self, pos: &Position) -> i32 {
        match endgame::probe(pos) {
            Some(value) => value,
            None => self.evaluator.evaluate(pos),
        }
    }

    /// The network's evaluation adjusted to the situation: closer to a draw when
    /// nothing has happened for long, and shifted by what earlier search results
    /// taught about similar positions.
    #[inline(always)]
    fn refine(pos: &Position, raw: i32, correction: i32) -> i32 {
        if endgame::probe(pos).is_some() {
            // This is knowledge, not an estimate.
            return raw;
        }
        let value = raw * (220 - pos.halfmove_clock().min(100) as i32) / 220;
        (value + correction).clamp(-EVAL_LIMIT, EVAL_LIMIT)
    }

    /// Descends into the position after `mv`.
    #[inline(always)]
    fn descend(&mut self, pos: &Position, next: &Position, mv: Move, piece: Piece, ply: usize) {
        self.shared.table.prefetch(next.hash());
        self.keys.push(pos.hash());
        let reversible = match next.halfmove_clock() {
            0 => 0,
            _ => self.frame(ply).reversible + 1,
        };
        let slot = History::quiet_slot(pos, mv);
        let frame = self.frame(ply);
        frame.mv = mv;
        frame.moved = piece_to(piece, mv);
        frame.slot = slot;
        frame.reduction = 0;
        self.frame(ply + 1).reversible = reversible;
        self.evaluator.push(pos, mv, next);
    }

    #[inline(always)]
    fn ascend(&mut self) {
        self.keys.pop();
        self.evaluator.pop();
    }

    // ----- main search -----------------------------------------------------

    fn search<N: NodeKind>(
        &mut self,
        pos: &Position,
        ply: usize,
        mut alpha: i32,
        mut beta: i32,
        mut depth: i32,
        cut_node: bool,
    ) -> i32 {
        debug_assert!(alpha < beta && (N::PV || alpha == beta - 1));
        if N::PV {
            self.frame(ply).pv.clear();
        }
        if depth <= 0 {
            return self.quiescence::<N>(pos, ply, alpha, beta);
        }
        if self.enter_node() {
            return 0;
        }
        self.seldepth = self.seldepth.max(ply);

        let in_check = pos.in_check();
        if !N::ROOT {
            if self.is_draw(pos, ply) {
                return self.draw_score();
            }
            if let Some(plies) = endgame::plies_to_mate(pos) {
                return self.solved::<N>(pos, ply, plies.into());
            }
            if ply >= MAX_PLY {
                return if in_check { DRAW } else { self.evaluate(pos) };
            }
            if alpha < DRAW && self.frame(ply).excluded.is_none() && self.can_repeat(pos, ply) {
                alpha = self.draw_score();
                if alpha >= beta {
                    return alpha;
                }
            }
            // A shorter mate has been found already; this line cannot matter.
            alpha = alpha.max(mated_in(ply));
            beta = beta.min(mate_in(ply + 1));
            if alpha >= beta {
                return alpha;
            }
        }

        let us = pos.turn();
        let excluded = self.frame(ply).excluded;
        let previous = self.previous(ply);
        self.frame(ply + 1).cutoffs = 0;

        // ----- hash table -----
        let mut entry = self.shared.table.probe(pos.hash());
        if let Some(e) = &mut entry {
            if e.mv.is_some() && !pos.is_legal(e.mv) {
                // The entry belongs to a different position with a similar key.
                entry = None;
            } else {
                e.score = score_from_table(e.score, ply);
            }
        }
        let table_move = if N::ROOT {
            self.root_moves[self.pv_index].mv
        } else {
            entry.map_or(Move::NONE, |e| e.mv)
        };
        let was_pv = N::PV || entry.is_some_and(|e| e.was_pv);

        if !N::PV
            && excluded.is_none()
            && let Some(e) = entry
            && e.score != NONE
            && e.depth >= depth + i32::from(e.score >= beta)
            && (if e.score >= beta { e.bound.is_lower() } else { e.bound.is_upper() })
            && pos.halfmove_clock() < 90
            && (p::x_cut_agree() == 0 || cut_node == (e.score >= beta) || depth > 5)
        {
            if e.score >= beta
                && e.mv.is_some()
                && !e.mv.is_noisy()
                && let Some(piece) = pos.piece_at(e.mv.from())
            {
                self.history.update_quiet(pos, piece, e.mv, &previous, bonus(depth));
            }
            if e.score >= beta && p::x_early_malus() > 0 {
                let before = self.frames[ply + BEFORE_ROOT - 1].summary();
                self.blame_early_move(before, ply, depth);
            }
            return e.score;
        }

        // ----- static evaluation -----
        let correction = if in_check { 0 } else { self.history.correction(pos, &previous) };
        let raw_eval;
        let mut eval;
        if in_check {
            raw_eval = NONE;
            eval = NONE;
            self.frame(ply).eval = NONE;
        } else if excluded.is_some() {
            raw_eval = NONE;
            eval = self.frame(ply).eval;
        } else {
            raw_eval = match entry {
                Some(e) if e.eval != NONE => e.eval,
                _ => self.evaluate(pos),
            };
            eval = Self::refine(pos, raw_eval, correction);
            self.frame(ply).eval = eval;
            if entry.is_none() {
                self.shared.table.store(
                    pos.hash(),
                    Entry {
                        mv: Move::NONE,
                        score: NONE,
                        eval: raw_eval,
                        depth: 0,
                        bound: Bound::None,
                        was_pv,
                    },
                );
            }
            // A search result is a better estimate than the evaluation.
            if let Some(e) = entry
                && e.score != NONE
                && (if e.score > eval { e.bound.is_lower() } else { e.bound.is_upper() })
            {
                eval = e.score;
            }
        }
        let static_eval = self.frame(ply).eval;

        let before = self.frames[ply + BEFORE_ROOT - 1].summary();
        if !in_check && excluded.is_none() && before.eval != NONE {
            // The change of the evaluation says something about the move that
            // caused it.
            if before.mv.is_some() && !before.mv.is_noisy() {
                let change = -(before.eval + static_eval) * p::eval_bonus() / 16;
                let bonus = change.clamp(-p::eval_bonus_max(), p::eval_bonus_max());
                self.history.update_main(!us, before.slot, before.mv, bonus);
            }
            // The move was searched with less depth because it looked bad. If
            // it indeed made things worse for the opponent, even less will do.
            if before.reduction >= 1
                && depth >= 2
                && before.eval + static_eval > p::hindsight_margin()
            {
                depth -= 1;
            }
        }

        // Is the position getting better for us?
        let improving = !in_check && {
            let two_ago = self.frames[ply + BEFORE_ROOT - 2].eval;
            let four_ago = self.frames[ply + BEFORE_ROOT - 4].eval;
            if two_ago != NONE {
                static_eval > two_ago
            } else {
                four_ago == NONE || static_eval > four_ago
            }
        };

        // ----- pruning the whole node -----
        if !N::PV && !in_check && excluded.is_none() {
            // Reverse futility: so far ahead that a shallow search will not
            // change the outcome.
            if depth <= p::x_rfp_depth()
                && eval < MATE_BOUND
                && beta > -MATE_BOUND
                && eval - p::rfp_margin() * depth + p::rfp_improving() * i32::from(improving)
                    - correction.abs() * p::x_rfp_uncertain() / 16
                    >= beta
            {
                return beta + (eval - beta) / 3;
            }

            // Razoring: so far behind that only tactics could help.
            if depth <= 4 && eval + p::razor_base() + p::razor_slope() * depth * depth < alpha {
                let value = self.quiescence::<NonPv>(pos, ply, alpha, alpha + 1);
                if value <= alpha && !is_mate(value) {
                    return value;
                }
            }

            // Null move: if passing is good enough, a real move will be too.
            // Not in pawn endings, where having to move can be the problem.
            if cut_node
                && depth >= 3
                && eval >= beta
                && static_eval + p::null_depth_slope() * depth - p::null_margin() >= beta
                && previous[0] != NO_MOVE
                && beta > -MATE_BOUND
                && ply >= self.null_min_ply
                && pos.has_pieces(us)
            {
                let reduction = (p::null_base() + p::null_slope() * depth) / 1024
                    + ((eval - beta) / p::null_eval_divisor()).min(3);
                let next = pos.after_null();
                self.shared.table.prefetch(next.hash());
                self.keys.push(pos.hash());
                let frame = self.frame(ply);
                frame.mv = Move::NONE;
                frame.moved = NO_MOVE;
                frame.reduction = 0;
                self.frame(ply + 1).reversible = 0;
                self.evaluator.push_null();
                let mut value = -self.search::<NonPv>(
                    &next,
                    ply + 1,
                    -beta,
                    -beta + 1,
                    depth - reduction,
                    false,
                );
                self.ascend();
                if self.stopped() {
                    return 0;
                }
                if value >= beta {
                    if value >= MATE_BOUND {
                        value = beta;
                    }
                    if self.null_min_ply > 0 || depth < 15 {
                        return value;
                    }
                    // At high depth, make sure that this is not a zugzwang.
                    self.null_min_ply = ply + 3 * (depth - reduction) as usize / 4;
                    let check =
                        self.search::<NonPv>(pos, ply, beta - 1, beta, depth - reduction, false);
                    self.null_min_ply = 0;
                    if check >= beta {
                        return value;
                    }
                }
            }
        }

        // Without a move to try first the full depth is not worth its price; the
        // next iteration will have one.
        if depth >= p::x_iir_depth()
            && excluded.is_none()
            && (N::PV || cut_node)
            && table_move.is_none()
        {
            depth -= 1;
        }

        // ProbCut: a good capture that beats beta by a margin at lower depth
        // very likely does so at full depth, too.
        let raised_beta =
            beta + p::probcut_margin() - p::probcut_improving() * i32::from(improving);
        if !N::PV
            && !in_check
            && depth >= p::x_probcut_depth()
            && excluded.is_none()
            && !is_mate(beta)
            && !entry
                .is_some_and(|e| e.score != NONE && e.score < raised_beta && e.depth >= depth - 3)
        {
            let first = if table_move.is_noisy() { table_move } else { Move::NONE };
            let mut picker = MovePicker::noisy(first, raised_beta - static_eval, &self.moves);
            while let Some(m) = picker.next(pos, &mut self.moves, self.history, &previous) {
                let mv = m.mv;
                let Some(piece) = pos.piece_at(mv.from()) else { continue };
                self.shared.table.prefetch(pos.approximate_hash_after(mv));
                let next = pos.after(mv);
                self.descend(pos, &next, mv, piece, ply);
                let mut value =
                    -self.quiescence::<NonPv>(&next, ply + 1, -raised_beta, -raised_beta + 1);
                if value >= raised_beta {
                    value = -self.search::<NonPv>(
                        &next,
                        ply + 1,
                        -raised_beta,
                        -raised_beta + 1,
                        depth - 4,
                        !cut_node,
                    );
                }
                self.ascend();
                if self.stopped() {
                    return 0;
                }
                if value >= raised_beta {
                    picker.finish(&mut self.moves);
                    self.shared.table.store(
                        pos.hash(),
                        Entry {
                            mv,
                            score: score_to_table(value, ply),
                            eval: raw_eval,
                            depth: depth - 3,
                            bound: Bound::Lower,
                            was_pv,
                        },
                    );
                    return if is_mate(value) { value } else { value - (raised_beta - beta) };
                }
            }
            picker.finish(&mut self.moves);
        }

        // The same idea based on nothing but the hash table.
        let far_beta = beta + p::table_cut_margin();
        if !N::PV
            && excluded.is_none()
            && !is_mate(beta)
            && let Some(e) = entry
            && e.bound.is_lower()
            && e.depth >= depth - 4
            && e.score != NONE
            && e.score >= far_beta
            && !is_mate(e.score)
        {
            return far_beta;
        }

        // ----- moves -----
        let original_alpha = alpha;
        let table_move_noisy = table_move.is_some() && table_move.is_noisy();
        let mut best = -INFINITE;
        let mut best_move = Move::NONE;
        let mut count = 0;
        let mut quiets = Tried::new();
        let mut noisies = Tried::new();
        self.frame(ply + 1).extensions = self.frame(ply).extensions;

        let mut picker = if N::ROOT && p::x_root_order() > 0 && self.root_depth >= 4 {
            // The best move of the last iteration, then the others by how much
            // work it took to refute them.
            let others = &mut self.root_moves[self.pv_index + 1..];
            others.sort_by_key(|m| (std::cmp::Reverse(m.score), std::cmp::Reverse(m.nodes)));
            let order = self.root_moves[self.pv_index..].iter().map(|m| m.mv);
            MovePicker::given(order, &mut self.moves)
        } else {
            MovePicker::new(table_move, ply, &self.moves)
        };
        while let Some(m) = picker.next(pos, &mut self.moves, self.history, &previous) {
            let (mv, history) = (m.mv, m.history);
            if mv == excluded {
                continue;
            }
            if N::ROOT && !self.root_moves[self.pv_index..].iter().any(|m| m.mv == mv) {
                continue;
            }
            let Some(piece) = pos.piece_at(mv.from()) else { continue };
            // Memory is slow: ask for the entry of the next position now, and it
            // arrives while the move is examined and made.
            self.shared.table.prefetch(pos.approximate_hash_after(mv));
            count += 1;
            let quiet = !mv.is_noisy();
            let gives_check = pos.gives_check(mv);
            let base_reduction = p::lmr_base()
                + self.logarithms[depth.min(63) as usize] * self.logarithms[count.min(63)]
                    / p::lmr_divisor();

            // ----- pruning single moves -----
            if !N::ROOT && best > -MATE_BOUND && pos.has_pieces(us) {
                if quiet {
                    let reduced = (depth
                        - (base_reduction - history * 1024 / p::lmr_history()) / 1024)
                        .max(0);
                    // Enough moves have been tried without success.
                    let enough = (p::lmp_base() + p::lmp_slope() * depth * depth)
                        / (16 * (2 - i32::from(improving)));
                    if count as i32 >= enough {
                        picker.skip_quiets();
                    }
                    // The move is unlikely to bring us back into the window.
                    if !in_check
                        && !gives_check
                        && reduced <= 8
                        && static_eval + p::futility_base() + p::futility_slope() * reduced <= alpha
                    {
                        picker.skip_quiets();
                        continue;
                    }
                    if reduced <= 5 && history < -p::history_pruning() * depth {
                        continue;
                    }
                    if reduced <= 8
                        && !pos.see_ge(mv, -p::see_quiet() * reduced * reduced, &SEE_VALUES)
                    {
                        continue;
                    }
                } else {
                    let threshold = -p::see_noisy() * depth - history / 48;
                    if depth <= 9 && !pos.see_ge(mv, threshold.min(0), &SEE_VALUES) {
                        continue;
                    }
                }
            }

            // ----- extensions -----
            // If every other move is clearly worse than the hash move, there is
            // no real choice, and the line deserves to be searched deeper.
            let mut extension = 0;
            if !N::ROOT
                && mv == table_move
                && excluded.is_none()
                && depth >= p::x_singular_depth()
                && (ply as i32) < 2 * self.root_depth
                && let Some(e) = entry
                && e.depth >= depth - 3
                && e.bound.is_lower()
                && e.score != NONE
                && !is_mate(e.score)
            {
                let target = e.score - depth * p::singular_margin() / 16;
                self.frame(ply).excluded = mv;
                let value =
                    self.search::<NonPv>(pos, ply, target - 1, target, (depth - 1) / 2, cut_node);
                self.frame(ply).excluded = Move::NONE;
                if self.stopped() {
                    return 0;
                }
                if value < target {
                    extension = 1;
                    if !N::PV
                        && value < target - p::double_margin()
                        && self.frame(ply).extensions < 10
                    {
                        extension = 2;
                        if quiet && value < target - p::triple_margin() {
                            extension = 3;
                        }
                    }
                } else if value >= beta && !is_mate(value) {
                    // Even without the best move we would exceed beta.
                    picker.finish(&mut self.moves);
                    return value;
                } else if e.score >= beta {
                    extension = -2;
                } else if cut_node {
                    extension = -1;
                }
                let extensions = self.frame(ply).extensions + i32::from(extension >= 2);
                self.frame(ply + 1).extensions = extensions;
            } else {
                self.frame(ply + 1).extensions = self.frame(ply).extensions;
            }

            // ----- recursion -----
            let nodes_before = self.nodes;
            let next = pos.after(mv);
            self.descend(pos, &next, mv, piece, ply);
            self.frame(ply).count = count;
            let mut new_depth = depth - 1 + extension;
            let mut value = -INFINITE;

            if depth >= 2 && count > 1 + usize::from(N::ROOT) {
                let mut reduction = base_reduction;
                if quiet {
                    reduction -= history * 1024 / p::lmr_history();
                } else {
                    reduction -= 1024 + history * 1024 / p::lmr_noisy_history();
                    if p::x_lmr_bad_noisy() > 0 && picker.in_bad_noisy() {
                        reduction += p::x_lmr_bad_noisy();
                    }
                }
                if N::PV {
                    reduction -=
                        p::x_lmr_window() * (beta - alpha).min(self.root_delta) / self.root_delta;
                }
                if !N::PV {
                    reduction += p::lmr_non_pv();
                }
                if cut_node {
                    reduction += p::lmr_cut_node();
                }
                if !improving {
                    reduction += p::lmr_not_improving();
                }
                if was_pv {
                    reduction -= p::lmr_was_pv();
                }
                if table_move_noisy && quiet {
                    reduction += p::lmr_noisy_table_move();
                }
                if self.frame(ply + 1).cutoffs > 3 {
                    reduction += p::lmr_child_cutoffs();
                }
                if gives_check {
                    reduction -= p::lmr_check();
                }
                // Where the evaluation is known to be unreliable, look closer.
                reduction -= correction.abs() * p::lmr_uncertain();

                let reduced = (new_depth - reduction / 1024).clamp(1.min(new_depth), new_depth);
                self.frame(ply).reduction = new_depth - reduced;
                value = -self.search::<NonPv>(&next, ply + 1, -alpha - 1, -alpha, reduced, true);
                self.frame(ply).reduction = 0;
                if value > alpha && reduced < new_depth {
                    // Better than expected: look again, how deep depends on how
                    // much better.
                    new_depth += i32::from(value > best + p::lmr_deeper() + 2 * new_depth);
                    new_depth -= i32::from(value < best + new_depth);
                    if reduced < new_depth {
                        value = -self.search::<NonPv>(
                            &next,
                            ply + 1,
                            -alpha - 1,
                            -alpha,
                            new_depth,
                            !cut_node,
                        );
                    }
                    if quiet {
                        let change = if value <= alpha { -malus(depth) } else { bonus(depth) };
                        self.history.update_continuation(piece, mv, &previous, change);
                    }
                }
            } else if !N::PV || count > 1 {
                value =
                    -self.search::<NonPv>(&next, ply + 1, -alpha - 1, -alpha, new_depth, !cut_node);
            }
            if N::PV && (count == 1 || value > alpha) {
                value = -self.search::<Pv>(&next, ply + 1, -beta, -alpha, new_depth, false);
            }
            self.ascend();
            if self.stopped() {
                return 0;
            }

            if N::ROOT {
                let spent = self.nodes - nodes_before;
                let seldepth = self.seldepth;
                let tail = std::mem::take(&mut self.frame(1).pv);
                if let Some(m) = self.root_moves.iter_mut().find(|m| m.mv == mv) {
                    m.nodes += spent;
                    if count == 1 || value > alpha {
                        m.score = value;
                        m.seldepth = seldepth;
                        // If the move is even better than expected, there is no new
                        // continuation yet, and the old one is as good as any.
                        if !tail.is_empty() || value < beta || is_mate(value) {
                            m.pv.truncate(1);
                            m.pv.extend_from_slice(&tail);
                        }
                    } else {
                        m.score = -INFINITE;
                    }
                }
                self.frame(1).pv = tail;
            }

            // ----- result -----
            if value > best {
                best = value;
                if value > alpha {
                    best_move = mv;
                    if N::PV && !N::ROOT {
                        let (above, below) = self.frames.split_at_mut(ply + BEFORE_ROOT + 1);
                        let pv = &mut above[ply + BEFORE_ROOT].pv;
                        pv.clear();
                        pv.push(mv);
                        pv.extend_from_slice(&below[0].pv);
                    }
                    if value >= beta {
                        self.frame(ply).cutoffs += 1;
                        break;
                    }
                    alpha = value;
                    // The other moves now have to beat a good one, which is
                    // less likely.
                    if (3..=12).contains(&depth) && !is_mate(value) {
                        depth -= 1;
                    }
                }
            }
            if mv != best_move {
                if quiet { quiets.push(piece, mv) } else { noisies.push(piece, mv) }
            }
        }
        picker.finish(&mut self.moves);

        if count == 0 {
            return if excluded.is_some() {
                alpha
            } else if in_check {
                mated_in(ply)
            } else {
                DRAW
            };
        }

        // ----- learning -----
        if best_move.is_some()
            && (best >= beta || p::x_learn_exact() > 0)
            && let Some(piece) = pos.piece_at(best_move.from())
        {
            let malus = -malus(depth);
            let bonus = bonus(depth + p::x_big_bonus() * i32::from(best > beta + 80));
            if best_move.is_noisy() {
                self.history.update_capture(pos, piece, best_move, bonus);
            } else {
                self.history.update_quiet(pos, piece, best_move, &previous, bonus);
                self.history.update_low(ply, best_move, bonus);
                for &(piece, mv) in quiets.as_slice() {
                    self.history.update_quiet(pos, piece, mv, &previous, malus);
                    self.history.update_low(ply, mv, malus);
                }
            }
            if best >= beta && p::x_early_malus() > 0 {
                self.blame_early_move(before, ply, depth);
            }
            for &(piece, mv) in noisies.as_slice() {
                self.history.update_capture(pos, piece, mv, malus);
            }
        } else if !N::ROOT && best_move.is_none() && before.mv.is_some() && !before.mv.is_noisy() {
            // Nothing works against the previous move, so it was a good one.
            let reward = bonus(depth) * p::refuter_bonus() / 1024;
            self.history.update_main(!us, before.slot, before.mv, reward);
            if p::x_refuter_cont() > 0 {
                let reward = bonus(depth) * p::x_refuter_cont() / 1024;
                let earlier = self.previous_before(ply);
                self.history.update_continuation_at(before.moved, &earlier, reward);
            }
        }

        let partial = N::ROOT && (self.pv_index > 0 || self.restricted);
        if excluded.is_none() && !partial {
            let bound = if best >= beta {
                Bound::Lower
            } else if best > original_alpha {
                Bound::Exact
            } else {
                Bound::Upper
            };
            self.shared.table.store(
                pos.hash(),
                Entry {
                    mv: best_move,
                    score: score_to_table(best, ply),
                    eval: raw_eval,
                    depth,
                    bound,
                    was_pv,
                },
            );
            if !in_check
                && !(best_move.is_some() && best_move.is_noisy())
                && !(bound == Bound::Lower && best <= static_eval)
                && !(bound == Bound::Upper && best >= static_eval)
                && !is_mate(best)
            {
                let difference = best - static_eval;
                self.history.update_correction(pos, depth, difference, &previous);
            }
        }
        debug_assert!(best > -INFINITE && best < INFINITE);
        best
    }

    /// The previous move was quiet, one of the first tried, and has just been
    /// refuted: it should not have been tried that early.
    fn blame_early_move(&mut self, before: Before, ply: usize, depth: i32) {
        if before.mv.is_some() && !before.mv.is_noisy() && before.count <= 2 {
            let penalty = -malus(depth + 1) * p::x_early_malus() / 1024;
            let earlier = self.previous_before(ply);
            self.history.update_continuation_at(before.moved, &earlier, penalty);
        }
    }

    // ----- quiescence ------------------------------------------------------

    /// Resolves captures so that the evaluation is only applied to quiet
    /// positions.
    fn quiescence<N: NodeKind>(
        &mut self,
        pos: &Position,
        ply: usize,
        mut alpha: i32,
        beta: i32,
    ) -> i32 {
        if N::PV {
            self.frame(ply).pv.clear();
        }
        if self.enter_node() {
            return 0;
        }
        self.seldepth = self.seldepth.max(ply);
        if self.is_draw(pos, ply) {
            return self.draw_score();
        }
        if let Some(plies) = endgame::plies_to_mate(pos) {
            return self.solved::<N>(pos, ply, plies.into());
        }
        let in_check = pos.in_check();
        if ply >= MAX_PLY {
            return if in_check { DRAW } else { self.evaluate(pos) };
        }
        if alpha < DRAW && self.can_repeat(pos, ply) {
            alpha = self.draw_score();
            if alpha >= beta {
                return alpha;
            }
        }

        let mut entry = self.shared.table.probe(pos.hash());
        if let Some(e) = &mut entry {
            if e.mv.is_some() && !pos.is_legal(e.mv) {
                entry = None;
            } else {
                e.score = score_from_table(e.score, ply);
            }
        }
        if !N::PV
            && let Some(e) = entry
            && e.score != NONE
            && (if e.score >= beta { e.bound.is_lower() } else { e.bound.is_upper() })
        {
            return e.score;
        }
        let was_pv = N::PV || entry.is_some_and(|e| e.was_pv);
        let previous = self.previous(ply);

        let mut raw_eval = NONE;
        let mut best = mated_in(ply);
        let mut futility = -INFINITE;
        if !in_check {
            raw_eval = match entry {
                Some(e) if e.eval != NONE => e.eval,
                _ => self.evaluate(pos),
            };
            best = Self::refine(pos, raw_eval, self.history.correction(pos, &previous));
            self.frame(ply).eval = best;
            if let Some(e) = entry
                && e.score != NONE
                && !is_mate(e.score)
                && (if e.score > best { e.bound.is_lower() } else { e.bound.is_upper() })
            {
                best = e.score;
            }
            if best >= beta {
                if entry.is_none() {
                    self.shared.table.store(
                        pos.hash(),
                        Entry {
                            mv: Move::NONE,
                            score: score_to_table(best, ply),
                            eval: raw_eval,
                            depth: 0,
                            bound: Bound::Lower,
                            was_pv: false,
                        },
                    );
                }
                return best;
            }
            alpha = alpha.max(best);
            futility = best + p::qs_futility();
        } else {
            self.frame(ply).eval = NONE;
        }

        let original_alpha = alpha;
        let table_move = match entry {
            Some(e) if in_check || e.mv.is_noisy() => e.mv,
            _ => Move::NONE,
        };
        let mut best_move = Move::NONE;
        let mut picker = if in_check {
            MovePicker::new(table_move, usize::MAX, &self.moves)
        } else {
            MovePicker::noisy(table_move, -p::x_qs_see(), &self.moves)
        };
        let mut count = 0;
        let before = self.frames[ply + BEFORE_ROOT - 1].mv;
        while let Some(m) = picker.next(pos, &mut self.moves, self.history, &previous) {
            let mv = m.mv;
            let Some(piece) = pos.piece_at(mv.from()) else { continue };
            count += 1;
            if count > p::x_qs_moves()
                && !in_check
                && best > -MATE_BOUND
                && !(before.is_some() && before.to() == mv.to())
                && !mv.is_promotion()
                && !pos.gives_check(mv)
            {
                continue;
            }
            if best > -MATE_BOUND {
                if in_check {
                    // One way out of check has been found. Look at other
                    // captures, but not at every quiet move.
                    if !mv.is_noisy() {
                        picker.skip_quiets();
                        continue;
                    }
                    if picker.in_bad_noisy() {
                        break;
                    }
                } else if futility <= alpha && !pos.gives_check(mv) {
                    // Even winning the piece would not be enough.
                    let gain = match pos.piece_at(mv.to()) {
                        Some(victim) => SEE_VALUES[victim.kind().idx()],
                        None => SEE_VALUES[0],
                    };
                    let promotion = match mv.promoted() {
                        Some(kind) => SEE_VALUES[kind.idx()],
                        None => 0,
                    };
                    let hope = futility + gain + promotion;
                    if hope <= alpha {
                        best = best.max(hope.min(EVAL_LIMIT));
                        continue;
                    }
                    if !pos.see_ge(mv, 1, &SEE_VALUES) {
                        best = best.max(futility.min(EVAL_LIMIT));
                        continue;
                    }
                }
            }

            self.shared.table.prefetch(pos.approximate_hash_after(mv));
            let next = pos.after(mv);
            self.descend(pos, &next, mv, piece, ply);
            let value = -self.quiescence::<N>(&next, ply + 1, -beta, -alpha);
            self.ascend();
            if self.stopped() {
                return 0;
            }
            if value > best {
                best = value;
                if value > alpha {
                    best_move = mv;
                    if N::PV {
                        let (above, below) = self.frames.split_at_mut(ply + BEFORE_ROOT + 1);
                        let pv = &mut above[ply + BEFORE_ROOT].pv;
                        pv.clear();
                        pv.push(mv);
                        pv.extend_from_slice(&below[0].pv);
                    }
                    if value >= beta {
                        break;
                    }
                    alpha = value;
                }
            }
        }
        picker.finish(&mut self.moves);

        let bound = if best >= beta {
            Bound::Lower
        } else if N::PV && best > original_alpha {
            Bound::Exact
        } else {
            Bound::Upper
        };
        self.shared.table.store(
            pos.hash(),
            Entry {
                mv: best_move,
                score: score_to_table(best, ply),
                eval: raw_eval,
                depth: 0,
                bound,
                was_pv,
            },
        );
        best
    }
}

/// How strongly a good move is rewarded, growing with depth.
#[inline(always)]
fn bonus(depth: i32) -> i32 {
    (p::history_bonus_slope() * depth - p::history_bonus_offset()).min(p::history_bonus_max())
}

#[inline(always)]
fn malus(depth: i32) -> i32 {
    (p::history_malus_slope() * depth - p::history_malus_offset()).min(p::history_malus_max())
}

/// Moves that were searched without success. If there are more than fit, the
/// rest is forgotten, which does no harm.
struct Tried {
    moves: [MaybeUninit<(Piece, Move)>; 32],
    len: usize,
}

impl Tried {
    /// Leaves the memory as it is, because every node needs two of these and
    /// hardly ever fills them.
    #[inline(always)]
    fn new() -> Tried {
        Tried { moves: [const { MaybeUninit::uninit() }; 32], len: 0 }
    }

    #[inline(always)]
    fn push(&mut self, piece: Piece, mv: Move) {
        if let Some(slot) = self.moves.get_mut(self.len) {
            slot.write((piece, mv));
            self.len += 1;
        }
    }

    fn as_slice(&self) -> &[(Piece, Move)] {
        // SAFETY: the first `len` entries were initialised by `push`, and
        // `MaybeUninit<T>` has the same layout as `T`.
        unsafe { std::slice::from_raw_parts(self.moves.as_ptr().cast(), self.len) }
    }
}

/// Makes lines from two iterations fit together. The newer one has shown that the others
/// are not better than the best move, whatever was thought before.
pub(crate) fn in_order(mut lines: Vec<Line>) -> Vec<Line> {
    for i in 1..lines.len() {
        lines[i].score = lines[i].score.min(lines[i - 1].score);
    }
    lines
}

/// The best lines in presentable form. If the last iteration is not finished, the others
/// come from the one before.
pub(crate) fn lines(root_moves: &[RootMove], multipv: usize, depth: i32) -> Vec<Line> {
    root_moves
        .iter()
        .take(multipv)
        .filter(|m| m.known_score() != -INFINITE)
        .map(|m| Line {
            mv: m.mv,
            score: Score::from_internal(m.known_score()),
            pv: m.pv.clone(),
            depth: if m.score != -INFINITE { depth } else { depth - 1 },
            seldepth: m.seldepth,
        })
        .collect()
}

const _: () = assert!(PieceType::ALL.len() == SEE_VALUES.len());
