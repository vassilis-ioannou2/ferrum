//! Looks for brilliant moves while a normal analysis is running.
//!
//! The analysis does not notice. One thread looks at the sacrifices again and again,
//! each time more thoroughly, and compares them with what the others have found.

use super::*;
use crate::engine::{Info, SearchResult};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

/// How many nodes the first look takes. Each one takes twice as many as the one
/// before, up to the last.
const FIRST_LOOK: u64 = 30_000;
const LAST_LOOK: u64 = 60_000_000;

/// What the opponent will probably do after a sacrifice, as far as it is known from
/// earlier looks. A recommendation that changes all the time is of no use.
#[derive(Default)]
struct Memory(HashMap<Move, (f64, f64)>);

impl Memory {
    /// The middle between what was thought before and the new `outlook`.
    fn settle(&mut self, mv: Move, outlook: Outlook) -> Outlook {
        let (lost, paid) = self.0.get(&mv).map_or((outlook.lost, outlook.paid), |(lost, paid)| {
            ((lost + outlook.lost) / 2.0, (paid + outlook.paid) / 2.0)
        });
        self.0.insert(mv, (lost, paid));
        Outlook { lost, paid, ..outlook }
    }
}

/// A line that begins with a brilliant move.
struct Found {
    line: Line,
    sacrifice: Sacrifice,
}

struct Companion<'a> {
    pos: &'a Position,
    game_history: &'a [u64],
    sacrifices: Vec<Move>,
    others: Vec<Move>,
    /// What the analysis has found so far, and what the companion has.
    lines: Mutex<Vec<Line>>,
    found: Mutex<Option<Found>>,
    /// How often it has looked from beginning to end.
    looks: AtomicU32,
}

impl Companion<'_> {
    /// Goes on until the analysis is over.
    fn work(&self, worker: &mut Worker, whim: f64) {
        let mut nodes = FIRST_LOOK;
        let mut memory = Memory::default();
        while !worker.is_stopped() {
            let lines = self.lines.lock().expect("nobody panics here").clone();
            if lines.is_empty() {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            let found = self.look(worker, &lines, nodes, whim, &mut memory);
            // What an interrupted search says is worth nothing.
            if !worker.is_stopped() {
                *self.found.lock().expect("nobody panics here") = found;
                self.looks.fetch_add(1, Relaxed);
                nodes = (2 * nodes).min(LAST_LOOK);
            }
        }
    }

    /// Looks for a brilliant move with this many nodes. `lines` are the best moves.
    fn look(
        &self,
        worker: &mut Worker,
        lines: &[Line],
        nodes: u64,
        whim: f64,
        memory: &mut Memory,
    ) -> Option<Found> {
        let (pos, hashes) = (self.pos, self.game_history);
        let part = |share: f64| (nodes as f64 * share) as u64 + 1;
        let foresight = part(0.02).min(MOST_NODES as u64);
        let first_sight = worker.static_evaluation(pos);
        let best = lines.first()?;

        // The best move may be one.
        if self.sacrifices.contains(&best.mv) {
            let outlook = outlook(worker, pos, hashes, best.mv, foresight, whim);
            let outlook = memory.settle(best.mv, outlook);
            if !outlook.bait.is_empty() {
                let other = worker.search(pos, hashes, part(0.3), 1, &self.others);
                if is_worthy(pos, best.score, other.first()?, first_sight, &outlook, 1.0) {
                    return Some(Found { line: best.clone(), sacrifice: outlook.into() });
                }
            }
        }

        let mut hopeful = self.sacrifices.clone();
        hopeful.retain(|mv| *mv != best.mv);
        let mut found = Vec::new();
        for (share, (most, doubt)) in [(0.3, AT_A_GLANCE), (0.4, CLOSER)] {
            if hopeful.is_empty() {
                return None;
            }
            found = worker.search(pos, hashes, part(share), hopeful.len().min(most), &hopeful);
            found.retain(|line| is_promising(line.score, best.score, doubt));
            hopeful = found.iter().map(|line| line.mv).collect();
        }
        let foresee =
            |mv: &Move| memory.settle(*mv, outlook(worker, pos, hashes, *mv, foresight, whim));
        let outlooks: Vec<Outlook> = hopeful.iter().map(foresee).collect();
        let mv = most_beautiful(&found, &outlooks, best.score)?;
        let outlook = outlooks.into_iter().zip(&hopeful).find(|(_, m)| **m == mv)?.0;

        let ours = worker.search(pos, hashes, part(0.3), 1, &[mv]).into_iter().next()?;
        let known = lines.iter().find(|line| line.mv == mv && line.depth > ours.depth);
        let ours = known.cloned().unwrap_or(ours);
        let sacrifice = Sacrifice::from(outlook.clone());
        let good = sacrifice.is_tempting()
            && ours.depth >= best.depth.min(8)
            && is_worthy(pos, ours.score, best, first_sight, &outlook, 1.0);
        good.then_some(Found { line: ours, sacrifice })
    }

    /// The lines of the analysis with the brilliant one at the top.
    fn arranged(&self, lines: &[Line]) -> (Vec<Line>, Option<Sacrifice>) {
        let found = self.found.lock().expect("nobody panics here");
        let (Some(found), Some(best)) = (found.as_ref(), lines.first()) else {
            return (lines.to_vec(), None);
        };
        let mv = found.line.mv;
        // The analysis has gone on in the meantime.
        if best.mv != mv && !is_sound(found.line.score, best.score, 1.0) {
            return (lines.to_vec(), None);
        }
        let known = lines.iter().find(|line| line.mv == mv && line.depth >= found.line.depth);
        let others = lines.iter().filter(|line| line.mv != mv);
        let all = std::iter::once(known.unwrap_or(&found.line)).chain(others);
        (all.take(lines.len()).cloned().collect(), Some(found.sacrifice.clone()))
    }
}

