//! The document behind the window: the game, the current position, the position
//! editor and undo. Knows nothing about drawing.
//!
//! The game is always one straight line. Whoever goes back and plays something else
//! replaces what came after, and undo brings it back.

use ferrum_core::{
    CastlingRights, Color, Game, Move, Node, NodeId, NodeKind, Outcome, Piece, PieceType, Position,
    Problem, Setup, Square, pgn,
};

/// Undo history is bounded so that a long session cannot grow without limit.
const MAX_UNDO: usize = 300;

#[derive(Clone)]
struct Snapshot {
    game: Game,
    current: NodeId,
}

/// The working copy of the position editor.
#[derive(Clone)]
pub struct Editor {
    pub setup: Setup,
    undo: Vec<Setup>,
    redo: Vec<Setup>,
}

#[derive(Default)]
pub struct Session {
    game: Game,
    current: NodeId,
    /// The sides have to alternate, as in a game against somebody. Otherwise
    /// either colour may move at any time.
    taking_turns: bool,
    editor: Option<Editor>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Changes whenever a different board may be on display.
    revision: u64,
    /// Changes with the game itself.
    edit_count: u64,
}

/// Has somebody judged this move, with one of the signs from `!` to `?!`?
pub fn has_verdict(node: &Node) -> bool {
    node.nags.iter().any(|nag| (1..=6).contains(nag))
}

/// Is `after` the same game as `before` with one more move at the end, and perhaps a pass
/// in front of it?
fn is_one_move(before: &Game, after: &Game) -> bool {
    let line = |game: &Game| game.path(game.line_end(Game::ROOT));
    let (old, new) = (line(before), line(after));
    let more = new.len().saturating_sub(old.len());
    let same = |(a, b): (&NodeId, &NodeId)| before.node(*a).setup == after.node(*b).setup;
    let last = new.last().is_some_and(|id| after.node(*id).played().is_some());
    matches!(more, 1 | 2) && last && old.iter().zip(&new).all(same)
}

impl Session {
    // ----- state -----------------------------------------------------------

    pub fn game(&self) -> &Game {
        &self.game
    }

    pub fn current(&self) -> NodeId {
        self.current
    }

