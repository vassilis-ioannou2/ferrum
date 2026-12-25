//! The game review: judges every move as soon as it is played.
//!
//! What a move was worth follows from the positions before and after it. A second,
//! small engine looks at each of them for a moment. Whatever the big one finds out
//! about the position on the board is used as well, and usually that is a lot more.

use crate::analysis::{Analyzer, Report, Status, Style};
use crate::board::Sign;
use crate::session::{Session, has_verdict};
use crate::settings::Resources;
use crate::theme;
use eframe::egui::{self, Color32};
use ferrum_core::{Color, Game, Move, NodeId, NodeKind, Outcome, Position, pgn};
use ferrum_engine::brilliant::{Sacrifice, is_sacrifice};
use ferrum_engine::{Limits, Score};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Enough to notice every real mistake, and still only a fraction of a second.
const NODES: u64 = 800_000;
/// Limits this on slow computers.
const LONGEST: Duration = Duration::from_secs(4);
/// How much more work goes into questions that do not come up often: whether a move
/// really was a mistake, and whether it is brilliant.
const CLOSER_LOOK: u64 = 5;
/// This should never get in the way of the big engine.
const RESOURCES: Resources = Resources { threads: 1, hash_mb: 16 };
/// While an engine keeps looking at a position, its opinion replaces the old one only if
/// so many times more work went into it. Otherwise the marks would keep changing.
const MUCH_MORE: u64 = 4;

/// What is known about a position.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Opinion {
    /// From White's point of view.
    pub score: Score,
    pub best: Move,
    /// How much work went into this.
    pub nodes: u64,
}

/// How good a move was.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Brilliant,
    Best,
    Good,
    Inaccuracy,
    Mistake,
    Blunder,
}

impl Verdict {
    /// For a move that has reduced the chances to win by this much. Chess.com
    /// draws the lines in the same places.
    fn of(lost: f32) -> Verdict {
        match lost {
            lost if lost < 0.05 => Verdict::Good,
            lost if lost < 0.10 => Verdict::Inaccuracy,
            lost if lost < 0.20 => Verdict::Mistake,
            _ => Verdict::Blunder,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Verdict::Brilliant => "Brilliant",
            Verdict::Best => "Best",
            Verdict::Good => "Good",
            Verdict::Inaccuracy => "Inaccuracy",
            Verdict::Mistake => "Mistake",
            Verdict::Blunder => "Blunder",
        }
    }