impl Engine {
    /// Like [`Engine::search`], but in the meantime one thread looks for brilliant
    /// moves. As long as there is one, it comes first, before the best moves. See
    /// [`Engine::search_for_brilliance`] for the arguments.
    pub fn analyse_for_brilliance(
        &mut self,
        pos: &Position,
        before: Option<&Position>,
        game_history: &[u64],
        limits: &Limits,
        stop: &AtomicBool,
        report: &mut dyn FnMut(&Info),
    ) -> SearchResult {
        let job = self.begin(limits);
        let (sacrifices, others) = divided(pos, before, &job.only);
        if sacrifices.is_empty() || others.is_empty() {
            return self.run(pos, game_history, &job, stop, report);
        }
        let whim = self.opponent.whim();
        let companion = Companion {
            pos,
            game_history,
            sacrifices,
            others,
            lines: Mutex::default(),
            found: Mutex::default(),
            looks: AtomicU32::new(0),
        };
        let mut shown = (Vec::new(), None);
        let mut forward = |info: &Info| {
            if info.new_lines {
                *companion.lines.lock().expect("nobody panics here") = info.lines.to_vec();
            }
            let now = companion.arranged(info.lines);
            let new_lines = now != shown;
            shown = now;
            report(&Info { lines: &shown.0, sacrifice: shown.1.as_ref(), new_lines, ..*info });
        };
        let work = |worker: &mut Worker| companion.work(worker, whim);
        let result = self.run_along(pos, game_history, &job, stop, &mut forward, Some(&work));

        // In simple positions the analysis may be over before the companion has got
        // anywhere.
        if companion.looks.load(Relaxed) == 0 {
            let look = |worker: &mut Worker, _: &()| {
                companion.look(worker, &result.lines, 2 * FIRST_LOOK, whim, &mut Memory::default())
            };
            let (mut found, _) = self.spread(&[()], stop, None, look);
            if !stop.load(Relaxed) {
                *companion.found.lock().expect("nobody panics here") =
                    found.pop().flatten().flatten();
            }
        }
        let (lines, sacrifice) = companion.arranged(&result.lines);
        let best = lines.first().map(|line| line.mv).or(result.best);
        let result = SearchResult { best, lines, sacrifice, ..result };
        if (&result.lines, &result.sacrifice) != (&shown.0, &shown.1) {
            report(&Info {
                depth: result.depth,
                seldepth: result.lines.first().map_or(0, |line| line.seldepth),
                nodes: result.nodes,
                time: result.time,
                hash_permille: self.hash_permille(),
                lines: &result.lines,
                sacrifice: result.sacrifice.as_ref(),
                new_lines: true,
            });
        }
        result
    }
}
