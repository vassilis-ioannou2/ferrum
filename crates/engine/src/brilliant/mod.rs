//! Brilliant moves.
//!
//! What people call brilliant is a sound sacrifice: a move that really loses
//! something and is nevertheless about as good as any other. The opponent takes a
//! piece, or a rook for a lesser piece, and it does not come back with the next
//! moves, perhaps never. What it was good for only shows later: in a mate, in
//! something better that is won, or in an attack. Whoever gives a knight to take
//! the queen with the next move has not sacrificed anything, and neither has
//! somebody who offers a piece that nobody would take.
//!
//! This part recognises such moves. [`play`] plays for them when there is one move
//! to find, and [`companion`] looks for them while a normal analysis is running.

mod companion;
mod play;

use crate::engine::{Engine, Job, Limits, Line, Worker};
use crate::movepick::SEE_VALUES;
use crate::score::Score;
use ferrum_core::{Bitboard, Color, Move, MoveList, Outcome, PieceType, Position};
use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

// ----- what a sacrifice is -------------------------------------------------

/// A move has to give up at least this much to be a sacrifice, in the units of
/// [`SEE_VALUES`]. A piece for two pawns is one, and so is a rook for a bishop.
const SACRIFICE: i32 = 120;

/// So much of it must still be missing after we have taken back what we can at
/// once. A rook for a knight and a pawn is a sacrifice, too.
const STILL_MISSING: i32 = 80;

fn value(kind: PieceType) -> i32 {
    SEE_VALUES[kind.idx()]
}

/// Can the side to move win at least this much with a simple capture?
fn wins(pos: &Position, least: i32) -> bool {
    let mut captures = MoveList::new();
    pos.generate_noisy(&mut captures);
    captures.iter().any(|mv| pos.see_ge(*mv, least, &SEE_VALUES))
}

/// Pieces of the side to move that the opponent has just left alone in the
/// position `before`. To leave them there is no new sacrifice.
pub fn declined(before: &Position, now: &Position) -> Bitboard {
    let mut captures = MoveList::new();
    before.generate_noisy(&mut captures);
    let mut offered = Bitboard::EMPTY;
    for mv in captures.iter() {
        let piece = before.piece_at(mv.to()).is_some_and(|p| p.kind() != PieceType::Pawn);
        if piece && before.see_ge(*mv, SACRIFICE, &SEE_VALUES) {
            offered = offered.with(mv.to());
        }
    }
    offered & now.color(now.turn())
}

/// Recognises the sacrifices among the moves in a position.
pub struct Detector<'a> {
    pos: &'a Position,
    /// Pieces that the opponent could have taken before but did not. They do
    /// not count as long as they stay there.
    declined: Bitboard,
    /// Our other pieces that are attacked.
    attacked: Bitboard,
    /// Whether there is a move that does not give up anything.
    avoidable: Option<bool>,
}

