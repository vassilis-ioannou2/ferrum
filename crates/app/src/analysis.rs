//! Runs the engine in the background.
//!
//! The engine lives on its own thread and receives one request at a time. Every
//! request has a number and its own stop flag. Starting a new search stops the
//! previous one, and whatever that may still report is recognised by its number
//! and ignored, so results can never end up on the wrong position.

use crate::settings::{HASH_RANGE_MB, Resources};
use eframe::egui;
use ferrum_core::{Color, Move, Position};
use ferrum_engine::brilliant::Sacrifice;
use ferrum_engine::{Engine, Info, Limits, Line, STACK_SIZE, Score, system};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Never send progress more often than this.
const UPDATE_INTERVAL: Duration = Duration::from_millis(60);
/// Longest continuation that is shown, in half-moves.
const MAX_CONTINUATION: usize = 24;

/// A recommended move with its evaluation.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub mv: Move,
    /// From White's point of view.
    pub score: Score,
    /// The move in standard notation.
    pub san: String,
    /// The expected continuation after the move, with move numbers.
    pub continuation: String,
}

/// What the engine knows about a position so far.
#[derive(Clone, Debug)]
pub struct Report {
    pub pos: Position,
    pub depth: i32,
    pub seldepth: usize,
    pub nodes: u64,
    pub nodes_per_second: u64,
    pub time: Duration,
    /// Best first. But if the engine looks for brilliant moves, one of them can come
    /// before the best.
    pub candidates: Vec<Candidate>,
    /// If the first one is a sound sacrifice, or the move in question was one.
    pub sacrifice: Option<Sacrifice>,
    /// The engine has chosen a move to play. That may be a different one than the best.
    chosen: bool,
}

impl Report {
    fn new(pos: &Position, info: &Info, chosen: bool) -> Report {
        Report {
            pos: *pos,
            depth: info.lines.iter().map(|line| line.depth).max().unwrap_or(0),
            seldepth: info.seldepth,
            nodes: info.nodes,
            nodes_per_second: info.nodes_per_second(),
            time: info.time,
            candidates: info.lines.iter().map(|line| candidate(pos, line)).collect(),
            sacrifice: info.sacrifice.cloned(),
            chosen,
        }
    }

    /// The answer to a question that is not about the best move.
    fn verdict(pos: &Position, sacrifice: Option<Sacrifice>) -> Report {
        Report {
            pos: *pos,
            depth: 0,
            seldepth: 0,
            nodes: 0,
            nodes_per_second: 0,
            time: Duration::ZERO,
            candidates: Vec::new(),
            sacrifice,
            chosen: false,
        }
    }

    /// What the engine recommends.
    pub fn best(&self) -> Option<&Candidate> {
        self.candidates.first()
    }

    /// Does it recommend a move because it is brilliant?
    pub fn is_brilliant(&self) -> bool {
        self.sacrifice.as_ref().is_some_and(Sacrifice::is_tempting)
    }

    /// The move with the best score, if that is what the engine has looked for.
    pub fn strongest(&self) -> Option<&Candidate> {
        let points = |candidate: &Candidate| match self.pos.turn() {
            Color::White => candidate.score.expected_points(),
            Color::Black => -candidate.score.expected_points(),
        };
        match self.candidates.as_slice() {
            _ if self.chosen => None,
            [first, second, ..] if points(second) > points(first) => Some(second),
            // There could be a better one that nobody mentions.
            [_] if self.sacrifice.is_some() => None,
            candidates => candidates.first(),
        }
    }
}