    /// What is written behind such a move. Nothing, if there is nothing to say.
    pub fn sign(self) -> &'static str {
        match self {
            Verdict::Brilliant => "!!",
            Verdict::Best | Verdict::Good => "",
            Verdict::Inaccuracy => "?!",
            Verdict::Mistake => "?",
            Verdict::Blunder => "??",
        }
    }

    /// Is this something that one should not overlook?
    pub fn stands_out(self) -> bool {
        !matches!(self, Verdict::Best | Verdict::Good)
    }

    /// What stands on the piece that made such a move.
    pub fn mark(self) -> Sign {
        match self {
            Verdict::Best => Sign::Star,
            Verdict::Good => Sign::Check,
            _ => Sign::Text(self.sign()),
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            Verdict::Brilliant => theme::BRILLIANT,
            Verdict::Best => theme::BEST_MOVE,
            Verdict::Good => theme::GOOD_MOVE,
            Verdict::Inaccuracy => theme::INACCURACY,
            Verdict::Mistake => theme::MISTAKE,
            Verdict::Blunder => theme::BLUNDER,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Judgement {
    pub verdict: Verdict,
    /// The best move, if it was not played.
    pub better: Option<Move>,
    /// The part of the chances to win that is gone, from 0 to 1.
    lost: f32,
}

/// Everything there is to show.
#[derive(Default)]
pub struct Summary {
    /// Judgements of all moves of the game, as far as they are known.
    pub judgements: HashMap<NodeId, Judgement>,
    /// The line on display from beginning to end, without passes, and White's chances to
    /// win from 0 to 1.
    pub line: Vec<(NodeId, Option<f32>)>,
    /// How close White and Black came to the best moves, in percent.
    pub accuracy: [Option<f32>; 2],
    /// How many positions of the line nobody has looked at yet.
    pub waiting: usize,
}

/// White's chances to win. Lichess has derived this curve from the games of many
/// people, so it says what a score means to them and not to an engine.
fn chances(score: Score) -> f32 {
    let centipawns = match score {
        Score::Cp(cp) => cp.clamp(-1000, 1000),
        Score::Mate(n) if n > 0 => 1000,
        Score::Mate(_) => -1000,
    };
    1.0 / (1.0 + (-0.003_682_08 * centipawns as f32).exp())
}

/// How close to the best one a move was, in percent. This and the way to sum up a
/// game are the ones of Lichess, so that the numbers can be compared.
fn accuracy(lost: f32) -> f32 {
    (103.1668 * (-4.354 * lost).exp() - 3.1669).clamp(0.0, 100.0)
}

/// Sums up the accuracy of several moves, each with a weight. The usual mean is hard
/// on mistakes in turbulent phases of the game, the harmonic one on single big ones.
/// The truth is in the middle.
fn summed_up(moves: &[(f32, f32)]) -> Option<f32> {
    let weights: f32 = moves.iter().map(|(_, weight)| weight).sum();
    let weighted = moves.iter().map(|(accuracy, weight)| accuracy * weight).sum::<f32>() / weights;
    let inverse: f32 = moves.iter().map(|(accuracy, _)| 1.0 / accuracy.max(1.0)).sum();
    (!moves.is_empty()).then(|| (weighted + moves.len() as f32 / inverse) / 2.0)
}

/// How much the chances vary, in percent.
fn turbulence(chances: &[f32]) -> f32 {
    let n = chances.len().max(1) as f32;
    let mean = chances.iter().sum::<f32>() / n;
    let variance = chances.iter().map(|c| (c - mean).powi(2)).sum::<f32>() / n;
    (100.0 * variance.sqrt()).clamp(0.5, 12.0)
}

/// What the small engine is working on.
enum Task {
    Position(u64),
    /// The same with a closer look.
    PositionAgain(u64),
    /// Whether a move is brilliant, and the position in which it was played.
    Move(u64, Move),
}

pub struct Reviewer {
    ctx: egui::Context,
    /// It is only started when it is needed.
    engine: Option<Analyzer>,
    task: Option<Task>,
    opinions: HashMap<u64, Opinion>,
    /// Positions that had a closer look.
    confirmed: HashSet<u64>,
    /// Positions the engine could not cope with.
    failed: HashSet<u64>,
    /// Which moves are sound sacrifices. The others that have been looked at are not.
    examined: HashMap<(u64, Move), Option<Sacrifice>>,
    /// Grows with everything that is learnt.
    learnt: u64,
    /// What to show, and what it is based on.
    summary: Summary,
    summarised: Option<(u64, u64)>,
}

impl Reviewer {
    /// `ctx` is woken up when there is news.
    pub fn new(ctx: egui::Context) -> Reviewer {
        Reviewer {
            ctx,
            engine: None,
            task: None,
            opinions: HashMap::new(),
            confirmed: HashSet::new(),
            failed: HashSet::new(),
            examined: HashMap::new(),
            learnt: 0,
            summary: Summary::default(),
            summarised: None,
        }
    }

    /// Does the next bit of work, in every frame while the review is switched on.
    /// `report` is what the big engine says. Returns the move that has just turned
    /// out to be brilliant.
    pub fn update(&mut self, session: &Session, report: Option<&Report>) -> Option<NodeId> {
        if let Some(report) = report.filter(|report| report.nodes >= NODES) {
            self.learn(report, MUCH_MORE);
        }
        self.take_in();
        // Everything else can wait, a new move cannot.
        if !matches!(self.task, Some(Task::Position(_))) && !session.is_editing() {
            self.start_next(session);
        }
        let based_on = (session.changes(), self.learnt);
        if self.summarised == Some(based_on) {
            return None;
        }
        self.summary = self.summarise(session);
        self.summarised = Some(based_on);
        self.find_brilliant(session)
    }

    /// Switched off, it does not cost anything. What it knows is kept.
    pub fn rest(&mut self) {
        self.engine = None;
        self.task = None;
        if self.summarised.take().is_some() {
            self.summary = Summary::default();
        }
    }

    /// What there is to show. Nothing, while the review is switched off.
    pub fn summary(&self) -> &Summary {
        &self.summary
    }

    /// Takes over what an engine found out, if at least `times` as much work went into it
    /// as into what is known.
    fn learn(&mut self, report: &Report, times: u64) {
        let Some(best) = report.strongest() else { return };
        let hash = report.pos.hash();
        if self.opinions.get(&hash).is_none_or(|known| report.nodes >= times * known.nodes) {
            let opinion = Opinion { score: best.score, best: best.mv, nodes: report.nodes };
            self.remember(hash, opinion);
        }
    }

    pub fn remember(&mut self, hash: u64, opinion: Opinion) {
        self.opinions.insert(hash, opinion);
        self.learnt += 1;
    }

    /// Takes in the results of the small engine.
    fn take_in(&mut self) {
        let Some(engine) = &mut self.engine else { return };
        engine.poll();
        if engine.is_running() {
            return;
        }
        let report = engine.report().cloned().filter(|_| engine.status() != Status::Failed);
        match (self.task.take(), report) {
            (Some(Task::Position(hash)), Some(report)) => {
                self.learn(&report, MUCH_MORE);
                if !self.opinions.contains_key(&hash) {
                    self.failed.insert(hash);
                }
            }
            (Some(Task::PositionAgain(hash)), report) => {
                // Whatever came out of it, there is no third time.
                self.confirmed.insert(hash);
                if let Some(report) = report {
                    self.learn(&report, 1);
                }
            }
            (Some(Task::Move(hash, mv)), Some(report)) => {
                self.examined.insert((hash, mv), report.sacrifice);
                self.learnt += 1;
            }
            (Some(Task::Position(hash) | Task::Move(hash, _)), None) => {
                self.failed.insert(hash);
            }
            (None, _) => {}
        }
    }

    /// Finds something to do: first the position on the board and the one before, then
    /// all others of the line. After that, it is about single moves: those that look
    /// like mistakes, and those that could be brilliant.
    fn start_next(&mut self, session: &Session) {
        let game = session.game();
        let here = session.current();
        let line = line(session);
        let nearest = [Some(here), game.parent(here)].into_iter().flatten();
        let unknown =
            nearest.chain(line.iter().rev().copied()).find(|id| self.is_unknown(game, *id));
        if let Some(id) = unknown
            && let Ok(pos) = game.position(id)
        {
            let history = game.repeatable_hashes(id);
            self.start(Task::Position(pos.hash()), pos, history, Style::Normal, 1);
            return;
        }
        if self.task.is_some() {
            return;
        }
        for id in std::iter::once(here).chain(line.into_iter().rev()) {
            if let Some(doubtful) = self.doubtful(game, id)
                && let Ok(pos) = game.position(doubtful)
            {
                let task = Task::PositionAgain(pos.hash());
                let history = game.repeatable_hashes(doubtful);
                self.start(task, pos, history, Style::Normal, CLOSER_LOOK);
                return;
            }
            if let Some((pos, mv, before)) = self.could_be_brilliant(game, id) {
                let history = game.parent(id).map_or(Vec::new(), |id| game.repeatable_hashes(id));
                let task = Task::Move(pos.hash(), mv);
                self.start(task, pos, history, Style::Verdict { mv, before }, CLOSER_LOOK);
                return;
            }
        }
    }

    /// Lets the engine work on something, `effort` times as thoroughly as usual, and
    /// nothing else.
    fn start(&mut self, task: Task, pos: Position, history: Vec<u64>, style: Style, effort: u64) {
        let engine = self.engine.get_or_insert_with(|| {
            let mut engine = Analyzer::new(self.ctx.clone());
            engine.configure(RESOURCES);
            engine
        });
        let longest = LONGEST * effort as u32;
        let limits =
            Limits { nodes: Some(effort * NODES), move_time: Some(longest), ..Limits::default() };
        engine.start(pos, history, style, limits);
        self.task = Some(task);
    }

    /// Does this position still have to be looked at?
    fn is_unknown(&self, game: &Game, id: NodeId) -> bool {
        game.node(id).hash().is_some_and(|hash| {
            !self.opinions.contains_key(&hash)
                && !self.failed.contains(&hash)
                && game.outcome(id).is_none()
        })
    }

    /// Nobody should be blamed for a mistake because the engine did not look closely
    /// enough. If this move seems to be one: the position before or after it, unless both
    /// had a closer look.
    fn doubtful(&self, game: &Game, id: NodeId) -> Option<NodeId> {
        use Verdict::{Blunder, Inaccuracy, Mistake};
        let verdict = self.judge(game, id)?.verdict;
        let superficial = |id: &NodeId| {
            self.opinion(game, *id).is_some_and(|known| known.nodes < CLOSER_LOOK * NODES)
                && game.node(*id).hash().is_some_and(|hash| !self.confirmed.contains(&hash))
        };
        let positions = game.parent(id).into_iter().chain([id]);
        positions
            .into_iter()
            .find(superficial)
            .filter(|_| matches!(verdict, Inaccuracy | Mistake | Blunder))
    }

    /// If this was a good move that gives something up, and nobody has judged it yet:
    /// the position it was played in, the move, and the position before that.
    fn could_be_brilliant(
        &mut self,
        game: &Game,
        id: NodeId,
    ) -> Option<(Position, Move, Option<Position>)> {
        let node = game.node(id);
        let (mv, parent) = (node.played()?, node.parent?);
        let hash = game.node(parent).hash()?;
        if self.failed.contains(&hash) || self.examined.contains_key(&(hash, mv)) {
            return None;
        }
        let judgement = self.judge(game, id)?;
        let pos = game.position(parent).ok()?;
        let earlier = game.node(parent).played().and(game.node(parent).parent);
        let before = earlier.and_then(|id| game.position(id).ok());
        let good = matches!(judgement.verdict, Verdict::Best | Verdict::Good);
        if good && is_sacrifice(&pos, mv, before.as_ref()) {
            return Some((pos, mv, before));
        }
        self.examined.insert((hash, mv), None);
        None
    }

    /// A move that is brilliant because of what it gives up, or because the reply took
    /// it, and that is not marked as such yet.
    fn find_brilliant(&self, session: &Session) -> Option<NodeId> {
        let game = session.game();
        let line = line(session);
        let is_brilliant = |index: &usize| {
            let node = game.node(line[*index]);
            let before = node.parent.and_then(|id| game.node(id).hash());
            let reply = line.get(index + 1).and_then(|id| game.node(*id).played());
            let sacrifice = before.zip(node.played()).and_then(|mv| self.examined.get(&mv));
            let sacrifice = sacrifice.and_then(Option::as_ref);
            !has_verdict(node) && sacrifice.is_some_and(|it| it.is_brilliant(reply))
        };
        (0..line.len()).find(is_brilliant).map(|index| line[index])
    }

    fn opinion(&self, game: &Game, id: NodeId) -> Option<&Opinion> {
        self.opinions.get(&game.node(id).hash()?)
    }

    /// White's chances to win in this position.
    fn chances(&self, game: &Game, id: NodeId) -> Option<f32> {
        match game.outcome(id) {
            Some(Outcome::Checkmate { winner: Color::White }) => Some(1.0),
            Some(Outcome::Checkmate { winner: Color::Black }) => Some(0.0),
            Some(_) => Some(0.5),
            None => self.opinion(game, id).map(|opinion| chances(opinion.score)),
        }
    }

    /// What the move that led to this position was worth.
    fn judge(&self, game: &Game, id: NodeId) -> Option<Judgement> {
        let node = game.node(id);
        let (mv, parent) = (node.played()?, node.parent?);
        let before = self.opinion(game, parent)?;
        let after = self.chances(game, id)?;
        let lost = match game.node(parent).setup.turn {
            Color::White => chances(before.score) - after,
            Color::Black => after - chances(before.score),
        };
        // Nothing can be better than checkmate.
        let mate = matches!(game.outcome(id), Some(Outcome::Checkmate { .. }));
        let better = (mv != before.best && !mate).then_some(before.best);
        let (verdict, lost) = if node.nags.contains(&pgn::BRILLIANT) {
            (Verdict::Brilliant, 0.0)
        } else if better.is_none() {
            (Verdict::Best, 0.0)
        } else {
            (Verdict::of(lost), lost.max(0.0))
        };
        Some(Judgement { verdict, better, lost })
    }

    fn summarise(&self, session: &Session) -> Summary {
        let game = session.game();
        let judged = |id: NodeId| Some((id, self.judge(game, id)?));
        let judgements: HashMap<_, _> = game.reachable().into_iter().filter_map(judged).collect();
        let line = line(session);
        let waiting = line.iter().filter(|id| self.is_unknown(game, **id)).count();
        let mut line: Vec<_> = line.into_iter().map(|id| (id, self.chances(game, id))).collect();

        // Each move counts according to how turbulent the game was around it.
        let window = (line.len() / 10).clamp(2, 8);
        let mut moves = [Vec::new(), Vec::new()];
        for (i, (id, _)) in line.iter().enumerate().skip(1) {
            if let Some(judgement) = judgements.get(id) {
                let end = (i + 1).max(window).min(line.len());
                let around: Vec<f32> =
                    line[end.saturating_sub(window)..end].iter().filter_map(|(_, c)| *c).collect();
                let turn = game.node(line[i - 1].0).setup.turn;
                moves[usize::from(turn == Color::Black)]
                    .push((accuracy(judgement.lost), turbulence(&around)));
            }
        }
        // Nobody wants to look at a pass, as nothing changes on the board.
        line.retain(|(id, _)| game.node(*id).kind != NodeKind::Null);
        Summary { judgements, line, accuracy: moves.map(|moves| summed_up(&moves)), waiting }
    }

    /// What is known about the positions of this game.
    pub fn opinions(&self, game: &Game) -> Vec<(u64, Opinion)> {
        let mut seen = HashSet::new();
        let hashes = game.reachable().into_iter().filter_map(|id| game.node(id).hash());
        hashes
            .filter(|hash| seen.insert(*hash))
            .filter_map(|hash| Some((hash, *self.opinions.get(&hash)?)))
            .collect()
    }

    /// Changes whenever there is something new to remember.
    pub fn learnt(&self) -> u64 {
        self.learnt
    }
}

/// All positions of the line that is being viewed, from the beginning to the end.
fn line(session: &Session) -> Vec<NodeId> {
    let game = session.game();
    game.path(game.line_end(session.current()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chances_follow_the_score() {
        assert_eq!(chances(Score::Cp(0)), 0.5);
        assert!((chances(Score::Cp(100)) - 0.591).abs() < 0.001);
        assert!((chances(Score::Cp(100)) + chances(Score::Cp(-100)) - 1.0).abs() < 1e-6);
        assert!(chances(Score::Mate(-2)) < 0.03 && chances(Score::Mate(5)) > 0.97);
        // Far ahead, a hundred centipawns more or less do not matter.
        assert_eq!(chances(Score::Cp(2000)), chances(Score::Cp(1500)));
    }

    #[test]
    fn verdicts_depend_on_what_was_lost() {
        let lost = |before, after| chances(Score::Cp(before)) - chances(Score::Cp(after));
        assert_eq!(Verdict::of(lost(20, 0)), Verdict::Good);
        assert_eq!(Verdict::of(lost(20, -60)), Verdict::Inaccuracy);
        assert_eq!(Verdict::of(lost(20, -150)), Verdict::Mistake);
        assert_eq!(Verdict::of(lost(20, -300)), Verdict::Blunder);
        assert_eq!(Verdict::of(lost(900, 700)), Verdict::Good);
        assert_eq!(Verdict::of(lost(-20, 10)), Verdict::Good, "a gain is no loss");
    }

    #[test]
    fn checkmate_is_always_the_best_move() {
        let fen = "7k/8/5KQ1/8/8/8/8/R7 w - - 0 1";
        for (san, other) in [("Qg7#", "Ra8#"), ("Ra8#", "Qg7#")] {
            let mut game = Game::new(ferrum_core::Setup::from_fen(fen).unwrap());
            let pos = game.position(Game::ROOT).unwrap();
            let played = game.add_move(Game::ROOT, pos.parse_san(san).unwrap()).unwrap();
            let best = pos.parse_san(other).unwrap();
            let mut reviewer = Reviewer::new(egui::Context::default());
            reviewer.remember(pos.hash(), Opinion { score: Score::Mate(1), best, nodes: 1 });
            let judgement = reviewer.judge(&game, played).unwrap();
            assert_eq!((judgement.verdict, judgement.better), (Verdict::Best, None), "{san}");
        }
    }

    /// A game in which 1... e5 looks like a blunder, because the engine has overlooked
    /// something after it.
    fn misjudged() -> (Reviewer, Session, NodeId) {
        let game = pgn::split("1. e4 e5 *")[0].parse().unwrap().game;
        let line = game.path(game.line_end(Game::ROOT));
        let mut reviewer = Reviewer::new(egui::Context::default());
        for (id, (score, best)) in line.iter().zip([(30, "e4"), (30, "c5"), (300, "Nf3")]) {
            let pos = game.position(*id).unwrap();
            let best = pos.parse_san(best).unwrap();
            let opinion = Opinion { score: Score::Cp(score), best, nodes: NODES };
            reviewer.remember(pos.hash(), opinion);
        }
        let mut session = Session::default();
        session.resume(game, line[2]);
        assert_eq!(reviewer.judge(session.game(), line[2]).unwrap().verdict, Verdict::Blunder);
        (reviewer, session, line[2])
    }

    #[test]
    fn what_looks_like_a_mistake_gets_a_closer_look() {
        let (mut reviewer, session, e5) = misjudged();
        reviewer.update(&session, None);
        while reviewer.task.is_some() {
            std::thread::sleep(Duration::from_millis(10));
            reviewer.update(&session, None);
        }
        let verdict = reviewer.judge(session.game(), e5).unwrap().verdict;
        assert!(matches!(verdict, Verdict::Best | Verdict::Good), "{verdict:?}");
        assert!(!reviewer.confirmed.is_empty());
    }

    #[test]
    fn a_new_move_does_not_wait_for_a_closer_look() {
        let (mut reviewer, mut session, _) = misjudged();
        reviewer.update(&session, None);
        assert!(matches!(reviewer.task, Some(Task::PositionAgain(_))));
        let mv = session.position().unwrap().parse_san("Nf3").unwrap();
        assert!(session.play(mv));
        reviewer.update(&session, None);
        assert!(matches!(reviewer.task, Some(Task::Position(_))));
    }

    #[test]
    fn a_pass_is_not_a_step_of_the_graph() {
        let game = pgn::split("1. e4 -- 2. d4 e5 *")[0].parse().unwrap().game;
        let mut session = Session::default();
        session.resume(game.clone(), game.line_end(Game::ROOT));
        let summary = Reviewer::new(egui::Context::default()).summarise(&session);
        let moves = summary.line.iter().map(|(id, _)| game.node(*id).san.as_str());
        assert_eq!(moves.collect::<Vec<_>>(), ["", "e4", "d4", "e5"]);
        assert_eq!(summary.waiting, 5, "but the position after it has to be looked at");
    }

    #[test]
    fn accuracy_sums_up_a_game() {
        assert!((accuracy(0.0) - 100.0).abs() < 0.01);
        assert!((60.0..70.0).contains(&accuracy(0.10)));
        assert_eq!(accuracy(1.0), 0.0);
        assert_eq!(summed_up(&[]), None);
        let game = |moves: &[f32]| {
            let moves: Vec<_> = moves.iter().map(|lost| (accuracy(*lost), 1.0)).collect();
            summed_up(&moves).unwrap()
        };
        assert!((game(&[0.0; 30]) - 100.0).abs() < 0.01);
        let one_blunder = game(&[&[0.0; 29][..], &[0.4]].concat());
        assert!((80.0..98.0).contains(&one_blunder), "{one_blunder}");
        assert!(game(&[0.05; 30]) < one_blunder);
    }
}