impl<'a> Detector<'a> {
    /// See [`declined`] for the second argument.
    pub fn new(pos: &'a Position, declined: Bitboard) -> Detector<'a> {
        let trifles = pos.kind(PieceType::Pawn) | pos.kind(PieceType::King);
        let attacked = pos.color(pos.turn()) & pos.threats() & !trifles & !declined;
        Detector { pos, declined, attacked, avoidable: None }
    }

    /// Is `mv` a sacrifice, sound or not?
    pub fn is_sacrifice(&mut self, mv: Move) -> bool {
        // If something is lost whatever we do, that is bad luck.
        self.avoidable != Some(false) && self.gives_up(mv) && {
            let safe = |mv: &Move| !self.gives_up(*mv);
            let avoidable =
                self.avoidable.unwrap_or_else(|| self.pos.legal_moves().iter().any(safe));
            self.avoidable = Some(avoidable);
            avoidable
        }
    }

    /// Does `mv` let the opponent win a piece without winning something in return
    /// with the next move?
    fn gives_up(&self, mv: Move) -> bool {
        let (pos, from, to) = (self.pos, mv.from(), mv.to());
        // Most moves do not leave anything to be taken. A piece that opens the
        // way for an attack by leaving was attacked itself.
        let threats = pos.threats();
        if !(threats.has(from)
            || threats.has(to)
            || self.attacked.without(from).any()
            || mv.is_en_passant())
        {
            return false;
        }

        let captured = pos.piece_at(to).map_or(0, |victim| value(victim.kind()));
        let promoted = mv.promoted().map_or(0, |kind| value(kind) - value(PieceType::Pawn));
        let won = captured + promoted;
        let next = pos.after(mv);
        let mut replies = MoveList::new();
        next.generate_noisy(&mut replies);
        replies.iter().any(|reply| {
            let square = reply.to();
            if reply.is_promotion() || (self.declined.has(square) && square != to) {
                return false;
            }
            let Some(victim) = next.piece_at(square).map(|piece| piece.kind()) else {
                return false;
            };
            let lost = value(victim) - won;
            victim != PieceType::Pawn
                && lost >= SACRIFICE
                && next.see_ge(*reply, won + SACRIFICE, &SEE_VALUES)
                // If as much or more comes back at once, it was only an exchange, or
                // a bait.
                && !wins(&next.after(*reply), lost - STILL_MISSING + 1)
        })
    }
}

/// Is `mv` a sacrifice, sound or not? `before` is the position before the
/// opponent's last move, if there was one.
pub fn is_sacrifice(pos: &Position, mv: Move, before: Option<&Position>) -> bool {
    let declined = before.map_or(Bitboard::EMPTY, |before| declined(before, pos));
    Detector::new(pos, declined).is_sacrifice(mv)
}

// ----- whether it really loses something -----------------------------------

/// So many half-moves show whether something is really lost: the sacrifice, the
/// reply that takes it, and two more moves of both sides.
const PLAYED_OUT: usize = 6;

/// Whoever wins this much more than was given up may do so a little earlier.
const MUCH_MORE: i32 = 150;

/// What is on the board, from the point of view of one side.
fn balance(pos: &Position, us: Color) -> i32 {
    let count = |color, kind| pos.pieces(color, kind).count() as i32;
    let kinds = PieceType::ALL.into_iter();
    kinds.map(|kind| value(kind) * (count(us, kind) - count(!us, kind))).sum()
}

/// Does the sacrifice at the beginning of this line really lose something? The
/// opponent has to take it, and it must not come back with the next two moves,
/// unless the second one wins a lot more. `None` if the line is too short to tell.
fn really_loses(pos: &Position, line: &[Move]) -> Option<bool> {
    let us = pos.turn();
    let before = balance(pos, us);
    let mut now = *pos;
    for ply in 0..PLAYED_OUT {
        let Some(mv) = line.get(ply).filter(|mv| now.is_legal(**mv)) else {
            let mate = now.outcome() == Some(Outcome::Checkmate { winner: us });
            return mate.then_some(ply > 1);
        };
        now = now.after(*mv);
        let missing = before - balance(&now, us);
        let lost = match ply {
            1 => missing >= SACRIFICE,
            // If we have it back at once and only then lose something again, that is
            // a long exchange.
            2 | 3 => missing >= STILL_MISSING,
            5 => missing >= STILL_MISSING || missing <= -MUCH_MORE,
            _ => true,
        };
        if !lost {
            return Some(false);
        }
    }
    Some(true)
}

/// Does this line end in mate, or win back later what it gives up at first?
fn pays_off(pos: &Position, line: &[Move]) -> bool {
    let us = pos.turn();
    let before = balance(pos, us);
    let mut now = *pos;
    for (ply, mv) in line.iter().enumerate() {
        if !now.is_legal(*mv) {
            return false;
        }
        now = now.after(*mv);
        if ply + 1 >= PLAYED_OUT && ply % 2 == 1 && balance(&now, us) >= before {
            return true;
        }
    }
    now.outcome() == Some(Outcome::Checkmate { winner: us })
}

/// Continues a line with small searches until it is long enough for
/// [`really_loses`].
fn play_out(
    worker: &mut Worker,
    pos: &Position,
    game_history: &[u64],
    line: &[Move],
    nodes: u64,
) -> Vec<Move> {
    let mut hashes = game_history.to_vec();
    let mut now = *pos;
    let mut moves = Vec::new();
    let mut expected: VecDeque<Move> = line.iter().copied().collect();
    while moves.len() < PLAYED_OUT {
        let next = expected.pop_front().filter(|mv| now.is_legal(*mv)).or_else(|| {
            let found = worker.search(&now, &hashes, nodes, 1, &[]).into_iter().next()?;
            expected = found.pv.into();
            expected.pop_front()
        });
        // The game may be over.
        let Some(mv) = next else { break };
        hashes.push(now.hash());
        now = now.after(mv);
        moves.push(mv);
    }
    moves.extend(expected);
    moves
}

/// What the opponent will probably do after a sacrifice.
#[derive(Clone, Default)]
struct Outlook {
    /// The replies that take what is offered, and after which it is really lost.
    bait: Vec<Move>,
    /// How likely the opponent is to choose one of them.
    lost: f64,
    /// The same for those after which one can also see what it was good for.
    paid: f64,
}

/// Looks ahead after the sacrifice `mv`. `whim` says how carelessly the opponent
/// chooses, see [`Opponent::whim`].
fn outlook(
    worker: &mut Worker,
    pos: &Position,
    game_history: &[u64],
    mv: Move,
    nodes: u64,
    whim: f64,
) -> Outlook {
    let us = pos.turn();
    let before = balance(pos, us);
    let next = pos.after(mv);
    let hashes: Vec<u64> = game_history.iter().copied().chain([pos.hash()]).collect();
    let mut replies = likely_replies(worker, &next, &hashes, nodes, whim);
    // Nobody has to see that it is better not to take it.
    let unlikely = next.legal_moves();
    let unlikely = unlikely.iter().filter(|mv| replies.iter().all(|(reply, _)| reply != *mv));
    let unlikely: Vec<Move> = unlikely.copied().collect();
    replies.extend(unlikely.into_iter().map(|mv| (mv, 0.0)));
    let mut outlook = Outlook::default();
    for (reply, chance) in replies {
        if before - balance(&next.after(reply), us) >= SACRIFICE {
            let line = play_out(worker, pos, game_history, &[mv, reply], nodes);
            if really_loses(pos, &line) == Some(true) {
                outlook.bait.push(reply);
                outlook.lost += chance;
                outlook.paid += if pays_off(pos, &line) { chance } else { 0.0 };
            }
        }
    }
    outlook
}

// ----- when a move is good enough ------------------------------------------

/// Something that depends on how much the position is worth: a value for an equal
/// one, another one for being so many centipawns ahead, and in between in between.
struct Scale {
    level: f64,
    ahead: f64,
    centipawns: i32,
}

impl Scale {
    fn at(&self, value: i32) -> f64 {
        let share = f64::from(value.clamp(0, self.centipawns)) / f64::from(self.centipawns);
        self.level + share * (self.ahead - self.level)
    }
}

/// How many points a sacrifice may cost compared to the best move, how many
/// centipawns, and what the position has to be worth afterwards.
const PRICE: Scale = Scale { level: 0.04, ahead: 0.055, centipawns: 200 };
const PRICE_CENTIPAWNS: i32 = 130;
const LEAST_VALUE: i32 = -40;

/// A sacrifice should bring at least about as much as the position promised at
/// first sight. If it does not, the piece was probably lost anyway, and giving it
/// away only limits the damage.
const MOST_DAMAGE: f64 = 0.12;
/// If something is lost with every other move, it has to be so much better.
const TURNS_THE_GAME: f64 = 0.25;

/// Whoever is this far ahead wins anyway. Then a sacrifice has to be better than
/// everything else, or good for something that one can see: a mate, or what is won
/// later.
const WON: i32 = 700;
/// And it must not put the win at risk.
const STILL_WON: i32 = 600;
/// How many moves longer than necessary a mate may take.
const DETOUR: i32 = 2;

/// How likely it has to be that a sacrifice is taken and something is really lost, to
/// be worth a price.
const LIKELY: f64 = 0.2;
/// The same for an analysis, which leaves it to others to prepare something. In percent.
const TEMPTING: u8 = 40;
/// From here on it is called brilliant right away. Otherwise only if it is taken.
const NEARLY_CERTAIN: u8 = 60;
/// How much more likely a sacrifice has to become for each point given away.
const WORTH: f64 = 4.0;

/// More nodes for a single small search would not help.
const MOST_NODES: f64 = 12_000.0;

/// How many points it costs to have the value `ours` instead of `best`.
fn cost(ours: Score, best: Score) -> f64 {
    best.expected_points() - ours.expected_points()
}

/// Is a sacrifice with the value `ours` good enough, if there is something else
/// with the value `best`? `daring` says which part of the usual price it may cost.
fn is_sound(ours: Score, best: Score, daring: f64) -> bool {
    match (ours, best) {
        // Whoever can mate at once should do so.
        (Score::Mate(n), Score::Mate(best)) if best > 0 => {
            n > 0 && n <= if best > 2 { best + DETOUR } else { best }
        }
        (Score::Mate(n), _) => n > 0,
        (Score::Cp(_), Score::Mate(best)) => best < 0,
        (Score::Cp(a), Score::Cp(b)) => {
            // Far ahead, centipawns mean less and less.
            let most = if a >= STILL_WON { PRICE_CENTIPAWNS.max(b / 4) } else { PRICE_CENTIPAWNS };
            let within = f64::from(b - a) <= f64::from(most) * daring;
            a >= LEAST_VALUE && within && cost(ours, best) <= PRICE.at(a) * daring
        }
    }
}

/// Is a sacrifice with the value `ours` good enough to be a brilliant move, if the
/// best of the other moves is `other` and the position looks like `first_sight`?
fn is_worthy(
    pos: &Position,
    ours: Score,
    other: &Line,
    first_sight: i32,
    outlook: &Outlook,
    daring: f64,
) -> bool {
    if outlook.bait.is_empty() || !is_sound(ours, other.score, daring) {
        return false;
    }
    let Score::Cp(value) = ours else { return true };
    let damage = cost(ours, Score::Cp(first_sight));
    let better = cost(other.score, ours) >= TURNS_THE_GAME;
    if damage > MOST_DAMAGE || damage > 0.0 && !better && is_lost_anyway(pos, &other.pv) {
        return false;
    }
    match other.score {
        Score::Cp(best) if best >= WON => {
            value >= STILL_WON && (value >= best || outlook.paid >= LIKELY)
        }
        _ => true,
    }
}

/// How many sacrifices to look at, and how much more than allowed they may seem to
/// cost to be worth going on, at a glance and after a closer look.
const AT_A_GLANCE: (usize, f64) = (6, 0.3);
const CLOSER: (usize, f64) = (3, 0.02);

/// Could this still turn out to be good enough?
fn is_promising(ours: Score, best: Score, doubt: f64) -> bool {
    cost(ours, best) <= PRICE.ahead + doubt
}

/// Of these sacrifices, finds the one that is most worth playing: the one that is taken
/// most likely, if it does not cost too much.
fn most_beautiful(lines: &[Line], outlooks: &[Outlook], best: Score) -> Option<Move> {
    let worth = |(line, outlook): &(&Line, &Outlook)| {
        outlook.lost - WORTH * cost(line.score, best).max(0.0)
    };
    let likely = lines.iter().zip(outlooks).filter(|(_, outlook)| outlook.lost >= LIKELY);
    likely.max_by(|a, b| worth(a).total_cmp(&worth(b))).map(|(line, _)| line.mv)
}

/// A sound sacrifice. Whether it is a brilliant move is up to the opponent, too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sacrifice {
    /// The replies that take what is offered, and after which it is really lost.
    pub bait: Vec<Move>,
    /// How likely the opponent is to choose one of them, in percent.
    pub chance: u8,
}

