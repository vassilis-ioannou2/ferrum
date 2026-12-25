//! Plays for brilliant moves.
//!
//! The steps share the time for a move, and the last one makes sure that the game
//! does not suffer:
//!
//! 1. A normal search finds the best move and what it is worth.
//! 2. A second one looks at nothing but the sacrifices, several at once. Most
//!    positions have some, but nearly always they are hopeless, which does not take
//!    long to see. For the others, the engine foresees what the opponent will do:
//!    nobody is impressed by a piece that is not taken, or that comes back at once.
//! 3. If there is no good one yet, the engine sets a trap: among the moves that are
//!    practically equal, it looks for the one after which the opponent is most
//!    likely to allow a sacrifice. How likely mistakes are, it learns from the
//!    moves the opponent has made so far. It also prefers moves that keep the
//!    pieces on the board, because they are what sacrifices are made of.
//! 4. If a different move came out, a normal search compares the two. Only if
//!    the difference is really small, and the position still good, does the engine
//!    play it. Otherwise it plays the best move.

use super::*;
use crate::engine::{Info, SearchResult};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

/// When the steps end, as shares of the whole time: the normal search, a glance at
/// the sacrifices, a closer look at them, and the comparison with the best move.
const SEARCHED: f64 = 0.45;
const GLANCED: f64 = 0.52;
const HUNTED: f64 = 0.64;
const COMPARED: f64 = 0.78;
/// If the best move is a sacrifice, this is when to look at the alternatives.
const CONFIRMED: f64 = 0.8;
/// How much setting a trap may take, and when it has to be finished.
const TRAP: f64 = 0.25;
const TRAPPED: f64 = 0.87;

/// How much it may take to foresee what the opponent is going to do. For each
/// sacrifice, that takes about so many small searches.
const FORESIGHT: f64 = 0.08;
const SMALL_SEARCHES: f64 = 8.0;

/// How many moves to consider for a trap, and how likely a reply has to be.
const CANDIDATES: usize = 8;
const LEAST_LIKELY: f64 = 0.04;
/// How much more likely a sacrifice has to become to be worth it.
const LEAST_GAIN: f64 = 0.04;
/// How [`Opponent::daring`] one has to be for that.
const WORTH_A_TRAP: f64 = 0.6;
/// How much more a full board is worth than an empty one against a careless
/// opponent, in the same units, and after how many half-moves of the expected line
/// the pieces are counted.
const RICHNESS: f64 = 1.0;
const FORESEEN: usize = 4;

/// How many points a move may cost that only prepares a sacrifice, and what the position
/// has to be worth afterwards.
const PRICE_BEFORE: Scale = Scale { level: 0.015, ahead: 0.06, centipawns: 300 };
const LEAST_VALUE_BEFORE: i32 = -25;

/// Is such a move good enough? See [`is_sound`].
fn is_harmless(ours: Score, best: Score, daring: f64) -> bool {
    match (ours, best) {
        (Score::Cp(a), Score::Cp(b)) => {
            a >= LEAST_VALUE_BEFORE.min(b) && cost(ours, best) <= PRICE_BEFORE.at(a) * daring
        }
        _ => false,
    }
}

impl Engine {
    /// Like [`Engine::search`], but prefers sound sacrifices and plays for them, as
    /// long as they are nearly as good as the best move. The result says whether the
    /// move is one.
    ///
    /// `before` is the position before the opponent's last move, if there was one.
    ///
    /// Without any limit, or with several lines, there is nothing to decide. That is a
    /// case for [`Engine::analyse_for_brilliance`].
    pub fn search_for_brilliance(
        &mut self,
        pos: &Position,
        before: Option<&Position>,
        game_history: &[u64],
        limits: &Limits,
        stop: &AtomicBool,
        report: &mut dyn FnMut(&Info),
    ) -> SearchResult {
        if !limits.is_limited() || limits.multipv > 1 {
            return self.analyse_for_brilliance(pos, before, game_history, limits, stop, report);
        }
        let whole = self.begin(limits);
        let (sacrifices, others) = divided(pos, before, &whole.only);
        let plan = whole.budget.hard;
        let mut play = Play {
            engine: self,
            pos,
            game_history,
            stop,
            report,
            whole,
            plan,
            sacrifices,
            others,
            searched: 0,
            nodes: 0,
            shown: Vec::new(),
        };
        let (line, sacrifice) = play.choose(before);
        let result = SearchResult {
            best: line.as_ref().map(|line| line.mv),
            depth: line.as_ref().map_or(0, |line| line.depth),
            lines: line.into_iter().collect(),
            nodes: play.nodes,
            time: play.whole.start.elapsed(),
            sacrifice,
        };
        play.finish(&result);
        result
    }
}