fn candidate(pos: &Position, line: &Line) -> Candidate {
    let score = if pos.turn() == Color::White { line.score } else { line.score.flipped() };
    let mut continuation = String::new();
    let mut now = pos.after(line.mv);
    for (i, &mv) in line.pv.iter().skip(1).take(MAX_CONTINUATION).enumerate() {
        // Lines are legal by construction, but nothing should break if not.
        if !now.is_legal(mv) {
            break;
        }
        if i > 0 {
            continuation.push(' ');
        }
        if now.turn() == Color::White {
            continuation += &format!("{}. ", now.fullmove_number());
        } else if i == 0 {
            continuation += &format!("{}... ", now.fullmove_number());
        }
        continuation += &now.san(mv);
        now.play(mv);
    }
    Candidate { mv: line.mv, score, san: pos.san(line.mv), continuation }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Status {
    /// Nothing has been asked for.
    #[default]
    Idle,
    Running,
    /// The search came to an end by itself.
    Finished,
    Stopped,
    /// The engine crashed. That must not happen, but if it does, the user
    /// should know and keep their work.
    Failed,
}

/// What the engine is looking for.
#[derive(Clone, PartialEq, Debug)]
pub enum Style {
    /// The best moves.
    Normal,
    /// Also brilliant ones that are nearly as good. To recognise them, the engine has
    /// to know the position before the last move, if there was one. If one is going to
    /// be played, it takes its time to choose and also sets traps.
    Brilliant { before: Option<Position>, to_play: bool },
    /// Whether this move was a brilliant one. That is all the report will say.
    Verdict { mv: Move, before: Option<Position> },
}

struct Request {
    id: u64,
    pos: Position,
    history: Vec<u64>,
    style: Style,
    limits: Limits,
    stop: Arc<AtomicBool>,
}

enum Command {
    Configure(Resources),
    Search(Box<Request>),
}

enum Event {
    Progress(u64, Report),
    Finished(u64, Report),
    Failed(u64),
    /// The hash size that could actually be allocated.
    Memory(usize),
}

/// The window's connection to the engine.
pub struct Analyzer {
    commands: Option<Sender<Command>>,
    events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
    /// Number of the latest request.
    id: u64,
    stop: Arc<AtomicBool>,
    status: Status,
    report: Option<Report>,
    configured: Option<Resources>,
    hash_mb: Option<usize>,
}

impl Analyzer {
    /// Starts the engine thread. `ctx` is woken up when there is news.
    pub fn new(ctx: egui::Context) -> Analyzer {
        let (commands, receive_command) = channel();
        let (send_event, events) = channel();
        let thread = std::thread::Builder::new()
            .name("engine".into())
            .stack_size(STACK_SIZE)
            .spawn(move || work(&receive_command, &send_event, &|| ctx.request_repaint()))
            .ok();
        Analyzer {
            commands: Some(commands),
            events,
            thread,
            id: 0,
            stop: Arc::default(),
            status: Status::Idle,
            report: None,
            configured: None,
            hash_mb: None,
        }
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn is_running(&self) -> bool {
        self.status == Status::Running
    }

    /// The latest results for the latest request.
    pub fn report(&self) -> Option<&Report> {
        self.report.as_ref()
    }

    /// Hash memory in use, once known.
    pub fn hash_mb(&self) -> Option<usize> {
        self.hash_mb
    }

    fn send(&mut self, command: Command) {
        let sent = self.commands.as_ref().is_some_and(|c| c.send(command).is_ok());
        if !sent {
            self.status = Status::Failed;
        }
    }

    /// Sets the resources for the following searches. Memory that is no longer
    /// needed is given back at once.
    pub fn configure(&mut self, resources: Resources) {
        if self.configured != Some(resources) {
            self.configured = Some(resources);
            self.send(Command::Configure(resources));
        }
    }

    /// Starts a search and cancels the previous one.
    pub fn start(&mut self, pos: Position, history: Vec<u64>, style: Style, limits: Limits) {
        self.stop.store(true, Relaxed);
        self.stop = Arc::default();
        self.id += 1;
        self.report = None;
        self.status = Status::Running;
        let stop = self.stop.clone();
        let request = Request { id: self.id, pos, history, style, limits, stop };
        self.send(Command::Search(Box::new(request)));
    }

    /// Ends the current search but keeps its results.
    pub fn stop(&mut self) {
        self.stop.store(true, Relaxed);
        if self.is_running() {
            self.status = Status::Stopped;
        }
    }

    /// Ends the current search and forgets its results.
    pub fn reset(&mut self) {
        self.stop.store(true, Relaxed);
        self.id += 1;
        self.report = None;
        self.status = Status::Idle;
    }

    /// Takes in news from the engine. Returns `true` when the current search
    /// has just come to an end by itself.
    pub fn poll(&mut self) -> bool {
        let mut finished = false;
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Progress(id, report) if id == self.id => self.report = Some(report),
                Event::Finished(id, report) if id == self.id => {
                    self.report = Some(report);
                    if self.is_running() {
                        self.status = Status::Finished;
                        finished = true;
                    }
                }
                Event::Failed(id) if id == self.id => self.status = Status::Failed,
                Event::Memory(megabytes) => self.hash_mb = Some(megabytes),
                // From a search that has been replaced in the meantime.
                Event::Progress(..) | Event::Finished(..) | Event::Failed(_) => {}
            }
        }
        finished
    }
}