impl Sacrifice {
    /// Will the opponent probably take it? Then it is worth recommending.
    pub fn is_tempting(&self) -> bool {
        self.chance >= TEMPTING
    }

    /// Is it a brilliant move? That is certain if the `reply` takes what is offered,
    /// and as good as certain if the opponent has hardly any other choice.
    pub fn is_brilliant(&self, reply: Option<Move>) -> bool {
        self.chance >= NEARLY_CERTAIN || reply.is_some_and(|reply| self.bait.contains(&reply))
    }
}

impl From<Outlook> for Sacrifice {
    fn from(outlook: Outlook) -> Sacrifice {
        Sacrifice { chance: (100.0 * outlook.lost).round() as u8, bait: outlook.bait }
    }
}

/// Does this line, in which nothing is sacrificed, lose as much?
fn is_lost_anyway(pos: &Position, line: &[Move]) -> bool {
    let us = pos.turn();
    let before = balance(pos, us);
    let mut now = *pos;
    let mut lost = false;
    for (ply, mv) in line.iter().take(8).enumerate() {
        if !now.is_legal(*mv) {
            break;
        }
        now = now.after(*mv);
        if ply % 2 == 1 {
            // What is taken back with the next move was only exchanged.
            let still = before - balance(&now, us) >= SACRIFICE;
            if lost && still {
                return true;
            }
            lost = still;
        }
    }
    false
}