/// The searches for one move.
struct Play<'a> {
    engine: &'a mut Engine,
    pos: &'a Position,
    game_history: &'a [u64],
    stop: &'a AtomicBool,
    report: &'a mut dyn FnMut(&Info),
    /// The limits for everything together.
    whole: Job,
    /// How long all of it is going to take, if that is known.
    plan: Option<Duration>,
    /// All moves.
    sacrifices: Vec<Move>,
    others: Vec<Move>,
    /// The nodes of the first search, and of all that are over.
    searched: u64,
    nodes: u64,
    /// The line reported last.
    shown: Vec<Line>,
}

impl Play<'_> {
    /// Finds the move to play, and what there is to say about it if it is a sacrifice.
    fn choose(&mut self, before: Option<&Position>) -> (Option<Line>, Option<Sacrifice>) {
        let Some(best) = self.first() else { return (None, None) };
        if let Some(before) = before {
            self.engine.opponent.observe(before, best.score);
        }
        let (line, sacrifice) = self.improve(best);
        self.engine.opponent.leave(&self.pos.after(line.mv), line.score);
        (Some(line), sacrifice)
    }

    /// The normal search at the beginning.
    fn first(&mut self) -> Option<Line> {
        let mut job = self.until(SEARCHED);
        // If the time depends on how clear the position is, this search decides
        // how much the others get.
        let open = self.whole.budget.soft.is_some();
        job.budget.soft = self.whole.budget.soft.map(|soft| soft.mul_f64(SEARCHED));
        let result = self.search(job, Show::Best);
        if open {
            let plan = result.time.div_f64(SEARCHED);
            self.plan = self.plan.map(|longest| longest.min(plan));
        }
        self.searched = result.nodes;
        // With hardly any time there may be a move, but no line.
        let line = |mv| Line { mv, score: Score::Cp(0), pv: vec![mv], depth: 0, seldepth: 0 };
        result.lines.into_iter().next().or(result.best.map(line))
    }

    /// Looks for something more beautiful than the best move.
    fn improve(&mut self, best: Line) -> (Line, Option<Sacrifice>) {
        if self.stop.load(Relaxed) || self.sacrifices.len() + self.others.len() < 2 {
            return (best, None);
        }
        if self.sacrifices.contains(&best.mv) && !self.outlook(best.mv).bait.is_empty() {
            return self.confirm(best);
        }
        let (lost, won) = match best.score {
            Score::Cp(value) => (value < LEAST_VALUE, value >= WON),
            Score::Mate(n) => (n < 0, n > 0),
        };
        if !lost && let Some((line, sacrifice)) = self.hunt(&best) {
            return (line, Some(sacrifice));
        }
        // Whoever is winning does not have to prepare anything, and a strong opponent
        // sees most traps.
        let worth_it = !lost && !won && self.engine.opponent.daring() >= WORTH_A_TRAP;
        match if worth_it { self.set_trap(&best) } else { None } {
            Some(mv) => self.compare(&best, mv, 1.0),
            None => (self.go_on(best), None),
        }
    }

    /// What the opponent will probably do after these sacrifices.
    fn outlooks(&mut self, sacrifices: &[Move]) -> Vec<Outlook> {
        let searches = SMALL_SEARCHES * sacrifices.len() as f64;
        let nodes = (self.expected_nodes() * FORESIGHT / searches).min(MOST_NODES) as u64 + 1;
        let deadline = self.plan.map(|plan| self.whole.start + plan);
        let (pos, hashes) = (self.pos, self.game_history);
        let (outlooks, spent) =
            self.engine.outlooks(pos, hashes, sacrifices, nodes, self.stop, deadline);
        self.nodes += spent;
        outlooks
    }

    fn outlook(&mut self, sacrifice: Move) -> Outlook {
        self.outlooks(&[sacrifice]).pop().unwrap_or_default()
    }

    /// About how many nodes there is time for. The first search has shown that.
    fn expected_nodes(&self) -> f64 {
        self.whole.nodes.map_or(self.searched as f64 / SEARCHED, |nodes| nodes as f64)
    }

    /// Looks for a sacrifice that is nearly as good as the best move, and that the
    /// opponent is likely to take.
    fn hunt(&mut self, best: &Line) -> Option<(Line, Sacrifice)> {
        let mut hopeful = self.sacrifices.clone();
        hopeful.retain(|mv| *mv != best.mv);
        let mut lines = Vec::new();
        for (until, (most, doubt)) in [(GLANCED, AT_A_GLANCE), (HUNTED, CLOSER)] {
            if hopeful.is_empty() {
                return None;
            }
            let multipv = hopeful.len().min(most);
            let job = Job { only: hopeful, multipv, ..self.until(until) };
            lines = self.search(job, Show::Nothing).lines;
            lines.retain(|line| is_promising(line.score, best.score, doubt));
            hopeful = lines.iter().map(|line| line.mv).collect();
        }
        let outlooks = self.outlooks(&hopeful);
        let found = most_beautiful(&lines, &outlooks, best.score)?;
        let (chosen, sacrifice) = self.compare(best, found, COMPARED);
        Some(chosen).zip(sacrifice)
    }

    /// The best move is a sacrifice. Makes sure of that, and that it is not only a way
    /// to limit the damage.
    fn confirm(&mut self, best: Line) -> (Line, Option<Sacrifice>) {
        let result = self.search(self.until(CONFIRMED), Show::Best);
        let best = deeper(result.lines.into_iter().next(), best);
        if self.others.is_empty() || !self.sacrifices.contains(&best.mv) {
            return (best, None);
        }
        let job = Job { only: self.others.clone(), ..self.until(1.0) };
        let other = self.search(job, Show::Nothing).lines.into_iter().next();
        let sacrifice =
            other.filter(|other| other.depth > 0).and_then(|other| self.judge(&best, &other));
        (best, sacrifice)
    }

    /// Compares a sacrifice, or a move that prepares one, with the best move.
    fn compare(&mut self, best: &Line, other: Move, until: f64) -> (Line, Option<Sacrifice>) {
        let sacrifice = self.sacrifices.contains(&other);
        let job = Job { only: vec![best.mv, other], multipv: 2, ..self.until(until) };
        let lines = self.search(job, Show::Preferred(other, sacrifice)).lines;
        let daring = self.engine.opponent.daring();
        let chosen = preferred(&lines, other, sacrifice, daring).cloned();
        match chosen {
            // A quick look is not enough to do without the best move.
            Some(chosen) if chosen.mv == other && chosen.depth >= best.depth.min(8) => {
                let best = lines.iter().find(|line| line.mv != other).filter(|_| sacrifice);
                let sacrifice = best.and_then(|best| self.judge(&chosen, best));
                (chosen, sacrifice)
            }
            chosen => (deeper(chosen.filter(|line| line.mv != other), best.clone()), None),
        }
    }

    fn judge(&mut self, ours: &Line, other: &Line) -> Option<Sacrifice> {
        let first_sight = self.engine.static_evaluation(self.pos);
        let outlook = self.outlook(ours.mv);
        let daring = self.engine.opponent.daring();
        let good = is_worthy(self.pos, ours.score, other, first_sight, &outlook, daring);
        good.then(|| outlook.into())
    }

    /// Continues the normal search until the time is up. What it learnt before is
    /// still in the table.
    fn go_on(&mut self, best: Line) -> Line {
        let result = self.search(self.until(1.0), Show::Best);
        deeper(result.lines.into_iter().next(), best)
    }

    /// Among the moves that are practically as good as the best one, finds the one
    /// after which the opponent is most likely to allow a sacrifice.
    fn set_trap(&mut self, best: &Line) -> Option<Move> {
        let (whim, daring) = (self.engine.opponent.whim(), self.engine.opponent.daring());
        let budget = self.expected_nodes() * TRAP * daring;
        let deadline = self.plan.map(|plan| self.whole.start + plan.mul_f64(TRAPPED));

        let most = MOST_NODES * CANDIDATES as f64 * 4.0;
        let nodes = Some((budget * 0.15).min(most) as u64 + 1);
        let mut only = self.others.clone();
        if !only.contains(&best.mv) {
            only.push(best.mv);
        }
        let job = Job { nodes, multipv: CANDIDATES, only, ..self.until(TRAPPED) };
        let mut candidates = self.search(job, Show::Nothing).lines;
        let top = candidates.first()?.score;
        candidates.retain(|line| is_harmless(line.score, top, daring) || line.mv == best.mv);
        if candidates.len() < 2 {
            return None;
        }

        // What will the opponent reply to each of them?
        let pos = self.pos;
        let mut hashes = self.game_history.to_vec();
        hashes.push(pos.hash());
        let nodes = (budget * 0.15 / candidates.len() as f64).min(MOST_NODES) as u64;
        let (replies, spent) =
            self.engine.spread(&candidates, self.stop, deadline, |worker, line| {
                likely_replies(worker, &pos.after(line.mv), &hashes, nodes, whim)
            });
        self.nodes += spent;
        let mut branches = Vec::new();
        for (index, replies) in replies.into_iter().enumerate() {
            let replies = replies.unwrap_or_default().into_iter();
            let likely = replies.filter(|(_, chance)| *chance >= LEAST_LIKELY);
            branches.extend(likely.map(|(mv, chance)| (index, mv, chance)));
        }

        // And what does that allow?
        let nodes = (budget * 0.7 / branches.len().max(1) as f64 / 2.0).min(MOST_NODES) as u64;
        let (promises, spent) =
            self.engine.spread(&branches, self.stop, deadline, |worker, (index, reply, _)| {
                let next = pos.after(candidates[*index].mv);
                let hashes: Vec<u64> = hashes.iter().copied().chain([next.hash()]).collect();
                promise(worker, &next, *reply, &hashes, nodes, whim, daring)
            });
        self.nodes += spent;
        let mut chances = vec![0.0; candidates.len()];
        for ((index, _, chance), promise) in branches.iter().zip(promises) {
            chances[*index] += chance * promise.unwrap_or(0.0);
        }

        let worth = |index: usize| match (candidates[index].score, top) {
            (ours @ Score::Cp(_), Score::Cp(_)) => {
                let later = richness(&after(pos, &candidates[index].pv, FORESEEN));
                let cost = cost(ours, top).max(0.0);
                chances[index] + RICHNESS * daring * later - WORTH * cost
            }
            _ => 0.0,
        };
        let normal = candidates.iter().position(|line| line.mv == best.mv).map_or(0.0, worth);
        let trap = (0..candidates.len()).max_by(|a, b| worth(*a).total_cmp(&worth(*b)))?;
        let mv = candidates[trap].mv;
        (mv != best.mv && worth(trap) > normal + LEAST_GAIN).then_some(mv)
    }

    /// A normal search that ends when this share of the whole is used up.
    fn until(&self, share: f64) -> Job {
        let part = |nodes: u64| ((nodes as f64 * share) as u64).saturating_sub(self.nodes).max(1);
        let mut job = Job { list: false, ..self.whole.clone() };
        job.nodes = job.nodes.map(part);
        job.soft_nodes = job.soft_nodes.map(part);
        job.budget.soft = None;
        job.budget.hard = self.plan.map(|plan| plan.mul_f64(share));
        job
    }

    fn search(&mut self, job: Job, show: Show) -> SearchResult {
        let daring = self.engine.opponent.daring();
        let Play { report, shown, .. } = self;
        let earlier = self.nodes;
        let mut forward = |info: &Info| {
            let line = match show {
                Show::Nothing => None,
                Show::Best => info.lines.first(),
                Show::Preferred(mv, sacrifice) => preferred(info.lines, mv, sacrifice, daring),
            };
            let new_lines = info.new_lines && line.is_some_and(|line| shown.first() != Some(line));
            if let Some(line) = line.filter(|_| new_lines) {
                *shown = vec![line.clone()];
            }
            let first = shown.first();
            report(&Info {
                depth: if line.is_some() { info.depth } else { first.map_or(0, |l| l.depth) },
                seldepth: first.map_or(info.seldepth, |line| line.seldepth),
                nodes: earlier + info.nodes,
                lines: shown,
                new_lines,
                ..*info
            });
        };
        let result = self.engine.run(self.pos, self.game_history, &job, self.stop, &mut forward);
        self.nodes += result.nodes;
        result
    }

    /// Reports the final decision.
    fn finish(&mut self, result: &SearchResult) {
        let new_lines = result.lines != self.shown;
        (self.report)(&Info {
            depth: result.depth,
            seldepth: result.lines.first().map_or(0, |line| line.seldepth),
            nodes: result.nodes,
            time: result.time,
            hash_permille: self.engine.hash_permille(),
            lines: &result.lines,
            sacrifice: result.sacrifice.as_ref(),
            new_lines,
        });
    }
}

