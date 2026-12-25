//! The main window.

use crate::analysis::{Analyzer, Report, Status, Style};
use crate::autosave::Autosave;
use crate::board::{Action, Arrow, Badge, Board, BoardState, Sign, Tool};
use crate::dialogs::{self, GamePicker, PickerResult, Previews};
use crate::editor_panel::{self, EditorAction};
use crate::engine_panel::{EngineAction, EngineView, EvalBar, Turn};
use crate::files;
use crate::icon;
use crate::moves_panel::{self, MoveList, MoveListAction};
use crate::pieces::PieceTextures;
use crate::play_panel;
use crate::review::{Reviewer, Summary, Verdict};
use crate::review_panel::{self, ReviewAction};
use crate::session::Session;
use crate::settings::{EngineSide, Resources, Settings, Sides, Storage, Thinking};
use crate::sound::{Sound, Sounds};
use crate::theme;
use crate::widgets::{dim, divider, flat_button, icon_button, toggle_button};
use eframe::egui::{
    self, Align, CentralPanel, Color32, CornerRadius, Frame, Key, KeyboardShortcut, Layout, Margin,
    Modifiers, Panel, Rect, RichText, ScrollArea, Sense, Stroke, Ui, UiBuilder, Vec2,
    ViewportCommand, vec2,
};
use egui_phosphor::regular as icons;
use ferrum_core::{
    Color, Game, Move, NodeId, Outcome, Piece, PieceType, Position, Setup, Square, pgn,
};
use ferrum_engine::Limits;
use std::path::Path;
use std::time::Duration;

const SIDE_PANEL_WIDTH: f32 = 368.0;
const EVAL_BAR_WIDTH: f32 = 24.0;
/// Height of the line below the board.
const BOARD_BAR_HEIGHT: f32 = 30.0;
/// Seconds to look at a position only for the evaluation bar.
const GLANCE: f32 = 2.0;
const NOTICE_SECONDS: f64 = 7.0;
/// Height of a title bar and a task bar together, roughly.
const SYSTEM_BARS: f32 = 80.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum NoticeKind {
    /// Something was done.
    Success,
    /// Good to know.
    Hint,
    /// Something did not work.
    Error,
}

/// A short message at the bottom of the window.
struct Notice {
    text: String,
    kind: NoticeKind,
    until: f64,
}

/// The position to think about, together with everything else that matters for what
/// is going to be said about it.
#[derive(Clone, PartialEq)]
struct Subject {
    pos: Position,
    /// Half-moves since the last capture, and the number of the next move. Two
    /// positions count as equal without these.
    counters: (u32, u32),
    /// Hashes of the earlier positions that may be repeated.
    history: Vec<u64>,
}

/// What the engine should be doing. Whenever this changes, the search starts
/// again.
#[derive(Clone, PartialEq)]
struct Task {
    subject: Subject,
    style: Style,
    /// The engine plays its move at the end.
    play: Option<Thinking>,
    depth: Option<u32>,
    /// The time to use, or the longest time if it may stop when it is sure.
    seconds: Option<f32>,
    until_sure: bool,
    lines: usize,
    resources: Resources,
}

/// What the user asked for concerning the displayed position. Moving on to
/// another position starts with a clean slate.
#[derive(Default)]
struct Wishes {
    /// Stop, even though positions are normally analysed automatically.
    pause: bool,
    /// Analyse without a time limit, whatever the settings say.
    analyse: bool,
    /// Play the best move after thinking about it for a while.
    play: bool,
}

pub struct FerrumApp {
    pub session: Session,
    pub settings: Settings,
    storage: Storage,
    /// Settings as last written, to notice changes.
    stored_settings: Settings,
    store_at: Option<f64>,
    /// The state of the session that was last written, and what the review knew.
    autosaved: (u64, u64),
    autosave_at: Option<f64>,

    analyzer: Analyzer,
    task: Option<Task>,
    wishes: Wishes,
    /// The position the wishes are about, if it can be analysed.
    subject: Option<Subject>,
    /// The state of the session that the engine and the review know about.
    followed: Option<u64>,
    eval_bar: EvalBar,
    reviewer: Reviewer,
    /// The candidate move under the pointer.
    preview: Option<Move>,
    /// The pointer has moved since the candidates changed.
    pointing: bool,
    /// The same for a move that would have been better than the one played.
    missed: Option<Move>,
    /// The last move was a sacrifice that is only brilliant if somebody takes what it
    /// offers: the position after it, and the moves that do so.
    offer: Option<(u64, Vec<Move>)>,

    board: BoardState,
    textures: PieceTextures,
    tool: Tool,
    sounds: Sounds,

    fen_text: String,
    fen_revision: Option<u64>,
    notice: Option<Notice>,
    settings_open: bool,
    previews: Previews,
    picker: Option<GamePicker>,
    /// Scroll the move list to the current move once.
    follow_move: bool,
    /// The user knows how to put pieces anywhere.
    editor_explained: bool,
    /// Size of the window, whether it is maximised, and since when.
    window: Option<(Vec2, bool, f64)>,
    /// The window has been compared with the size of the screen.
    screen_checked: bool,
}

impl FerrumApp {
    /// Builds the application and continues where it was left off last time.
    pub fn new(ctx: &egui::Context, storage: Storage) -> FerrumApp {
        let settings = storage.settings.as_deref().map(Settings::load).unwrap_or_default();
        let mut app = FerrumApp { storage, ..Self::with_settings(ctx, settings) };
        // Nothing should be played before the user has said so.
        app.settings.auto_respond = false;
        if let Some(earlier) = app.storage.autosave.as_deref().and_then(Autosave::take)
            && earlier.restore(&mut app.session)
        {
            for (hash, opinion) in earlier.opinions(app.session.game()) {
                app.reviewer.remember(hash, opinion);
            }
            if app.session.is_editing() {
                app.tool = Tool::Arrange;
            }
        }
        app
    }

    /// The same application, but it can be heard.
    pub fn with_sound(mut self) -> FerrumApp {
        self.sounds = Sounds::audible();
        self
    }