// ----- the opponent --------------------------------------------------------

/// What the engine has learnt about its opponent.
#[derive(Clone, Copy)]
pub(crate) struct Opponent {
    /// The position we left behind last time, and what it was worth to us.
    left: Option<(u64, i32)>,
    /// How many centipawns the opponent loses with a move on average, and how many
    /// moves this is based on.
    loss: f64,
    moves: f64,
}

impl Default for Opponent {
    /// Somebody who plays in a club, until we know better.
    fn default() -> Opponent {
        Opponent { left: None, loss: 40.0, moves: 3.0 }
    }
}

impl Opponent {
    /// The opponent has moved in the position `before`, which is now worth `value`
    /// to us.
    fn observe(&mut self, before: &Position, value: Score) {
        let (Some((hash, earlier)), Score::Cp(value)) = (self.left.take(), value) else { return };
        // In a decided position nobody cares much about centipawns.
        if hash == before.hash() && earlier.abs() < 500 {
            let loss = f64::from((value - earlier).clamp(0, 250));
            // Older moves count less and less.
            let moves = self.moves.min(20.0);
            self.loss = (self.loss * moves + loss) / (moves + 1.0);
            self.moves = moves + 1.0;
        }
    }

    /// We leave the position after our move behind.
    fn leave(&mut self, next: &Position, value: Score) {
        self.left = match value {
            Score::Cp(value) => Some((next.hash(), value)),
            Score::Mate(_) => None,
        };
    }