    /// Decides whether the sides have to alternate.
    pub fn take_turns(&mut self, on: bool) {
        self.taking_turns = on;
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Grows with everything that is worth remembering for the next start.
    pub fn changes(&self) -> u64 {
        self.revision + self.edit_count
    }

    /// The board on display: the editor's working copy or the current node.
    pub fn setup(&self) -> &Setup {
        match &self.editor {
            Some(editor) => &editor.setup,
            None => &self.game.node(self.current).setup,
        }
    }

    pub fn position(&self) -> Result<Position, Vec<Problem>> {
        Position::from_setup(self.setup())
    }

    /// Hashes of earlier positions that may be repeated, for the engine.
    pub fn history(&self) -> Vec<u64> {
        if self.editor.is_some() { Vec::new() } else { self.game.repeatable_hashes(self.current) }
    }

    pub fn outcome(&self) -> Option<Outcome> {
        if self.editor.is_some() {
            self.position().ok()?.outcome()
        } else {
            self.game.outcome(self.current)
        }
    }

    /// Origin and destination of the move that led to the current position.
    pub fn last_move(&self) -> Option<Move> {
        if self.editor.is_some() { None } else { self.game.node(self.current).played() }
    }

    /// Kings that are in check on the displayed board, legal or not.
    pub fn kings_in_check(&self) -> Vec<Square> {
        let setup = self.setup();
        let kings = |color| setup.squares_of(Piece::new(color, PieceType::King)).into_iter();
        Color::ALL
            .into_iter()
            .flat_map(|color| kings(color).filter(move |sq| setup.is_attacked(*sq, !color)))
            .collect()
    }

    // ----- playing moves ---------------------------------------------------

    /// Legal moves of the piece on `from`. Normally that works for both colours
    /// at any time, when taking turns only for the side to move.
    pub fn moves_from(&self, from: Square) -> Vec<Move> {
        let (Ok(pos), Some(piece)) = (self.position(), self.setup().get(from)) else {
            return Vec::new();
        };
        if self.editor.is_some() || (self.taking_turns && piece.color() != pos.turn()) {
            return Vec::new();
        }
        let pos = pos.with_turn(piece.color());
        pos.legal_moves().iter().copied().filter(|mv| mv.from() == from).collect()
    }

    /// Plays a move returned by [`Session::moves_from`].
    pub fn play(&mut self, mv: Move) -> bool {
        let Some(piece) = self.setup().get(mv.from()) else { return false };
        if !self.moves_from(mv.from()).contains(&mv) {
            return false;
        }
        let snapshot = self.snapshot();
        let nodes_before = self.game.reachable().len();
        let Some(node) = self.game.add_move_by(self.current, piece.color(), mv) else {
            return false;
        };
        // Playing the move that comes next anyway is navigation, not a change.
        if self.game.reachable().len() == nodes_before {
            self.show(node);
        } else {
            self.push_undo(snapshot);
            let node = self.game.keep_only_line(node);
            self.game.result = "*".into();
            self.show(node);
        }
        true
    }

    /// The position in which the last move was played, if there was one.
    pub fn before(&self) -> Option<Position> {
        self.last_move()?;
        let parent = self.game.parent(self.current)?;
        Position::from_setup(&self.game.node(parent).setup).ok()
    }

    /// Marks a move as brilliant, unless somebody has judged it already.
    pub fn praise(&mut self, id: NodeId) {
        let node = self.game.node(id);
        if node.played().is_some() && !has_verdict(node) {
            self.game.node_mut(id).nags.push(pgn::BRILLIANT);
            self.edit_count += 1;
        }
    }

    /// Whether the last move is marked as brilliant.
    pub fn is_brilliant(&self) -> bool {
        self.last_move().is_some() && self.game.node(self.current).nags.contains(&pgn::BRILLIANT)
    }

    // ----- navigation ------------------------------------------------------

    fn show(&mut self, node: NodeId) {
        self.current = node;
        self.revision += 1;
    }

    /// Shows any position of the game. Leaves the editor, dropping its changes.
    pub fn go_to(&mut self, node: NodeId) {
        self.editor = None;
        self.show(node);
    }

    /// The node reached by stepping back once. Passes inserted for moves out of
    /// turn are skipped, as the board looks the same on both sides of them.
    fn previous_node(&self) -> Option<NodeId> {
        let parent = self.game.parent(self.current)?;
        match self.game.node(parent).kind {
            NodeKind::Null => self.game.parent(parent),
            _ => Some(parent),
        }
    }

    fn next_node(&self) -> Option<NodeId> {
        let next = self.game.next(self.current)?;
        match self.game.node(next).kind {
            NodeKind::Null => self.game.next(next).or(Some(next)),
            _ => Some(next),
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.previous_node().is_some()
    }

    /// The displayed position is the latest one.
    pub fn is_at_end(&self) -> bool {
        self.game.node(self.current).children.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        self.next_node().is_some()
    }

    pub fn previous(&mut self) {
        if let Some(node) = self.previous_node() {
            self.go_to(node);
        }
    }

    pub fn next(&mut self) {
        if let Some(node) = self.next_node() {
            self.go_to(node);
        }
    }

    pub fn first(&mut self) {
        if self.can_go_back() {
            self.go_to(Game::ROOT);
        }
    }

    /// Jumps to the end of the game.
    pub fn last(&mut self) {
        if self.can_go_forward() {
            self.go_to(self.game.line_end(self.current));
        }
    }

    // ----- undo ------------------------------------------------------------

    fn snapshot(&self) -> Snapshot {
        Snapshot { game: self.game.clone(), current: self.current }
    }

    fn push_undo(&mut self, snapshot: Snapshot) {
        self.edit_count += 1;
        self.redo.clear();
        self.undo.push(snapshot);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
    }

    /// Puts a snapshot in place and returns the state before.
    fn swap(&mut self, other: Snapshot) -> Snapshot {
        self.edit_count += 1;
        Snapshot {
            game: std::mem::replace(&mut self.game, other.game),
            current: std::mem::replace(&mut self.current, other.current),
        }
    }

    pub fn can_undo(&self) -> bool {
        match &self.editor {
            Some(editor) => !editor.undo.is_empty(),
            None => !self.undo.is_empty() || !self.game.is_blank(),
        }
    }

    pub fn can_redo(&self) -> bool {
        match &self.editor {
            Some(editor) => !editor.redo.is_empty(),
            None => !self.redo.is_empty(),
        }
    }

    /// Takes back the last change: a move, a board edit, a deletion or even
    /// starting or loading another game. Of a game from an earlier run of the
    /// application, it takes back the moves.
    pub fn undo(&mut self) -> bool {
        self.revision += 1;
        if let Some(editor) = &mut self.editor {
            let Some(setup) = editor.undo.pop() else { return false };
            editor.redo.push(std::mem::replace(&mut editor.setup, setup));
            return true;
        }
        let Some(previous) = self.undo.pop().or_else(|| self.without_last_move()) else {
            return false;
        };
        let now = self.swap(previous);
        self.redo.push(now);
        true
    }

    fn without_last_move(&self) -> Option<Snapshot> {
        let mut game = self.game.clone();
        let current = game.remove_with_pass(game.line_end(Game::ROOT))?;
        game.result = "*".into();
        Some(Snapshot { game, current })
    }

    /// Would [`Session::undo`] take back a move, and not something else?
    pub fn undoes_move(&self) -> bool {
        match self.undo.last() {
            Some(before) => is_one_move(&before.game, &self.game),
            None => !self.game.is_blank(),
        }
    }

    /// Would [`Session::redo`] bring back a move, and not something else?
    pub fn redoes_move(&self) -> bool {
        self.redo.last().is_some_and(|after| is_one_move(&self.game, &after.game))
    }

    pub fn redo(&mut self) -> bool {
        self.revision += 1;
        if let Some(editor) = &mut self.editor {
            let Some(setup) = editor.redo.pop() else { return false };
            editor.undo.push(std::mem::replace(&mut editor.setup, setup));
            return true;
        }
        let Some(next) = self.redo.pop() else { return false };
        let now = self.swap(next);
        self.undo.push(now);
        true
    }

    // ----- changing the game -----------------------------------------------

    /// Replaces everything with another game. Can be undone, and so can what was
    /// changed in the editor until then.
    pub fn load(&mut self, game: Game, show: NodeId) {
        self.finish_edit();
        let snapshot = self.snapshot();
        self.push_undo(snapshot);
        self.resume(game, show);
    }

    /// Continues with a game from an earlier run of the application. Of a game with
    /// variations, only the line with the position on display is kept.
    pub fn resume(&mut self, mut game: Game, show: NodeId) {
        let show = game.keep_only_line(show);
        self.game = game;
        self.go_to(show);
    }

    /// Starts over from the normal starting position.
    pub fn new_game(&mut self) {
        self.load(Game::default(), Game::ROOT);
    }

    /// Starts over from any board, legal or not.
    pub fn load_setup(&mut self, setup: Setup) {
        self.load(Game::new(setup), Game::ROOT);
    }

    /// Deletes a move and everything after it.
    pub fn delete_from(&mut self, node: NodeId) {
        let snapshot = self.snapshot();
        let was_inside = self.game.is_ancestor(node, self.current);
        let Some(parent) = self.game.remove_with_pass(node) else { return };
        self.game.result = "*".into();
        self.push_undo(snapshot);
        if was_inside {
            self.go_to(parent);
        }
    }

    // ----- the position editor ---------------------------------------------

    pub fn is_editing(&self) -> bool {
        self.editor.is_some()
    }

    pub fn begin_edit(&mut self) {
        if self.editor.is_none() {
            let setup = self.setup().clone();
            self.editor = Some(Editor { setup, undo: Vec::new(), redo: Vec::new() });
        }
    }

    /// Replaces the working copy.
    pub fn edit_all(&mut self, setup: Setup) {
        let Some(editor) = &mut self.editor else { return };
        if editor.setup != setup {
            editor.undo.push(std::mem::replace(&mut editor.setup, setup));
            editor.redo.clear();
            self.revision += 1;
        }
    }

    /// Applies a change by hand to the working copy. No chess rules are enforced.
    pub fn edit(&mut self, change: impl FnOnce(&mut Setup)) {
        let Some(editor) = &self.editor else { return };
        let mut setup = editor.setup.clone();
        change(&mut setup);
        if setup == editor.setup {
            return;
        }
        // Nobody knows how long ago the last capture was on such a board, unless it is
        // the same as in the beginning.
        let original = &self.game.node(self.current).setup;
        setup.halfmove_clock = original.halfmove_clock;
        if setup != *original {
            setup.halfmove_clock = 0;
        }
        self.edit_all(setup);
    }

    pub fn edit_place(&mut self, sq: Square, piece: Option<Piece>) {
        self.edit(|setup| setup.set(sq, piece));
    }

    /// Moves a piece to any square, replacing whatever is there.
    pub fn edit_move(&mut self, from: Square, to: Square) {
        self.edit(|setup| {
            if from != to {
                let piece = setup.board[from.idx()].take();
                setup.set(to, piece);
            }
        });
    }

    pub fn edit_clear(&mut self) {
        self.edit_all(Setup::empty());
    }

    pub fn edit_reset(&mut self) {
        self.edit_all(Setup::standard());
    }

    pub fn edit_castling(&mut self, right: CastlingRights, on: bool) {
        self.edit(|setup| setup.castling.set(right, on));
    }

    /// Leaves the editor and keeps the new board. The game up to there stays
    /// available in the history.
    pub fn finish_edit(&mut self) {
        let Some(editor) = self.editor.take() else { return };
        self.revision += 1;
        let node = self.game.node(self.current);
        if node.setup == editor.setup {
            return;
        }
        let snapshot = self.snapshot();
        if node.starts_segment() && node.children.is_empty() {
            self.game.replace_setup(self.current, editor.setup);
        } else {
            let edited = self.game.add_edit(self.current, editor.setup);
            self.current = self.game.keep_only_line(edited);
        }
        self.game.result = "*".into();
        self.push_undo(snapshot);
    }

    /// Leaves the editor and forgets its changes.
    pub fn cancel_edit(&mut self) {
        if self.editor.take().is_some() {
            self.revision += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sq(name: &str) -> Square {
        name.parse().unwrap()
    }

    fn play(session: &mut Session, moves: &str) {
        for uci in moves.split_whitespace() {
            let (from, to) = (sq(&uci[..2]), sq(&uci[2..4]));
            let mv = session.moves_from(from).into_iter().find(|m| m.to() == to);
            assert!(session.play(mv.unwrap_or_else(|| panic!("{uci} is not possible"))), "{uci}");
        }
    }

    fn line(session: &Session) -> String {
        let game = session.game();
        let path = game.path(session.current());
        path[1..].iter().map(|id| game.node(*id).san.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn either_side_may_move_any_time() {
        let mut s = Session::default();
        play(&mut s, "e2e4 d2d4 g1f3");
        assert_eq!(line(&s), "e4 -- d4 -- Nf3");
        assert!(s.position().is_ok());
        // Stepping back takes one visible move at a time.
        s.previous();
        assert_eq!(line(&s), "e4 -- d4");
        s.previous();
        assert_eq!(line(&s), "e4");
        s.next();
        assert_eq!(line(&s), "e4 -- d4");
        s.first();
        assert_eq!(s.current(), Game::ROOT);
        s.last();
        assert_eq!(line(&s), "e4 -- d4 -- Nf3");
    }

    #[test]
    fn black_may_start() {
        let mut s = Session::default();
        play(&mut s, "e7e5");
        assert_eq!(line(&s), "-- e5");
        assert_eq!(s.position().unwrap().turn(), Color::White);
    }

    #[test]
    fn the_sides_can_be_made_to_take_turns() {
        let mut s = Session::default();
        s.take_turns(true);
        assert!(s.moves_from(sq("e7")).is_empty());
        play(&mut s, "e2e4");
        assert!(s.moves_from(sq("d2")).is_empty());
        assert!(!s.moves_from(sq("e7")).is_empty());
    }

    #[test]
    fn undo_and_redo_restore_everything() {
        let mut s = Session::default();
        play(&mut s, "e2e4 e7e5 g1f3");
        assert!(s.undo());
        assert_eq!(line(&s), "e4 e5");
        assert!(s.game().next(s.current()).is_none(), "the move is gone, not just hidden");
        assert!(s.redo());
        assert_eq!(line(&s), "e4 e5 Nf3");
        // Starting another game is not the end of the old one either.
        s.new_game();
        assert_eq!(line(&s), "");
        s.undo();
        assert_eq!(line(&s), "e4 e5 Nf3");
        // A new move clears what could be redone.
        s.undo();
        play(&mut s, "b1c3");
        assert!(!s.can_redo());
        while s.undo() {}
        assert_eq!(line(&s), "");
        assert!(!s.can_undo());
    }

    #[test]
    fn an_undone_out_of_turn_move_leaves_no_pass_behind() {
        let mut s = Session::default();
        play(&mut s, "e2e4 d2d4");
        s.undo();
        assert_eq!(line(&s), "e4");
        assert_eq!(s.game().reachable().len(), 2);
    }

    #[test]
    fn a_different_move_replaces_what_came_after() {
        let mut s = Session::default();
        play(&mut s, "e2e4 e7e5 g1f3");
        // Playing what comes next anyway only navigates.
        let changes = s.edit_count;
        s.first();
        play(&mut s, "e2e4");
        assert_eq!(s.edit_count, changes);
        play(&mut s, "c7c5");
        assert_eq!(line(&s), "e4 c5");
        assert!(s.is_at_end());
        assert_eq!(s.game().reachable().len(), 3, "nothing is left of the old line");
        s.undo();
        assert_eq!(line(&s), "e4");
        s.last();
        assert_eq!(line(&s), "e4 e5 Nf3");
        // The same goes for moves out of turn.
        s.first();
        play(&mut s, "e2e4 d2d4");
        assert_eq!(line(&s), "e4 -- d4");
        s.previous();
        play(&mut s, "c2c4");
        assert_eq!(line(&s), "e4 -- c4");
        assert_eq!(s.game().reachable().len(), 4);
        // And for a board that is edited in the middle of the game.
        s.first();
        s.begin_edit();
        s.edit_place(sq("a2"), None);
        s.finish_edit();
        assert!(s.is_at_end());
        s.undo();
        s.last();
        assert_eq!(line(&s), "e4 -- c4");
    }

    #[test]
    fn only_one_line_of_a_loaded_game_is_kept() {
        let parsed = pgn::split("1. e4 e5 (1... c5 2. Nf3 (2. c3)) 2. Nf3 Nc6 *")[0].parse();
        let game = parsed.unwrap().game;
        let mut s = Session::default();
        s.load(game.clone(), game.line_end(Game::ROOT));
        assert_eq!(line(&s), "e4 e5 Nf3 Nc6");
        assert_eq!(s.game().reachable().len(), 5);
        // Of a game from an earlier version, it is the one on display.
        let sicilian = game.node(game.next(Game::ROOT).unwrap()).children[1];
        s.resume(game, sicilian);
        assert_eq!(line(&s), "e4 c5");
        s.last();
        assert_eq!(line(&s), "e4 c5 Nf3");
        assert_eq!(s.game().reachable().len(), 4);
    }

    #[test]
    fn the_moves_of_an_earlier_run_can_be_undone() {
        let mut earlier = Session::default();
        play(&mut earlier, "e2e4 d2d4 d7d5");
        let mut s = Session::default();
        assert!(!s.can_undo());
        s.resume(earlier.game().clone(), earlier.current());
        s.first();
        assert!(s.undo());
        assert_eq!(line(&s), "e4 -- d4");
        // The pass goes together with the move.
        assert!(s.undo());
        assert_eq!(line(&s), "e4");
        assert!(s.undo());
        assert!(!s.can_undo() && !s.undo());
        assert!(s.redo() && s.redo() && s.redo());
        assert_eq!(s.game().reachable().len(), 5);
        assert!(!s.can_redo());
    }

    #[test]
    fn deleting_moves() {
        let mut s = Session::default();
        play(&mut s, "e2e4 e7e5 g1f3 b8c6");
        s.first();
        s.next();
        s.next();
        let e5 = s.current();
        s.last();
        s.delete_from(e5);
        assert_eq!(line(&s), "e4");
        s.undo();
        assert_eq!(line(&s), "e4 e5 Nf3 Nc6");
        // The pass before an out-of-turn move disappears with it.
        play(&mut s, "f1b5 e1g1");
        let castle = s.current();
        s.delete_from(castle);
        assert_eq!(line(&s), "e4 e5 Nf3 Nc6 Bb5");
        assert!(s.game().next(s.current()).is_none());
    }

    #[test]
    fn the_editor_allows_anything_and_explains_problems() {
        let mut s = Session::default();
        s.begin_edit();
        for name in ["a4", "b4", "c4"] {
            s.edit_place(sq(name), Some(Piece::WhiteQueen));
        }
        assert!(s.position().is_ok(), "four white queens are fine");
        s.edit_move(sq("e1"), sq("e5"));
        assert_eq!(s.setup().get(sq("e5")), Some(Piece::WhiteKing));
        s.edit_place(sq("e8"), None);
        assert_eq!(s.position().unwrap_err(), [Problem::MissingKing(Color::Black)]);
        // The edits survive leaving the editor even though they are invalid.
        s.finish_edit();
        assert!(!s.is_editing());
        assert!(s.position().is_err());
        assert_eq!(s.setup().get(sq("b4")), Some(Piece::WhiteQueen));
        assert!(s.moves_from(sq("b4")).is_empty());
        s.undo();
        assert_eq!(s.setup(), &Setup::standard());
    }

    #[test]
    fn editor_has_its_own_undo() {
        let mut s = Session::default();
        play(&mut s, "e2e4");
        s.begin_edit();
        assert!(!s.can_undo());
        s.edit_clear();
        s.edit_place(sq("a1"), Some(Piece::WhiteKing));
        s.undo();
        assert_eq!(s.setup(), &Setup::empty());
        s.undo();
        assert_eq!(s.setup().get(sq("e4")), Some(Piece::WhitePawn));
        s.redo();
        assert_eq!(s.setup(), &Setup::empty());
        s.cancel_edit();
        assert_eq!(line(&s), "e4");
        assert_eq!(s.setup().get(sq("e4")), Some(Piece::WhitePawn));
    }

    #[test]
    fn edits_keep_the_game_before_them() {
        let mut s = Session::default();
        play(&mut s, "e2e4 e7e5");
        s.begin_edit();
        s.edit_move(sq("g1"), sq("f3"));
        s.finish_edit();
        assert_eq!(s.game().node(s.current()).kind, NodeKind::Edit);
        play(&mut s, "b8c6");
        // Everything before the edit is still there.
        s.first();
        s.next();
        assert_eq!(line(&s), "e4");
        s.last();
        assert_eq!(s.setup().get(sq("c6")), Some(Piece::BlackKnight));
        assert_eq!(s.setup().get(sq("f3")), Some(Piece::WhiteKnight));
        // Leaving the editor without changes adds nothing.
        let before = s.game().reachable().len();
        s.begin_edit();
        s.finish_edit();
        assert_eq!(s.game().reachable().len(), before);
    }

    #[test]
    fn everything_worth_remembering_counts_as_a_change() {
        let mut s = Session::default();
        let mut last = s.changes();
        let mut changed = |s: &Session| std::mem::replace(&mut last, s.changes()) < s.changes();
        assert!(!changed(&s));
        play(&mut s, "e2e4 e7e5");
        assert!(changed(&s));
        s.previous();
        assert!(changed(&s));
        play(&mut s, "c7c5");
        assert!(changed(&s));
        s.delete_from(s.current());
        assert!(changed(&s));
        s.undo();
        assert!(changed(&s));
        s.begin_edit();
        s.edit_clear();
        assert!(changed(&s));
        assert!(!changed(&s));
    }

    #[test]
    fn a_shortened_game_has_no_result_any_more() {
        let load = || {
            let game = pgn::split("1. e4 e5 2. Nf3 1-0")[0].parse().unwrap().game;
            let mut s = Session::default();
            s.resume(game.clone(), game.line_end(Game::ROOT));
            assert_eq!(s.game().result, "1-0");
            s
        };
        let mut s = load();
        s.delete_from(s.current());
        assert_eq!(s.game().result, "*");
        s.undo();
        assert_eq!(s.game().result, "1-0");
        let mut s = load();
        s.undo();
        assert_eq!(s.game().result, "*");
        s.redo();
        assert_eq!(s.game().result, "1-0");
    }

    #[test]
    fn a_position_typed_as_fen_keeps_its_counters() {
        let mut s = Session::default();
        s.begin_edit();
        let typed = Setup::from_fen("7k/8/8/8/8/8/R7/K7 w - - 57 80").unwrap();
        s.edit_all(typed.clone());
        s.finish_edit();
        assert_eq!(s.setup(), &typed);
        // Whoever moves a piece away and back has changed nothing.
        let changes = s.edit_count;
        s.begin_edit();
        s.edit_move(sq("a2"), sq("h2"));
        assert_eq!(s.setup().to_fen(), "7k/8/8/8/8/8/7R/K7 w - - 0 80");
        s.edit_move(sq("h2"), sq("a2"));
        s.finish_edit();
        assert_eq!((s.setup(), s.edit_count), (&typed, changes));
        // After a change by hand, nobody knows how long ago the last capture was.
        s.begin_edit();
        s.edit_place(sq("b2"), Some(Piece::WhiteRook));
        s.finish_edit();
        assert_eq!(s.setup().to_fen(), "7k/8/8/8/8/8/RR6/K7 w - - 0 80");
    }

    #[test]
    fn loading_a_game_does_not_drop_the_edited_board() {
        let mut s = Session::default();
        play(&mut s, "e2e4");
        s.begin_edit();
        s.edit_place(sq("e4"), Some(Piece::WhiteQueen));
        s.new_game();
        assert!(!s.is_editing());
        assert_eq!(s.setup(), &Setup::standard());
        s.undo();
        assert_eq!(s.setup().get(sq("e4")), Some(Piece::WhiteQueen));
        s.undo();
        assert_eq!(s.setup().get(sq("e4")), Some(Piece::WhitePawn));
        assert_eq!(line(&s), "e4");
    }

    #[test]
    fn a_long_session_needs_little_memory() {
        // A game with many side lines, of which only one is of interest.
        let side_lines = "(1. d4 d5 2. c4 e6 3. Nc3 Nf6 4. Bg5 Be7) ".repeat(50);
        let text = format!("1. e4 {side_lines} 1... e5 2. Nf3 Nc6 *");
        let game = pgn::split(&text)[0].parse().unwrap().game;
        let mut s = Session::default();
        s.resume(game.clone(), game.line_end(Game::ROOT));
        for _ in 0..3 {
            play(&mut s, "f1b5 a7a6");
            s.previous();
            play(&mut s, "g8f6");
            s.previous();
            s.previous();
        }
        s.last();
        // The nodes of one straight line have the first numbers. Nothing else is there.
        let path = s.game().path(s.current());
        assert_eq!(path, s.game().reachable());
        assert_eq!(format!("{:?}", path.last().unwrap()), "NodeId(6)");
    }

    #[test]
    fn only_moves_can_be_brilliant() {
        let mut s = Session::default();
        s.praise(Game::ROOT);
        assert!(s.game().node(Game::ROOT).nags.is_empty());
    }

    #[test]
    fn check_highlight_works_on_illegal_boards() {
        let mut s = Session::default();
        s.begin_edit();
        s.edit_all(Setup::from_fen("4k3/8/8/8/8/8/8/K3R2K w - - 0 1").unwrap());
        assert_eq!(s.kings_in_check(), [sq("e8")]);
    }
}