    /// Builds the application with the given settings. Nothing is stored.
    pub fn with_settings(ctx: &egui::Context, settings: Settings) -> FerrumApp {
        theme::install(ctx);
        FerrumApp {
            session: Session::default(),
            stored_settings: settings.clone(),
            settings,
            storage: Storage::default(),
            store_at: None,
            autosaved: (0, 0),
            autosave_at: None,
            analyzer: Analyzer::new(ctx.clone()),
            task: None,
            wishes: Wishes::default(),
            subject: None,
            followed: None,
            eval_bar: EvalBar::default(),
            reviewer: Reviewer::new(ctx.clone()),
            preview: None,
            pointing: false,
            missed: None,
            offer: None,
            board: BoardState::default(),
            textures: PieceTextures::default(),
            tool: Tool::Play,
            sounds: Sounds::default(),
            fen_text: String::new(),
            fen_revision: None,
            notice: None,
            settings_open: false,
            previews: Previews::default(),
            picker: None,
            follow_move: true,
            editor_explained: false,
            window: None,
            screen_checked: false,
        }
    }

    /// Where the board was drawn last, in points.
    pub fn board_rect(&self) -> Option<Rect> {
        self.board.rect()
    }

    /// The message currently shown at the bottom, if any.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_ref().map(|n| n.text.as_str())
    }

    fn notify(&mut self, ctx: &egui::Context, text: impl Into<String>, kind: NoticeKind) {
        let until = ctx.input(|i| i.time) + NOTICE_SECONDS;
        self.notice = Some(Notice { text: text.into(), kind, until });
    }

    /// The last sound that was played, unless it is switched off.
    pub fn last_sound(&self) -> Option<Sound> {
        self.sounds.last()
    }

    fn hear(&mut self, sound: Sound) {
        if self.settings.sound && self.settings.volume > 0.0 {
            self.sounds.play(sound, self.settings.volume);
        }
    }

    // ----- loading ---------------------------------------------------------

    /// Opens a file named on the command line or dropped onto the window.
    pub fn open_path(&mut self, ctx: &egui::Context, path: &Path) {
        match files::read(path) {
            Ok(text) => _ = self.load_text(ctx, &text),
            Err(problem) => self.notify(ctx, problem, NoticeKind::Error),
        }
    }

    /// Loads a FEN or PGN, whichever the text turns out to be. Returns `false`
    /// if nothing has changed. The user has been told why.
    pub fn load_text(&mut self, ctx: &egui::Context, text: &str) -> bool {
        // Notepad puts an invisible mark in front of the text.
        let text = text.trim_start_matches('\u{feff}').trim();
        if text.is_empty() {
            self.notify(ctx, "There is no text to load.", NoticeKind::Error);
            return false;
        }
        if text.contains("://") && !text.contains(char::is_whitespace) {
            let hint = "This is a link. Copy the FEN or the PGN from that page instead.";
            self.notify(ctx, hint, NoticeKind::Error);
            return false;
        }
        let placement = text.split_whitespace().next().unwrap_or_default();
        if text.lines().count() == 1 && placement.contains('/') && !text.starts_with('[') {
            return self.load_fen(ctx, text);
        }
        match pgn::split(text).as_slice() {
            [] => {
                self.notify(ctx, "This is neither a FEN nor a PGN.", NoticeKind::Error);
                false
            }
            [game] => self.load_game(ctx, game),
            _ => {
                self.picker = Some(GamePicker::new(text.to_string()));
                true
            }
        }
    }

    fn load_fen(&mut self, ctx: &egui::Context, fen: &str) -> bool {
        match Setup::from_fen(fen) {
            Ok(setup) if self.session.is_editing() => self.session.edit_all(setup),
            Ok(setup) => self.session.load_setup(setup),
            Err(error) => {
                self.notify(ctx, format!("Invalid FEN: {error}"), NoticeKind::Error);
                return false;
            }
        }
        self.board.reset_interaction();
        self.follow_move = true;
        true
    }

    fn load_game(&mut self, ctx: &egui::Context, raw: &pgn::RawGame<'_>) -> bool {
        let parsed = match raw.parse() {
            Ok(parsed) => parsed,
            Err(error) => {
                self.notify(ctx, format!("Could not load the game. {error}"), NoticeKind::Error);
                return false;
            }
        };
        if let Some(error) = &parsed.error {
            if parsed.game.is_blank() {
                self.notify(ctx, format!("Could not load the game. {error}"), NoticeKind::Error);
                return false;
            }
            self.notify(
                ctx,
                format!("Only part of the game was loaded. {error}"),
                NoticeKind::Error,
            );
        }
        let end = parsed.game.line_end(Game::ROOT);
        self.leave_editor();
        self.session.load(parsed.game, end);
        self.follow_move = true;
        true
    }

    fn copy_fen(&mut self, ctx: &egui::Context) {
        ctx.copy_text(self.session.setup().to_fen());
        self.notify(ctx, "FEN copied.", NoticeKind::Success);
    }

    fn copy_pgn(&mut self, ctx: &egui::Context) {
        let game = self.session.game();
        ctx.copy_text(pgn::write(game, game.segment_start(self.session.current())));
        self.notify(ctx, "PGN copied.", NoticeKind::Success);
    }

    // ----- commands --------------------------------------------------------

    fn begin_edit(&mut self) {
        self.editor_explained = true;
        self.session.begin_edit();
        self.tool = Tool::Arrange;
        self.board.reset_interaction();
    }

    fn toggle_editor(&mut self) {
        if self.session.is_editing() { self.finish_edit() } else { self.begin_edit() }
    }

    fn leave_editor(&mut self) {
        self.tool = Tool::Play;
        self.board.reset_interaction();
    }

    fn finish_edit(&mut self) {
        if self.session.is_editing() {
            self.session.finish_edit();
            self.leave_editor();
            self.follow_move = true;
        }
    }

    fn cancel_edit(&mut self) {
        self.session.cancel_edit();
        self.leave_editor();
    }

    fn navigate(&mut self, step: impl FnOnce(&mut Session)) {
        if self.session.is_editing() {
            return;
        }
        let revision = self.session.revision();
        step(&mut self.session);
        self.board.reset_interaction();
        self.follow_move = true;
        if self.session.revision() != revision {
            self.hear(Sound::Move);
        }
    }

    /// Plays a move, no matter who has chosen it, with all that goes with it.
    fn play(&mut self, mv: Move) {
        let recommended = |report: &&Report| report.best().is_some_and(|best| best.mv == mv);
        let sacrifice = self.report().filter(recommended).and_then(|r| r.sacrifice.clone());
        let hash = |session: &Session| session.position().ok().map(|pos| pos.hash());
        let (before, previous) = (hash(&self.session), self.session.current());
        if !self.session.play(mv) {
            return;
        }
        // Some moves only turn out to be brilliant with the reply.
        let offer = self.offer.take();
        let taken = offer.is_some_and(|(at, bait)| before == Some(at) && bait.contains(&mv));
        if taken {
            self.session.praise(previous);
        }
        let certain = sacrifice.as_ref().is_some_and(|sacrifice| sacrifice.is_brilliant(None));
        if certain {
            self.session.praise(self.session.current());
        } else {
            self.offer = hash(&self.session).zip(sacrifice.map(|sacrifice| sacrifice.bait));
        }
        let brilliant = taken || certain;
        self.board.reset_interaction();
        self.follow_move = true;
        let outcome = self.session.outcome();
        let sound = match outcome {
            Some(Outcome::Checkmate { winner }) if self.is_defeat(winner) => Sound::Loss,
            Some(Outcome::Checkmate { .. }) => Sound::Win,
            Some(_) => Sound::Draw,
            None if brilliant => Sound::Brilliant,
            None if !self.session.kings_in_check().is_empty() => Sound::Check,
            None if mv.is_capture() => Sound::Capture,
            None if mv.is_castle() => Sound::Castle,
            None => Sound::Move,
        };
        self.hear(sound);
    }

    /// Has the user lost if this side has won? Nobody says whether the engine plays
    /// against the user or for them, but one's own pieces are at the bottom.
    fn is_defeat(&self, winner: Color) -> bool {
        let own = if self.settings.flipped { Color::Black } else { Color::White };
        self.settings.auto_respond && self.settings.engine_side != EngineSide::Both && winner != own
    }

    /// Is it the turn of a side that the engine plays by itself?
    fn engine_to_move(&self) -> bool {
        self.settings.auto_respond
            && !self.session.is_editing()
            && self.settings.engine_side.plays(self.session.setup().turn)
    }

    /// Is it the turn of a side whose best moves are not to be shown?
    fn is_hidden(&self) -> bool {
        self.subject.is_some() && !self.settings.shown_now().has(self.session.setup().turn)
    }

    /// Does the engine play by itself without telling what it thinks?
    fn is_brief(&self) -> bool {
        self.settings.auto_respond && self.settings.shown_now() == Sides::NONE
    }

    /// The same, while it is the turn of the other side. Then there is nothing to see and
    /// nothing to press.
    pub fn is_quiet(&self) -> bool {
        self.is_brief() && self.subject.is_some() && !self.engine_to_move()
    }

    // ----- engine ----------------------------------------------------------

    /// The engine's findings about the position on the board, if there are any.
    pub fn report(&self) -> Option<&Report> {
        let subject = self.subject.as_ref()?;
        self.analyzer.report().filter(|r| r.pos == subject.pos && !r.candidates.is_empty())
    }

    pub fn engine_status(&self) -> Status {
        self.analyzer.status()
    }

    /// What the review shows. Nothing, while it is switched off.
    pub fn review(&self) -> &Summary {
        self.reviewer.summary()
    }

    /// Lets the engine and the review do their work.
    fn follow_session(&mut self) {
        self.followed = Some(self.session.changes());
        self.drive_engine();
        self.drive_review();
    }

    /// The same, but only if something has changed. Nothing that was found out about
    /// one position may ever be shown together with another one.
    fn catch_up(&mut self) {
        if self.followed != Some(self.session.changes()) {
            self.follow_session();
        }
    }

    /// Decides what the engine should do now and makes it so.
    fn drive_engine(&mut self) {
        let finished = self.analyzer.poll();
        let outcome = self.session.outcome();
        let subject = match self.session.position() {
            Ok(pos) if outcome.is_none() => Some(Subject {
                pos,
                counters: (pos.halfmove_clock(), pos.fullmove_number()),
                history: self.session.history(),
            }),
            _ => None,
        };
        if subject != self.subject {
            self.subject = subject;
            self.wishes = Wishes::default();
            self.pointing = false;
        }

        let task = self.subject.as_ref().and_then(|subject| {
            let (settings, wishes) = (&self.settings, &self.wishes);
            let its_turn = self.engine_to_move();
            let by_itself = its_turn && self.session.is_at_end() && !wishes.pause;
            let play = match wishes.play {
                true => Some(Thinking::Fixed),
                false => by_itself.then_some(settings.thinking),
            };
            let promised = settings.auto_respond && !self.is_hidden();
            let wanted = settings.auto_analysis || its_turn || promised;
            let analyse = wishes.analyse || (wanted && !wishes.pause);
            if play.is_none() && !analyse {
                return None;
            }
            let brilliant = settings.brilliant && !self.is_quiet();
            let seconds = match play {
                Some(Thinking::Fixed) => Some(settings.move_seconds),
                Some(Thinking::UntilSure) => Some(settings.longest_seconds),
                // Analysing on request goes on until it is stopped.
                None if wishes.analyse => None,
                None if self.is_quiet() => Some(GLANCE),
                None => Some(settings.analysis_seconds).filter(|s| *s > 0.0),
            };
            Some(Task {
                subject: subject.clone(),
                style: if brilliant {
                    Style::Brilliant { before: self.session.before(), to_play: play.is_some() }
                } else {
                    Style::Normal
                },
                play,
                depth: settings.depth_limit().filter(|_| play.is_some() || !wishes.analyse),
                seconds,
                until_sure: play == Some(Thinking::UntilSure),
                // Looking at a single line makes the engine's own play stronger.
                lines: if play.is_some() { 1 } else { self.lines() },
                resources: settings.resources(),
            })
        });
        // This has to happen even if nothing is analysed, to give memory back.
        self.analyzer.configure(self.settings.resources());
        if task != self.task {
            match &task {
                Some(task) => {
                    let time = task.seconds.map(Duration::from_secs_f32);
                    let limits = Limits {
                        depth: task.depth,
                        move_time: time.filter(|_| !task.until_sure),
                        until_clear: time.filter(|_| task.until_sure),
                        multipv: task.lines,
                        ..Limits::default()
                    };
                    let Subject { pos, history, .. } = task.subject.clone();
                    self.analyzer.start(pos, history, task.style.clone(), limits);
                }
                None if self.wishes.pause => self.analyzer.stop(),
                None => self.analyzer.reset(),
            }
            self.task = task;
        } else if finished && self.task.as_ref().is_some_and(|t| t.play.is_some()) {
            self.play_best_move();
        }

        if let Some(outcome) = outcome {
            self.eval_bar.set_outcome(outcome);
        } else if let Some(best) = self.report().and_then(Report::best) {
            let score = best.score;
            self.eval_bar.set_score(score);
        } else if !self.analyzer.is_running() {
            self.eval_bar.clear();
        }
    }

    /// Judges the moves of the game, if the user wants that.
    fn drive_review(&mut self) {
        if !self.settings.review {
            self.reviewer.rest();
        } else if let Some(node) = self.reviewer.update(&self.session, self.analyzer.report()) {
            self.session.praise(node);
            // Either this was the last move, or the last one took what it offered.
            let last = self.session.current();
            let recent = node == last || self.session.game().parent(last) == Some(node);
            if recent && self.session.is_at_end() {
                self.hear(Sound::Brilliant);
            }
        }
    }

    /// How many candidate moves to look at. Those that nobody will see only cost
    /// strength.
    fn lines(&self) -> usize {
        if self.is_hidden() { 1 } else { self.settings.lines }
    }

    /// Plays the best move found so far, or lets the engine find one first.
    fn play_best_move(&mut self) {
        match self.report().and_then(Report::best).map(|best| best.mv) {
            Some(mv) => self.play_recommended(mv),
            None => self.wishes = Wishes { play: true, ..Wishes::default() },
        }
    }

    fn play_recommended(&mut self, mv: Move) {
        self.finish_edit();
        self.play(mv);
    }

    fn start_analysis(&mut self) {
        self.wishes = Wishes { analyse: true, ..Wishes::default() };
        // Start again even if this is what the engine was doing before.
        self.task = None;
    }

    fn stop_analysis(&mut self) {
        self.wishes = Wishes { pause: true, ..Wishes::default() };
    }

    fn engine_part(&mut self, ui: &mut Ui) {
        let about_to_play = self.task.as_ref().is_some_and(|task| task.play.is_some());
        let its_turn = self.engine_to_move();
        let turn = match about_to_play {
            _ if !its_turn => Turn::Other,
            true => Turn::Engine,
            false => Turn::EngineOnRequest,
        };
        let view = EngineView {
            report: self.report(),
            status: self.analyzer.status(),
            outcome: self.session.outcome(),
            available: self.subject.is_some(),
            color: self.session.setup().turn,
            brief: self.is_brief().then_some(turn),
            shown: self.settings.shown_now(),
            lines: self.settings.lines,
            pointing: self.pointing,
            brilliant: self.settings.brilliant,
        };
        match view.show(ui) {
            Some(EngineAction::Start) => self.start_analysis(),
            Some(EngineAction::Stop) => self.stop_analysis(),
            Some(EngineAction::PlayBest) => self.play_best_move(),
            Some(EngineAction::Play(mv)) => self.play_recommended(mv),
            Some(EngineAction::Preview(mv)) => self.preview = Some(mv),
            Some(EngineAction::Brilliant(on)) => self.settings.brilliant = on,
            Some(EngineAction::Show(sides)) => {
                *self.settings.shown_now_mut() = sides;
                self.pointing = false;
            }
            None => {}
        }
    }

    /// The arrow on the board: the best move, or the one under the pointer. If the
    /// best move is hidden, it is the move that the engine has just played by itself.
    pub fn arrow(&self) -> Option<Arrow> {
        // While pieces are being placed, an arrow would only be in the way.
        if !self.settings.show_arrows || self.session.is_editing() {
            return None;
        }
        let arrow = |mv: Move, color: Color32, weight: f32, played: bool| Arrow {
            from: mv.from(),
            to: mv.to(),
            color,
            weight,
            played,
        };
        let color = |index: usize, brilliant: bool| match index {
            0 if brilliant => theme::BRILLIANT,
            _ => theme::line_color(index),
        };
        if let Some(mv) = self.missed {
            return Some(arrow(mv, color(0, false), 1.0, false));
        }
        if self.is_hidden() {
            let mv = self.session.last_move()?;
            let piece = self.session.setup().get(mv.to())?;
            let by_engine =
                self.settings.auto_respond && self.settings.engine_side.plays(piece.color());
            let color = color(0, self.session.is_brilliant());
            return by_engine.then(|| arrow(mv, color, 0.8, true));
        }
        let report = self.report()?;
        let mut moves = report.candidates.iter().map(|candidate| candidate.mv);
        let pointed_at = moves.position(|mv| Some(mv) == self.preview).unwrap_or(0);
        let mv = report.candidates.get(pointed_at)?.mv;
        Some(arrow(mv, color(pointed_at, report.is_brilliant()), 1.0, false))
    }

    /// Takes back the last move or another change. The engine's reply goes together
    /// with the move before it. Otherwise it would just play it again.
    fn undo(&mut self) {
        let was_move = self.session.undoes_move();
        if self.session.undo() {
            self.hear(Sound::Move);
            if was_move && self.session.undoes_move() && self.is_reply() {
                self.session.undo();
            }
        }
        self.board.reset_interaction();
        self.follow_move = true;
    }

    fn redo(&mut self) {
        let was_move = self.session.redoes_move();
        if self.session.redo() {
            self.hear(Sound::Move);
            if was_move && self.session.redoes_move() && self.is_reply() {
                self.session.redo();
            }
        }
        self.board.reset_interaction();
        self.follow_move = true;
    }

    /// When a move was taken back or brought back: does the engine's reply belong to
    /// it?
    fn is_reply(&self) -> bool {
        self.settings.engine_side != EngineSide::Both && self.engine_to_move()
    }

    fn handle_board(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Play(mv) => self.play(mv),
            // Saying so once is enough.
            Action::Refused if self.editor_explained => {}
            Action::Refused => {
                self.editor_explained = true;
                let text = "That is not a legal move. With \"Edit board\" you can put any piece \
                            anywhere.";
                self.notify(ctx, text, NoticeKind::Hint);
            }
            Action::Place(sq, piece) => {
                self.session.edit_place(sq, piece);
                self.hear(Sound::Move);
            }
            Action::Relocate(from, to) => {
                self.session.edit_move(from, to);
                self.hear(Sound::Move);
            }
            Action::Browse(moves) => self.navigate(|session| {
                for _ in 0..moves.abs() {
                    if moves > 0 { session.next() } else { session.previous() }
                }
            }),
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Files dropped onto the window.
        let dropped =
            ctx.input(|i| i.raw.dropped_files.first().map(|file| file.path().to_path_buf()));
        if let Some(path) = dropped {
            self.open_path(ctx, &path);
        }
        if self.settings_open || self.picker.is_some() || ctx.egui_wants_keyboard_input() {
            return;
        }

        let command = Modifiers::COMMAND;
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let pressed = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        if pressed(shift, Key::Z) || pressed(command, Key::Y) {
            self.redo();
        } else if pressed(command, Key::Z) {
            self.undo();
        }
        if pressed(command, Key::N) {
            self.new_game();
        }
        if pressed(Modifiers::NONE, Key::ArrowLeft) {
            self.navigate(Session::previous);
        }
        if pressed(Modifiers::NONE, Key::ArrowRight) {
            self.navigate(Session::next);
        }
        if pressed(Modifiers::NONE, Key::ArrowUp) || pressed(Modifiers::NONE, Key::Home) {
            self.navigate(Session::first);
        }
        if pressed(Modifiers::NONE, Key::ArrowDown) || pressed(Modifiers::NONE, Key::End) {
            self.navigate(Session::last);
        }
        if pressed(Modifiers::NONE, Key::F) {
            self.settings.flipped = !self.settings.flipped;
        }
        if pressed(Modifiers::NONE, Key::E) {
            self.toggle_editor();
        }
        // These two only do what a button on the screen does.
        if !self.is_quiet() && pressed(Modifiers::NONE, Key::A) {
            if self.analyzer.is_running() { self.stop_analysis() } else { self.start_analysis() }
        }
        // Space also presses focused buttons, which must not do both.
        let focused = ctx.memory(|m| m.focused().is_some());
        let shown = self.subject.is_some() && !self.session.is_editing() && !self.is_quiet();
        if shown && !focused && pressed(Modifiers::NONE, Key::Space) {
            self.play_best_move();
        }

        let (pasted, copied) = ctx.input(|i| {
            let pasted = i.events.iter().find_map(|e| match e {
                egui::Event::Paste(text) => Some(text.clone()),
                _ => None,
            });
            (pasted, i.events.iter().any(|e| matches!(e, egui::Event::Copy)))
        });
        if let Some(text) = pasted {
            self.load_text(ctx, &text);
        }
        if copied {
            self.copy_fen(ctx);
        }
    }

    fn new_game(&mut self) {
        self.leave_editor();
        self.session.new_game();
        self.follow_move = true;
        self.hear(Sound::Start);
    }

    // ----- panels ----------------------------------------------------------

    /// What concerns the game as a whole, and the settings.
    fn toolbar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // Macs have a key of their own for this.
        let with_key = |text: &str, key: Key| {
            let shortcut = KeyboardShortcut::new(Modifiers::COMMAND, key);
            format!("{text} ({})", ctx.format_shortcut(&shortcut))
        };
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let (square, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
            icon::paint(ui, square);
            ui.add_space(4.0);
            ui.label(RichText::new("Ferrum").font(theme::bold(17.0)).color(theme::ACCENT));
            ui.add_space(12.0);
            if flat_button(ui, icons::ARROWS_COUNTER_CLOCKWISE, "Reset", true)
                .on_hover_text(with_key("Put all pieces back and start again", Key::N))
                .clicked()
            {
                self.new_game();
            }
            if flat_button(ui, icons::ARROW_U_UP_LEFT, "Undo", self.session.can_undo())
                .on_hover_text(with_key(
                    "Take the last move back, as if it had never been played",
                    Key::Z,
                ))
                .clicked()
            {
                self.undo();
            }
            if flat_button(ui, icons::ARROW_U_UP_RIGHT, "Redo", self.session.can_redo())
                .on_hover_text(with_key("Bring back what was taken back", Key::Y))
                .clicked()
            {
                self.redo();
            }
            if flat_button(ui, icons::COPY, "Copy FEN", true)
                .on_hover_text(with_key("Copy the position on the board as text", Key::C))
                .clicked()
            {
                self.copy_fen(&ctx);
            }
            if flat_button(ui, icons::COPY, "Copy PGN", true)
                .on_hover_text("Copy the moves of the game as text")
                .clicked()
            {
                self.copy_pgn(&ctx);
            }
            if flat_button(ui, icons::CLIPBOARD_TEXT, "Paste", true)
                .on_hover_text(with_key(
                    "Load a position (FEN) or game (PGN) that you copied",
                    Key::V,
                ))
                .clicked()
            {
                ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if flat_button(ui, icons::GEAR_SIX, "Settings", true).clicked() {
                    self.settings_open = true;
                }
            });
        });
    }

    /// The position in the editor as text, which can also be typed into.
    fn fen_field(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            let label = ui.label(dim("FEN"));
            let id = egui::Id::unique("fen-text");
            // Follow the board, but never overwrite what is being typed.
            let typing = ui.memory(|m| m.has_focus(id));
            if !typing && self.fen_revision != Some(self.session.revision()) {
                self.fen_text = self.session.setup().to_fen();
                self.fen_revision = Some(self.session.revision());
            }
            let edit = egui::TextEdit::singleline(&mut self.fen_text)
                .id(id)
                .font(egui::TextStyle::Monospace)
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(8, 6));
            let response = ui.add(edit).labelled_by(label.id);
            if response.lost_focus() {
                let pressed = |key| ui.input(|i| i.key_pressed(key));
                let entered = pressed(Key::Enter);
                let text = self.fen_text.clone();
                // What was typed also counts if the next thing is a click somewhere else.
                let given_up = pressed(Key::Escape)
                    || text == self.session.setup().to_fen()
                    || (text.trim().is_empty() && !entered);
                if !given_up && !self.load_text(&ctx, &text) && entered {
                    // The text stays, so that the mistake can be corrected.
                    response.request_focus();
                } else {
                    // Show the position again in the next frame.
                    self.fen_revision = None;
                    ctx.request_repaint();
                }
            }
        });
    }

    fn notice_bar(&mut self, ui: &mut Ui) {
        let now = ui.input(|i| i.time);
        if self.notice.as_ref().is_some_and(|n| n.until <= now) {
            self.notice = None;
        }
        let Some(notice) = &self.notice else { return };
        ui.ctx().request_repaint_after_secs((notice.until - now) as f32 + 0.05);
        let (icon, color) = match notice.kind {
            NoticeKind::Success => (icons::CHECK_CIRCLE, theme::GOOD),
            NoticeKind::Hint => (icons::INFO, theme::WARNING),
            NoticeKind::Error => (icons::WARNING_CIRCLE, theme::ERROR),
        };
        let mut dismissed = false;
        egui::Area::new(egui::Id::unique("notice"))
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -12.0))
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                let frame = Frame::popup(ui.style()).inner_margin(Margin::symmetric(14, 10));
                let response = frame.show(ui, |ui| {
                    ui.set_max_width(560.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon).color(color).size(18.0));
                        ui.add(egui::Label::new(&notice.text).wrap());
                    });
                });
                dismissed = response.response.interact(egui::Sense::click()).clicked();
            });
        if dismissed {
            self.notice = None;
        }
    }

    /// The king that has been mated in the position on the board.
    fn mated_king(&self) -> Option<Square> {
        let Some(Outcome::Checkmate { winner }) = self.session.outcome() else { return None };
        self.king(!winner)
    }

    fn king(&self, color: Color) -> Option<Square> {
        let king = Piece::new(color, PieceType::King);
        self.session.setup().squares_of(king).into_iter().next()
    }

    /// The moves to comment on, latest first. That is the last one. But if the engine
    /// has played it by itself, the one before is of more interest: the engine should
    /// not wipe away what the review says about the other side's move.
    fn commented_moves(&self) -> Vec<NodeId> {
        let game = self.session.game();
        let is_move = |id: &NodeId| game.node(*id).played().is_some();
        let Some(last) = Some(self.session.current()).filter(is_move) else { return Vec::new() };
        let Some(before) = game.parent(last) else { return vec![last] };
        let mover = game.node(before).setup.turn;
        let answered = self.settings.auto_respond
            && self.settings.engine_side != EngineSide::Both
            && self.settings.engine_side.plays(mover);
        [last].into_iter().chain(Some(before).filter(|id| answered && is_move(id))).collect()
    }

    /// The mark for how good a move was, on the piece that has moved. The engine's own
    /// moves only get one if there is something remarkable about them.
    fn badge(&self, id: NodeId, only_if_remarkable: bool) -> Option<Badge> {
        let node = self.session.game().node(id);
        let square = node.played()?.to();
        let verdict = match self.reviewer.summary().judgements.get(&id) {
            Some(judgement) => judgement.verdict,
            None => node.nags.contains(&pgn::BRILLIANT).then_some(Verdict::Brilliant)?,
        };
        let worth_it = !only_if_remarkable || verdict.stands_out();
        worth_it.then(|| Badge { square, sign: verdict.mark(), color: verdict.color() })
    }

    /// The colour of the last move's squares, if it was a remarkable one.
    fn last_move_color(&self) -> Option<Color32> {
        self.badge(self.session.current(), true).map(|badge| badge.color)
    }

    /// Marks on the squares: how good the last moves were, who has won and who has lost.
    fn badges(&self) -> Vec<Badge> {
        let moves = self.commented_moves();
        let taken = moves.first().and_then(|id| self.session.game().node(*id).played());
        let marks = moves.iter().enumerate().filter_map(|(i, id)| {
            let badge = self.badge(*id, i == 0 && moves.len() > 1)?;
            // The engine may have captured the piece.
            (i == 0 || taken.is_none_or(|mv| mv.to() != badge.square)).then_some(badge)
        });
        let king = |color, text, fill| {
            let sign = Sign::Text(text);
            self.king(color).map(|square| Badge { square, sign, color: fill })
        };
        let kings = match self.session.outcome() {
            Some(Outcome::Checkmate { winner }) => {
                let crown = king(winner, icons::CROWN_SIMPLE, theme::GOLD);
                [king(!winner, "#", theme::DEFEAT), crown]
            }
            Some(_) => Color::ALL.map(|color| king(color, "½", theme::TEXT_FAINT)),
            None => [None, None],
        };
        marks.chain(kings.into_iter().flatten()).collect()
    }

    /// Directly below the board stands what concerns the board: whose turn it
    /// is, and the buttons for flipping and editing.
    fn board_bar(&mut self, ui: &mut Ui) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let editing = self.session.is_editing();
            if toggle_button(ui, icons::PENCIL_SIMPLE, "Edit board", editing)
                .on_hover_text("Put any piece on any square (E)")
                .clicked()
            {
                self.toggle_editor();
            }
            if flat_button(ui, icons::ARROWS_DOWN_UP, "Flip board", true)
                .on_hover_text("Look at the board from the other side (F)")
                .clicked()
            {
                self.settings.flipped = !self.settings.flipped;
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let turn = self.session.setup().turn;
                let (dot, _) = ui.allocate_exact_size(vec2(15.0, 28.0), egui::Sense::hover());
                let white = turn == Color::White;
                let fill = if white { Color32::WHITE } else { Color32::from_rgb(12, 13, 16) };
                let stroke = Stroke::new(1.5, theme::TEXT_FAINT);
                ui.painter().circle(dot.center(), 6.5, fill, stroke);
                let (text, color) = match self.session.outcome() {
                    Some(Outcome::Checkmate { .. }) => ("Checkmate".into(), theme::ACCENT),
                    Some(_) => ("Draw".into(), theme::ACCENT),
                    None => (format!("{} to move", turn.name()), theme::TEXT),
                };
                let text = RichText::new(text).font(theme::medium(14.0)).color(color);
                ui.add(egui::Label::new(text).truncate());
            });
        });
    }

    fn history(&mut self, ui: &mut Ui) {
        let mut action = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let back = self.session.can_go_back();
            let forward = self.session.can_go_forward();
            let step = |ui: &mut Ui, icon, label, possible| {
                icon_button(ui, icon, label, possible, 46.0).clicked()
            };
            if step(ui, icons::SKIP_BACK, "First position", back) {
                self.navigate(Session::first);
            }
            if step(ui, icons::CARET_LEFT, "Previous move", back) {
                self.navigate(Session::previous);
            }
            if step(ui, icons::CARET_RIGHT, "Next move", forward) {
                self.navigate(Session::next);
            }
            if step(ui, icons::SKIP_FORWARD, "Latest position", forward) {
                self.navigate(Session::last);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.checkbox(&mut self.settings.review, "Game review").on_hover_text(
                    "Judges every move as soon as it is played, no matter who plays it, and shows \
                     the course of the game.",
                );
            });
        });
        if self.settings.review {
            let summary = self.reviewer.summary();
            let about = self.commented_moves().last().copied();
            let show = |ui: &mut Ui| review_panel::show(ui, summary, &self.session, about);
            match ui.scope(show).inner {
                Some(ReviewAction::Show(node)) => self.navigate(|session| session.go_to(node)),
                Some(ReviewAction::PointAt(mv)) => self.missed = Some(mv),
                None => {}
            }
        }
        if let Some(title) = moves_panel::title(self.session.game()) {
            ui.add(egui::Label::new(RichText::new(title).font(theme::medium(13.5))).truncate());
        }
        let follow = std::mem::take(&mut self.follow_move);
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(ui.available_width() - 8.0);
            let judgements = &self.reviewer.summary().judgements;
            action = MoveList::new(&self.session, judgements, follow).show(ui);
        });
        match action {
            Some(MoveListAction::Show(node)) => self.navigate(|s| s.go_to(node)),
            Some(MoveListAction::Delete(node)) => {
                self.session.delete_from(node);
                self.board.reset_interaction();
            }
            None => {}
        }
    }

    fn side_panel(&mut self, ui: &mut Ui) {
        // In a small window, the moves need the space more than the gaps do.
        ui.spacing_mut().item_spacing.y = if ui.available_height() < 640.0 { 5.0 } else { 10.0 };
        self.preview = None;
        self.missed = None;
        self.pointing |= ui.input(|i| i.pointer.delta() != Vec2::ZERO);
        if self.session.is_editing() {
            let footer = Panel::bottom("editor-footer")
                .show_separator_line(false)
                .frame(Frame::new().inner_margin(Margin { top: 10, ..Margin::ZERO }))
                .show(ui, |ui| editor_panel::footer(ui, &self.session));
            let mut action = footer.inner;
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let tool = &mut self.tool;
                let chosen = editor_panel::show(ui, &mut self.session, tool, &self.textures);
                action = chosen.or(action);
                self.fen_field(ui);
            });
            match action {
                Some(EditorAction::PickUp(piece)) => self.board.pick_up(piece),
                Some(EditorAction::Finish) => self.finish_edit(),
                Some(EditorAction::Cancel) => self.cancel_edit(),
                None => {}
            }
            return;
        }
        if self.session.position().is_ok() {
            self.engine_part(ui);
        } else {
            ui.label(RichText::new("This position cannot be analysed").font(theme::medium(14.5)));
            editor_panel::validity(ui, &self.session);
        }
        divider(ui);
        let responded_before = self.settings.auto_respond;
        play_panel::show(ui, &mut self.settings);
        if self.settings.auto_respond && !responded_before {
            // It starts at once, even if the analysis had been stopped.
            self.wishes = Wishes::default();
            self.hear(Sound::Start);
        }
        divider(ui);
        self.history(ui);
    }

    fn board_area(&mut self, ui: &mut Ui) {
        let checks = self.session.kings_in_check();
        let moves_from = |sq: Square| self.session.moves_from(sq);
        let arrow = self.arrow();
        // The squares of the best move are tinted as well. Those of a move that
        // was played are marked anyway.
        let hints: Vec<(Square, Color32)> = match arrow {
            Some(best) if !best.played => vec![(best.from, best.color), (best.to, best.color)],
            _ => Vec::new(),
        };
        let badges = self.badges();
        let board = Board {
            setup: self.session.setup(),
            flipped: self.settings.flipped,
            style: self.settings.board_style,
            piece_set: self.settings.piece_set,
            coordinates: self.settings.coordinates,
            animate: self.settings.animations,
            last_move: self.session.last_move(),
            last_move_color: self.last_move_color(),
            checks: &checks,
            mated: self.mated_king(),
            badges: &badges,
            hints: &hints,
            arrow,
            show_targets: self.settings.show_targets,
            tool: self.tool,
            moves_from: &moves_from,
        };
        // The evaluation bar stands to the left of the board, a line with
        // buttons below it, and all of them are centred together.
        const GAP: f32 = 10.0;
        const LEFT: f32 = EVAL_BAR_WIDTH + GAP;
        const BELOW: f32 = GAP + BOARD_BAR_HEIGHT;
        let area = ui.available_rect_before_wrap();
        let side = (area.height() - BELOW).min(area.width() - LEFT).max(80.0);
        let all = Rect::from_center_size(area.center(), vec2(side + LEFT, side + BELOW));
        let rect = Rect::from_min_size(all.min + vec2(LEFT, 0.0), Vec2::splat(side));
        let action = board.show(ui, rect, &mut self.board, &mut self.textures);
        // The board uses whole pixels per square and can be a little smaller.
        let board = self.board.rect().unwrap_or(rect);
        let size = vec2(EVAL_BAR_WIDTH, board.height());
        let bar = Rect::from_min_size(board.min - vec2(LEFT, 0.0), size);
        self.eval_bar.show(ui, bar, self.settings.flipped);
        let size = vec2(board.width() + LEFT, BOARD_BAR_HEIGHT);
        let below = Rect::from_min_size(bar.left_bottom() + vec2(0.0, GAP), size);
        ui.scope_builder(UiBuilder::new().max_rect(below), |ui| self.board_bar(ui));
        if let Some(action) = action {
            self.handle_board(ui.ctx(), action);
        }
    }

    // ----- settings --------------------------------------------------------

    /// Remembers size and state of the window for the next start, and avoids
    /// that parts of it are hidden on a small screen.
    fn track_window(&mut self, ctx: &egui::Context) {
        let (now, info) = ctx.input(|i| (i.time, i.viewport().clone()));
        let maximized = info.maximized.unwrap_or(false);
        if info.minimized == Some(true) || info.fullscreen == Some(true) {
            return;
        }
        let size = ctx.content_rect().size() * ctx.zoom_factor();
        // On Wayland, the screen is not known from the beginning.
        if !self.screen_checked
            && let Some(screen) = info.monitor_size
        {
            self.screen_checked = true;
            if !maximized && (size.x > screen.x || size.y + SYSTEM_BARS > screen.y) {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
            }
        }
        // The current move should not slip out of view when there is less space.
        self.follow_move |= self.window.is_some_and(|(before, ..)| before != size);
        // While a window is being resized or maximised, size and state do not
        // necessarily belong together.
        let since = match self.window {
            Some((s, m, since)) if s == size && m == maximized => since,
            _ => now,
        };
        self.window = Some((size, maximized, since));
        const SETTLED: f64 = 0.5;
        if now - since < SETTLED {
            ctx.request_repaint_after_secs((SETTLED - (now - since)) as f32 + 0.01);
            return;
        }
        self.settings.maximized = maximized;
        if !maximized {
            self.settings.window = size.into();
        }
    }

    /// Writes changed settings shortly after the last change.
    fn store_settings(&mut self, ctx: &egui::Context) {
        self.settings.sanitize();
        if self.settings == self.stored_settings {
            self.store_at = None;
            return;
        }
        let now = ctx.input(|i| i.time);
        let at = *self.store_at.get_or_insert(now + 0.8);
        if now >= at {
            self.store_at = None;
            self.write_settings(ctx);
        } else {
            ctx.request_repaint_after_secs((at - now) as f32 + 0.01);
        }
    }

    fn write_settings(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.storage.settings.clone()
            && let Err(error) = self.settings.save(&path)
        {
            self.notify(
                ctx,
                format!("The settings could not be saved: {error}"),
                NoticeKind::Error,
            );
        }
        self.stored_settings = self.settings.clone();
    }

    /// Writes the game a moment after each change, for the next start.
    fn autosave(&mut self, ctx: &egui::Context) {
        // What the review finds out alone is not worth writing it at once.
        if self.session.changes() == self.autosaved.0 || self.storage.autosave.is_none() {
            return;
        }
        let now = ctx.input(|i| i.time);
        let at = *self.autosave_at.get_or_insert(now + 1.0);
        if now >= at {
            self.autosave_at = None;
            if let Err(error) = self.write_autosave() {
                self.notify(
                    ctx,
                    format!("The game could not be remembered: {error}"),
                    NoticeKind::Error,
                );
            }
        } else {
            ctx.request_repaint_after_secs((at - now) as f32 + 0.01);
        }
    }

    fn write_autosave(&mut self) -> std::io::Result<()> {
        // A failure is reported once, not after every frame.
        self.autosaved = (self.session.changes(), self.reviewer.learnt());
        let Some(path) = &self.storage.autosave else { return Ok(()) };
        let opinions = self.reviewer.opinions(self.session.game());
        Autosave::new(&self.session, &opinions).save(path)
    }
}