    /// How carelessly the opponent chooses, as the difference in centipawns that
    /// makes a move about a third as likely as a better one.
    fn whim(&self) -> f64 {
        (self.loss * 1.6).clamp(10.0, 110.0)
    }

    /// Which part of the usual price a sacrifice may cost. Whoever hardly makes any
    /// mistakes would just refute it and win the game.
    fn daring(&self) -> f64 {
        (self.whim() / CARELESS).min(1.0)
    }
}

/// Somebody who chooses at least this carelessly is worth all the time for traps, and
/// the full price.
const CARELESS: f64 = 50.0;

/// How many replies to look at. The others are not likely.
const REPLIES: usize = 5;

/// The best replies in `pos` and how likely a human is to choose them.
fn likely_replies(
    worker: &mut Worker,
    pos: &Position,
    game_history: &[u64],
    nodes: u64,
    whim: f64,
) -> Vec<(Move, f64)> {
    let lines = worker.search(pos, game_history, nodes, REPLIES, &[]);
    let value = |line: &Line| match line.score {
        Score::Cp(value) => f64::from(value),
        Score::Mate(n) => f64::from(n.signum() * 3000),
    };
    let best = lines.first().map_or(0.0, value);
    let weight = |line: &Line| ((value(line) - best) / whim).exp();
    let sum: f64 = lines.iter().map(weight).sum();
    lines.iter().map(|line| (line.mv, weight(line) / sum)).collect()
}

// ----- judging a move --------------------------------------------------------