/// The position after the first moves of a line.
fn after(pos: &Position, line: &[Move], plies: usize) -> Position {
    let mut now = *pos;
    for mv in line.iter().take(plies) {
        if !now.is_legal(*mv) {
            break;
        }
        now = now.after(*mv);
    }
    now
}

/// How much there is on the board to attack with and to sacrifice: 1 at the
/// beginning of a game, 0 without any pieces.
fn richness(pos: &Position) -> f64 {
    let share = |kind, value| f64::from(pos.kind(kind).count()) * value / 24.0;
    share(PieceType::Queen, 4.0)
        + share(PieceType::Rook, 2.0)
        + share(PieceType::Bishop, 1.0)
        + share(PieceType::Knight, 1.0)
}

/// The new line, unless it was interrupted before it got anywhere.
fn deeper(new: Option<Line>, old: Line) -> Line {
    match new {
        Some(new) if new.depth >= old.depth || new.depth >= 8 => new,
        _ => old,
    }
}

/// Which line of a search to pass on.
#[derive(Clone, Copy)]
enum Show {
    Nothing,
    Best,
    /// See [`preferred`].
    Preferred(Move, bool),
}

/// The line that begins with `mv`, a sacrifice or a preparation of one, if it is
/// good enough compared to the best line. Otherwise the best line.
fn preferred(lines: &[Line], mv: Move, sacrifice: bool, daring: f64) -> Option<&Line> {
    let best = lines.first()?;
    let good_enough = if sacrifice { is_sound } else { is_harmless };
    let line =
        lines.iter().find(|line| line.mv == mv && good_enough(line.score, best.score, daring));
    // Without the other line for comparison nothing is known yet.
    Some(line.filter(|_| lines.len() > 1).unwrap_or(best))
}