impl eframe::App for FerrumApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let revision = self.session.revision();
        self.session.take_turns(self.settings.auto_respond);
        self.handle_shortcuts(&ctx);
        self.follow_session();

        let bar = |fill, x, y| Frame::new().fill(fill).inner_margin(Margin::symmetric(x, y));
        Panel::top("toolbar")
            .exact_size(42.0)
            .frame(bar(theme::PANEL, 16, 6))
            .show(ui, |ui| self.toolbar(ui));
        self.catch_up();
        let width = SIDE_PANEL_WIDTH.min(ui.available_width() * 0.45);
        Panel::right("side")
            .exact_size(width)
            .resizable(false)
            .frame(bar(theme::PANEL, 14, 12))
            .show(ui, |ui| self.side_panel(ui));
        self.catch_up();
        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(theme::BACKGROUND)
                    .inner_margin(Margin::symmetric(16, 10))
                    .corner_radius(CornerRadius::ZERO),
            )
            .show(ui, |ui| self.board_area(ui));

        if self.settings_open {
            let response = dialogs::settings(&ctx, &mut self.settings, &mut self.previews);
            self.settings_open = response.open;
            if response.try_sound {
                self.hear(Sound::Move);
            }
        }
        if let Some(mut picker) = self.picker.take() {
            match picker.show(&ctx) {
                PickerResult::Open => self.picker = Some(picker),
                PickerResult::Cancelled => {}
                PickerResult::Chosen(index) => {
                    if let Some(game) = pgn::split(picker.text()).get(index) {
                        self.load_game(&ctx, game);
                    }
                }
            }
        }
        self.catch_up();
        self.notice_bar(ui);
        self.track_window(&ctx);
        self.store_settings(&ctx);
        self.autosave(&ctx);
        if self.session.revision() != revision {
            // Panels drawn before the change still show the old position.
            ctx.request_repaint();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Nobody is left to read an error message.
        if self.settings != self.stored_settings
            && let Some(path) = &self.storage.settings
        {
            let _ = self.settings.save(path);
        }
        if (self.session.changes(), self.reviewer.learnt()) != self.autosaved {
            let _ = self.write_autosave();
        }
    }
}