/// Divides the moves of a position into sacrifices and others. `before` is the
/// position before the opponent's last move, if there was one.
fn divided(pos: &Position, before: Option<&Position>, only: &[Move]) -> (Vec<Move>, Vec<Move>) {
    let declined = before.map_or(Bitboard::EMPTY, |before| declined(before, pos));
    let mut detector = Detector::new(pos, declined);
    let moves = pos.legal_moves();
    let moves = moves.iter().filter(|mv| only.is_empty() || only.contains(mv));
    moves.partition(|mv| detector.is_sacrifice(**mv))
}

impl Engine {
    /// Judges a move that has been played: is it a sound sacrifice, and what is the
    /// bait? Takes two searches that share the limits. `pos` is the position in which
    /// it was played, see [`Engine::search_for_brilliance`] for the rest.
    pub fn judge_sacrifice(
        &mut self,
        pos: &Position,
        before: Option<&Position>,
        mv: Move,
        game_history: &[u64],
        limits: &Limits,
        stop: &AtomicBool,
    ) -> Option<Sacrifice> {
        let (sacrifices, others) = divided(pos, before, &[]);
        if !sacrifices.contains(&mv) {
            return None;
        }
        let whole = self.begin(limits);
        let mut best = |only: Vec<Move>, until: f64| {
            let mut job = Job { only, multipv: 1, ..whole.clone() };
            job.nodes = job.nodes.map(|nodes| nodes / 2);
            job.budget.soft = None;
            job.budget.hard = job.budget.hard.map(|time| time.mul_f64(until));
            let result = self.run(pos, game_history, &job, stop, &mut |_| {});
            result.lines.into_iter().next().filter(|line| line.depth > 0)
        };
        let (other, ours) = (best(others, 0.5), best(vec![mv], 1.0));
        let (ours, other) = ours.zip(other)?;
        let first_sight = self.static_evaluation(pos);
        let (mut outlooks, _) =
            self.outlooks(pos, game_history, &[mv], MOST_NODES as u64, stop, None);
        let outlook = outlooks.pop()?;
        is_worthy(pos, ours.score, &other, first_sight, &outlook, 1.0).then(|| outlook.into())
    }