impl Drop for Analyzer {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        // Closing the channel ends the thread.
        self.commands = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The size of the hash table that can be had without driving other programs out
/// of the memory. A computer that is busy moving memory to its disk and back
/// comes to a standstill.
fn affordable(wanted_mb: usize, available_mb: Option<usize>) -> usize {
    let most = available_mb.map_or(wanted_mb, |mb| mb / 2);
    if wanted_mb <= most { wanted_mb } else { 1 << most.max(HASH_RANGE_MB.0).ilog2() }
}

/// The engine together with what it was given.
struct Equipped {
    engine: Engine,
    resources: Resources,
}

impl Equipped {
    fn new(resources: Resources) -> Equipped {
        let mut engine = Engine::new(resources.threads, 1);
        engine.set_considerate(true);
        let mut new = Equipped { engine, resources: Resources { hash_mb: 1, ..resources } };
        new.equip(resources);
        new
    }

    fn equip(&mut self, wanted: Resources) {
        self.engine.set_threads(wanted.threads);
        if wanted.hash_mb != self.resources.hash_mb {
            // What the old table has occupied is free for the new one.
            self.engine.set_hash_mb(1);
            let available = system::memory().map(|m| m.available);
            self.engine.set_hash_mb(affordable(wanted.hash_mb, available));
        }
        self.resources = wanted;
    }
}

/// The engine thread.
fn work(commands: &Receiver<Command>, events: &Sender<Event>, wake: &dyn Fn()) {
    system::give_way();
    let mut equipped: Option<Equipped> = None;
    let mut wanted = Resources { threads: 1, hash_mb: ferrum_engine::DEFAULT_HASH_MB };
    let mut reported_hash = None;
    let mut report_hash = |engine: Option<&Engine>| {
        let hash = engine.map(Engine::hash_mb);
        if hash != reported_hash {
            reported_hash = hash;
            let _ = events.send(Event::Memory(hash.unwrap_or(0)));
        }
    };
    // An error when sending means that the window is gone.
    while let Ok(command) = commands.recv() {
        let request = match command {
            Command::Configure(resources) => {
                wanted = resources;
                if let Some(equipped) = &mut equipped {
                    equipped.equip(wanted);
                    report_hash(Some(&equipped.engine));
                }
                continue;
            }
            Command::Search(request) => request,
        };
        if request.stop.load(Relaxed) {
            continue;
        }
        let Request { id, pos, history, style, limits, stop } = *request;
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let engine = &mut equipped.get_or_insert_with(|| Equipped::new(wanted)).engine;
            report_hash(Some(engine));
            let mut last_sent: Option<Instant> = None;
            let mut last = None;
            let chosen = matches!(style, Style::Brilliant { to_play: true, .. });
            let mut report = |info: &Info| {
                let due = last_sent.is_none_or(|t| t.elapsed() >= UPDATE_INTERVAL);
                if due && !info.lines.is_empty() && !stop.load(Relaxed) {
                    last_sent = Some(Instant::now());
                    let _ = events.send(Event::Progress(id, Report::new(&pos, info, chosen)));
                    wake();
                }
                last = Some(Report::new(&pos, info, chosen));
            };
            let (pos, history, limits, stop) = (&pos, &history, &limits, &stop);
            match &style {
                Style::Normal => {
                    engine.search(pos, history, limits, stop, &mut report);
                }
                Style::Brilliant { before, to_play } => {
                    let search = match to_play {
                        true => Engine::search_for_brilliance,
                        false => Engine::analyse_for_brilliance,
                    };
                    search(engine, pos, before.as_ref(), history, limits, stop, &mut report);
                }
                Style::Verdict { mv, before } => {
                    let before = before.as_ref();
                    let sacrifice = engine.judge_sacrifice(pos, before, *mv, history, limits, stop);
                    return Some(Report::verdict(pos, sacrifice));
                }
            }
            last
        }));
        let event = match outcome {
            Ok(Some(report)) => Event::Finished(id, report),
            Ok(None) => continue,
            Err(_) => {
                // Its state cannot be trusted any more; the next search starts
                // with a new engine.
                equipped = None;
                report_hash(None);
                Event::Failed(id)
            }
        };
        if events.send(event).is_err() {
            return;
        }
        wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(analyzer: &mut Analyzer, what: impl Fn(&Analyzer) -> bool) {
        let start = Instant::now();
        while !what(analyzer) {
            analyzer.poll();
            assert!(start.elapsed() < Duration::from_secs(20), "the engine does not answer");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn small() -> Analyzer {
        let mut analyzer = Analyzer::new(egui::Context::default());
        analyzer.configure(Resources { threads: 1, hash_mb: 4 });
        analyzer
    }

    #[test]
    fn reports_belong_to_the_latest_position() {
        let mut analyzer = small();
        let mut pos = Position::start();
        // Switch positions faster than the engine can answer.
        for i in 0..60 {
            let moves = pos.legal_moves();
            if moves.is_empty() {
                break;
            }
            pos.play(moves[i * 7 % moves.len()]);
            analyzer.start(pos, Vec::new(), Style::Normal, Limits::default());
            if i % 5 == 0 {
                std::thread::sleep(Duration::from_millis(3));
            }
            analyzer.poll();
            if let Some(report) = analyzer.report() {
                assert_eq!(report.pos, pos);
            }
        }
        wait(&mut analyzer, |a| a.report().is_some());
        let report = analyzer.report().unwrap();
        assert_eq!(report.pos, pos);
        assert!(pos.is_legal(report.best().unwrap().mv));
        analyzer.stop();
        assert_eq!(analyzer.status(), Status::Stopped);
        assert!(analyzer.report().is_some(), "stopping keeps the results");
    }

    #[test]
    fn finishes_by_itself_at_the_limit() {
        let mut analyzer = small();
        let limits = Limits { depth: Some(6), multipv: 3, ..Limits::default() };
        analyzer.start(Position::start(), Vec::new(), Style::Normal, limits);
        wait(&mut analyzer, |a| a.status() == Status::Finished);
        let report = analyzer.report().unwrap();
        assert_eq!(report.depth, 6);
        assert_eq!(report.candidates.len(), 3);
        analyzer.reset();
        assert!(analyzer.report().is_none());
        assert_eq!(analyzer.status(), Status::Idle);
    }

    #[test]
    fn memory_is_given_back_without_a_new_search() {
        let mut analyzer = small();
        analyzer.configure(Resources { threads: 2, hash_mb: 64 });
        assert_eq!(analyzer.hash_mb(), None, "nothing is taken before it is needed");
        analyzer.start(Position::start(), Vec::new(), Style::Normal, Limits::default());
        wait(&mut analyzer, |a| a.hash_mb() == Some(64));
        analyzer.stop();
        analyzer.configure(Resources { threads: 1, hash_mb: 16 });
        wait(&mut analyzer, |a| a.hash_mb() == Some(16));
        assert_eq!(analyzer.status(), Status::Stopped);
    }

    #[test]
    fn other_programs_keep_their_memory() {
        assert_eq!(affordable(256, Some(2653)), 256);
        assert_eq!(affordable(1024, Some(2048)), 1024);
        assert_eq!(affordable(1024, Some(2000)), 512);
        assert_eq!(affordable(4096, Some(2653)), 1024);
        assert_eq!(affordable(512, Some(5)), 16, "without any it would play badly");
        assert_eq!(affordable(512, None), 512);
    }

    #[test]
    fn scores_and_lines_are_shown_from_white_s_side() {
        // Black is about to deliver mate.
        let pos = Position::from_fen("6k1/8/8/8/8/8/r7/1r4K1 w - - 0 1");
        assert!(pos.is_ok());
        let pos = Position::from_fen("6k1/8/8/8/8/1r6/r7/6K1 b - - 0 1").unwrap();
        let mut analyzer = small();
        analyzer.start(
            pos,
            Vec::new(),
            Style::Normal,
            Limits { depth: Some(6), ..Limits::default() },
        );
        wait(&mut analyzer, |a| a.status() == Status::Finished);
        let best = analyzer.report().unwrap().best().unwrap().clone();
        assert_eq!(best.score, Score::Mate(-1));
        assert_eq!(best.san, "Rb1#");
        assert_eq!(best.continuation, "");
    }

    #[test]
    fn boards_full_of_queens_can_be_interrupted() {
        let fen = "qqqqkqqq/qqqqqqqq/8/8/8/8/QQQQQQQQ/QQQQKQQQ w - - 0 1";
        let Ok(pos) = Position::from_fen(fen) else { panic!("the position is legal") };
        let mut analyzer = small();
        analyzer.start(pos, Vec::new(), Style::Normal, Limits::default());
        std::thread::sleep(Duration::from_millis(100));
        let start = Instant::now();
        // The engine has to let go of this and answer about something else.
        analyzer.start(Position::start(), Vec::new(), Style::Normal, Limits::default());
        wait(&mut analyzer, |a| a.report().is_some());
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    }
}