/// How likely is it that there will be a brilliant move after the `reply` in the
/// position `before`, and that something is really lost with it?
fn promise(
    worker: &mut Worker,
    before: &Position,
    reply: Move,
    game_history: &[u64],
    nodes: u64,
    whim: f64,
    daring: f64,
) -> f64 {
    let pos = before.after(reply);
    let (sacrifices, others) = divided(&pos, Some(before), &[]);
    if sacrifices.is_empty() || others.is_empty() {
        return 0.0;
    }
    let first_sight = worker.static_evaluation(&pos);
    let Some(other) = worker.search(&pos, game_history, nodes, 1, &others).into_iter().next()
    else {
        return 0.0;
    };
    let mut best = 0.0f64;
    for ours in worker.search(&pos, game_history, nodes, 2, &sacrifices) {
        if is_sound(ours.score, other.score, daring) {
            let outlook = outlook(worker, &pos, game_history, ours.mv, nodes / 8 + 1, whim);
            if is_worthy(&pos, ours.score, &other, first_sight, &outlook, daring) {
                best = best.max(outlook.lost);
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn richness_counts_the_pieces_that_are_left() {
        let start = Position::start();
        assert!((richness(&start) - 1.0).abs() < 1e-9);
        assert_eq!(
            richness(&Position::from_fen("k7/pppp4/8/8/8/8/PPPP4/K7 w - - 0 1").unwrap()),
            0.0
        );
        // After the exchange of queens there is less to play with.
        let pos = Position::from_fen("k2q4/8/8/8/8/8/8/K2Q4 w - - 0 1").unwrap();
        let line = [pos.parse_uci("d1d8").unwrap()];
        assert!(richness(&after(&pos, &line, 4)) < richness(&pos));
        // A line that does not fit ends where it stops making sense.
        assert_eq!(after(&pos, &[line[0], line[0]], 4), after(&pos, &line, 1));
    }
}