    /// What will probably happen after each of these sacrifices, and how many nodes it
    /// took to find out.
    fn outlooks(
        &mut self,
        pos: &Position,
        game_history: &[u64],
        sacrifices: &[Move],
        nodes: u64,
        stop: &AtomicBool,
        deadline: Option<Instant>,
    ) -> (Vec<Outlook>, u64) {
        let whim = self.opponent.whim();
        let (outlooks, spent) = self.spread(sacrifices, stop, deadline, |worker, mv| {
            outlook(worker, pos, game_history, *mv, nodes, whim)
        });
        (outlooks.into_iter().map(Option::unwrap_or_default).collect(), spent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sacrifices among all legal moves.
    fn sacrifices(fen: &str) -> Vec<String> {
        let pos = Position::from_fen(fen).unwrap();
        let moves = pos.legal_moves();
        let found = moves.iter().filter(|mv| is_sacrifice(&pos, **mv, None));
        found.map(|mv| pos.san(*mv)).collect()
    }

    fn is(fen: &str, san: &str) -> bool {
        sacrifices(fen).iter().any(|s| s == san)
    }

    #[test]
    fn famous_sacrifices_are_recognised() {
        for (fen, san) in [
            // Greek gift.
            ("r1bq1rk1/pppn1ppp/4p3/3pP3/1b1P4/2NB1N2/PPP2PPP/R1BQK2R w KQ - 0 8", "Bxh7+"),
            // Kasparov - Topalov, Wijk aan Zee 1999.
            ("b2r3r/k4p1p/p2q1np1/NppP4/3p1Q2/P4PPB/1PP4P/1K1RR3 w - - 1 24", "Rxd4"),
            // Morphy - Duke Karl and Count Isouard, 1858: the last two moves.
            ("4kb1r/p2n1ppp/4q3/4p1B1/4P3/1Q6/PPP2PPP/2KR4 w k - 1 16", "Qb8+"),
            // Byrne - Fischer, 1956.
            ("r3r1k1/pp3pbp/1qp3p1/2B5/2BP2b1/Q1n2N2/P4PPP/3R1K1R b - - 3 17", "Be6"),
            // Legal's mate: the queen is left behind.
            ("r2qkbnr/ppp2p1p/2np2p1/4p3/2B1P1b1/2N2N2/PPPP1PPP/R1BQK2R w KQkq - 0 5", "Nxe5"),
            // Marshall's queen to g3, 1912.
            ("5rk1/pp4pp/4p3/2R3Q1/3n4/2q4r/P1P2PPP/5RK1 b - - 1 23", "Qg3"),
            // A rook for a knight.
            ("2r2rk1/pp2ppbp/3p1np1/q7/3BP3/2N2P2/PPPQ2PP/2KR3R b - - 0 12", "Rxc3"),
        ] {
            assert!(is(fen, san), "{san} in {fen}: {:?}", sacrifices(fen));
        }
    }

    #[test]
    fn exchanges_and_threats_are_not_sacrifices() {
        for (fen, san) in [
            // Bishop takes knight, pawn takes bishop.
            ("r1bqkbnr/1ppp1ppp/p1n5/1B2p3/4P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 0 4", "Bxc6"),
            // Queens are exchanged.
            ("rnbqkbnr/ppp2ppp/8/3pp3/3PP3/8/PPP2PPP/RNBQKBNR w KQkq - 0 3", "dxe5"),
            ("rnb1kbnr/ppp2ppp/8/3q4/3Q4/8/PPP2PPP/RNB1KBNR w KQkq - 0 5", "Qxd5"),
            // If Black takes the knight, White takes the bishop.
            ("r3kbnr/ppp2ppp/3p4/4N3/4P1b1/8/PPPP1PPP/RNB1KB1R w KQkq - 0 5", "h3"),
            // The bishop is only bait: if the king takes it, the queen is lost.
            ("rnbq2k1/ppp2ppp/8/8/8/3B4/PPP2PPP/R2QK2R w KQ - 0 8", "Bxh7+"),
            // The rook lures the king away, and the pawn becomes a queen.
            ("8/5Pk1/8/8/8/8/8/K6R w - - 0 1", "Rh7+"),
            // A pawn is not much of a sacrifice.
            ("rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2", "f4"),
        ] {
            assert!(!is(fen, san), "{san} in {fen}");
        }
        // Without the pawn, the rook is simply gone.
        assert!(is("8/6k1/8/8/8/8/8/K6R w - - 0 1", "Rh7+"));
    }

    #[test]
    fn what_is_lost_anyway_is_no_sacrifice() {
        // A pawn attacks the knight and the rook.
        let fork = "5rk1/5ppp/8/2p5/3p4/2N1R3/8/K7 w - - 0 1";
        assert_eq!(sacrifices(fork), Vec::<String>::new());
        // With only one of them there it is up to White.
        let attack = "5rk1/5ppp/8/2p5/3p4/2N5/8/K7 w - - 0 1";
        assert!(sacrifices(attack).contains(&"Ka2".to_string()));
        assert!(!sacrifices(attack).contains(&"Ne4".to_string()));
    }

    /// The moves in a line, from a position.
    fn moves(pos: &Position, line: &str) -> Vec<Move> {
        let mut now = *pos;
        let next = |text: &str| {
            let mv = now.parse_uci(text).unwrap_or_else(|| panic!("{text} in {}", now.fen()));
            now = now.after(mv);
            mv
        };
        line.split_whitespace().map(next).collect()
    }

    #[test]
    fn a_trapped_piece_is_not_worth_much() {
        let pos = Position::from_fen("N1k5/p7/1p6/8/8/8/5PPP/6K1 w - - 0 1").unwrap();
        let lost_after = |line: &str| is_lost_anyway(&pos, &moves(&pos, line));
        // The king comes and takes the knight.
        assert!(lost_after("h2h4 c8b7 h4h5 b7a8 h5h6 a8b7"));
        // It gets a pawn for it, but only later.
        assert!(lost_after("h2h4 c8b7 a8b6 a7b6 h4h5 b6b5"));
        // It gets away.
        assert!(!lost_after("h2h4 c8d7 h4h5 d7e7"));
        assert!(!lost_after("h2h4"));
        // An exchange is no loss.
        let pos = Position::from_fen("6k1/5ppp/8/8/4b3/3N4/2P2PPP/6K1 w - - 0 1").unwrap();
        let line = "h2h3 e4d3 c2d3 g8f8 g2g3 f8e7";
        assert!(!is_lost_anyway(&pos, &moves(&pos, line)));
    }

    #[test]
    fn a_real_sacrifice_loses_something_for_a_while() {
        let real = |fen: &str, line: &str| {
            let pos = Position::from_fen(fen).unwrap();
            really_loses(&pos, &moves(&pos, line))
        };
        // Morphy's queen: mate with the next move is worth everything.
        let opera = "4kb1r/p2n1ppp/4q3/4p1B1/4P3/1Q6/PPP2PPP/2KR4 w k - 1 16";
        assert_eq!(real(opera, "b3b8 d7b8 d1d8"), Some(true));
        // Nobody knows yet what this was good for.
        assert_eq!(real(opera, "b3b8 d7b8"), None);
        // A knight for a pawn, and nothing comes back.
        let greek = "r1bq1rk1/pppn1ppp/4p3/3pP3/1b1P4/2NB1N2/PPP2PPP/R1BQK2R w KQ - 0 8";
        assert_eq!(real(greek, "d3h7 g8h7 f3g5 h7g8 d1h5 f8e8"), Some(true));
        // Fischer's queen, if White takes it. Otherwise there are only exchanges.
        let fischer = "r3r1k1/pp3pbp/1qp3p1/2B5/2BP2b1/Q1n2N2/P4PPP/3R1K1R b - - 3 17";
        assert_eq!(real(fischer, "g4e6 c5b6 e6c4 f1g1 c3e2 g1f1"), Some(true));
        assert_eq!(real(fischer, "g4e6 a3c3 b6c5 d4c5 g7c3 c4e6"), Some(false));
        // It is not taken.
        assert_eq!(real(greek, "d3h7 g8h8 h7d3 f7f6 e5f6 d7f6"), Some(false));
        // The rook is worth more than the knight.
        let bait = "3r2k1/5ppp/8/3p4/8/1BN5/5PPP/6K1 w - - 0 1";
        assert_eq!(real(bait, "c3d5 d8d5 b3d5 g8f8 h2h3 h7h6"), Some(false));
        // What comes back soon has to be worth a lot more than what was given up.
        let line = "f3d4 c5d4 h2h3 h7h6 g2a8 g7g6";
        assert_eq!(real("q5k1/5ppp/8/2p5/8/5N2/5PBP/6K1 w - - 0 1", line), Some(true));
        assert_eq!(real("n5k1/5ppp/8/2p5/8/5N2/5PBP/6K1 w - - 0 1", line), Some(false));
    }

    #[test]
    fn an_offer_that_was_declined_is_not_new() {
        // Black could have taken the knight on e5 but moved a pawn instead.
        let before = Position::from_fen("6k1/p4ppp/3p4/4N3/8/8/5PPP/R5K1 b - - 0 1").unwrap();
        let now = before.after(before.parse_uci("a7a5").unwrap());
        let left = declined(&before, &now);
        assert_eq!(left, Bitboard::of("e5".parse().unwrap()));
        let mv = now.parse_uci("h2h3").unwrap();
        assert!(is_sacrifice(&now, mv, None));
        assert!(!is_sacrifice(&now, mv, Some(&before)));
        // Moving it to another square where it can be taken is a new one.
        assert!(is_sacrifice(&now, now.parse_uci("e5f7").unwrap(), Some(&before)));
        assert!(!is_sacrifice(&now, now.parse_uci("e5c4").unwrap(), Some(&before)));
        // Taken pieces are gone.
        let taken = before.after(before.parse_uci("d6e5").unwrap());
        assert_eq!(declined(&before, &taken), Bitboard::EMPTY);
    }
}
