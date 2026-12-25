//! A game as a tree of positions.
//!
//! Every node stores the complete board state, so any point of the game can be
//! restored exactly. Besides moves, the tree can contain passes (from playing
//! moves out of turn on the analysis board) and board edits.

use crate::moves::Move;
use crate::position::{DrawReason, Outcome, Position};
use crate::setup::Setup;
use crate::types::Color;
use std::sync::Arc;

/// Index of a node within its [`Game`]. The default is the root.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, PartialOrd, Ord)]
pub struct NodeId(u32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NodeKind {
    /// The initial position.
    Root,
    Move(Move),
    /// The side to move passed.
    Null,
    /// The board was rearranged in the editor.
    Edit,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: NodeKind,
    pub parent: Option<NodeId>,
    /// Continuations; the first one is the main line.
    pub children: Vec<NodeId>,
    /// Algebraic notation of the move leading here; empty for roots and edits.
    pub san: String,
    /// The board after this node.
    pub setup: Setup,
    pub comment: String,
    /// Numeric annotation glyphs such as 1 for `!`.
    pub nags: Vec<u8>,
    /// Position hash, if the board is a legal position.
    hash: Option<u64>,
}

impl Node {
    fn new(kind: NodeKind, parent: Option<NodeId>, san: String, setup: Setup) -> Node {
        let hash = Position::from_setup(&setup).ok().map(|p| p.hash());
        Node {
            kind,
            parent,
            children: Vec::new(),
            san,
            setup,
            comment: String::new(),
            nags: Vec::new(),
            hash,
        }
    }

    /// Does a new, unrelated board start here?
    pub fn starts_segment(&self) -> bool {
        matches!(self.kind, NodeKind::Root | NodeKind::Edit)
    }

    pub fn played(&self) -> Option<Move> {
        match self.kind {
            NodeKind::Move(mv) => Some(mv),
            _ => None,
        }
    }

    /// Identifies the position, if the board is a legal one. See [`Position::hash`].
    pub fn hash(&self) -> Option<u64> {
        self.hash
    }
}

/// A tree of moves with headers. Copies share everything they have in common, so
/// that remembering earlier states takes hardly any memory.
#[derive(Clone, Debug)]
pub struct Game {
    /// PGN headers in order, without `FEN` and `SetUp`.
    pub tags: Vec<(String, String)>,
    /// Result token from a loaded game, `*` when open.
    pub result: String,
    nodes: Vec<Arc<Node>>,
}

impl Default for Game {
    fn default() -> Self {
        Game::new(Setup::standard())
    }
}

impl Game {
    pub const ROOT: NodeId = NodeId(0);

    pub fn new(setup: Setup) -> Game {
        Game {
            tags: Vec::new(),
            result: "*".into(),
            nodes: vec![Arc::new(Node::new(NodeKind::Root, None, String::new(), setup))],
        }
    }

    #[inline]
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    #[inline]
    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        Arc::make_mut(&mut self.nodes[id.0 as usize])
    }

    /// The position at a node, or an explanation why there is none.
    pub fn position(&self, id: NodeId) -> Result<Position, Vec<crate::Problem>> {
        Position::from_setup(&self.node(id).setup)
    }

    pub fn tag(&self, name: &str) -> Option<&str> {
        self.tags.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// `true` when nothing has been played or edited yet.
    pub fn is_blank(&self) -> bool {
        self.node(Self::ROOT).children.is_empty()
    }

    fn attach(&mut self, node: Node) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        if let Some(parent) = node.parent {
            self.node_mut(parent).children.push(id);
        }
        self.nodes.push(Arc::new(node));
        id
    }

    fn child_with(&self, parent: NodeId, kind: NodeKind) -> Option<NodeId> {
        self.node(parent).children.iter().copied().find(|c| self.node(*c).kind == kind)
    }

    /// Plays a move after `parent`. An existing continuation with the same move
    /// is reused; a different one becomes a variation. Returns `None` if the
    /// move is not legal there.
    pub fn add_move(&mut self, parent: NodeId, mv: Move) -> Option<NodeId> {
        if let Some(existing) = self.child_with(parent, NodeKind::Move(mv)) {
            return Some(existing);
        }
        let pos = self.position(parent).ok()?;
        if !pos.is_legal(mv) {
            return None;
        }
        let node =
            Node::new(NodeKind::Move(mv), Some(parent), pos.san(mv), pos.after(mv).to_setup());
        Some(self.attach(node))
    }

    /// Passes the turn after `parent`.
    pub fn add_null(&mut self, parent: NodeId) -> NodeId {
        if let Some(existing) = self.child_with(parent, NodeKind::Null) {
            return existing;
        }
        let before = &self.node(parent).setup;
        let setup = Setup {
            turn: before.turn.flip(),
            en_passant: None,
            halfmove_clock: before.halfmove_clock + 1,
            fullmove_number: before.fullmove_number + u32::from(before.turn == Color::Black),
            ..before.clone()
        };
        self.attach(Node::new(NodeKind::Null, Some(parent), "--".into(), setup))
    }

    /// Plays a move for either colour, inserting a pass when it is out of turn.
    ///
    /// Passing can leave the opponent's king attacked. That position cannot be
    /// analysed by itself, but the one after the move is fine.
    pub fn add_move_by(&mut self, parent: NodeId, color: Color, mv: Move) -> Option<NodeId> {
        let pos = self.position(parent).ok()?;
        if pos.turn() == color {
            return self.add_move(parent, mv);
        }
        let flipped = pos.with_turn(color);
        if !flipped.is_legal(mv) {
            return None;
        }
        let null = self.add_null(parent);
        if let Some(existing) = self.child_with(null, NodeKind::Move(mv)) {
            return Some(existing);
        }
        let mut setup = flipped.after(mv).to_setup();
        // Count the pass like any other half-move.
        let before = &self.node(null).setup;
        setup.fullmove_number = before.fullmove_number + u32::from(color == Color::Black);
        if setup.halfmove_clock > 0 {
            setup.halfmove_clock = before.halfmove_clock + 1;
        }
        let node = Node::new(NodeKind::Move(mv), Some(null), flipped.san(mv), setup);
        Some(self.attach(node))
    }

    /// Records a rearranged board after `parent`.
    pub fn add_edit(&mut self, parent: NodeId, setup: Setup) -> NodeId {
        self.attach(Node::new(NodeKind::Edit, Some(parent), String::new(), setup))
    }

    /// Replaces the board of a root or edit node that has no continuation yet.
    pub fn replace_setup(&mut self, id: NodeId, setup: Setup) {
        let node = self.node_mut(id);
        debug_assert!(node.starts_segment() && node.children.is_empty());
        node.hash = Position::from_setup(&setup).ok().map(|p| p.hash());
        node.setup = setup;
    }

    // ----- navigation ------------------------------------------------------

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    /// First continuation of a node.
    pub fn next(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).children.first().copied()
    }

    /// Follows first continuations to the end of the line.
    pub fn line_end(&self, mut id: NodeId) -> NodeId {
        while let Some(next) = self.next(id) {
            id = next;
        }
        id
    }

    /// Nodes from the root to `id`, inclusive.
    pub fn path(&self, id: NodeId) -> Vec<NodeId> {
        let mut path: Vec<NodeId> =
            std::iter::successors(Some(id), |id| self.parent(*id)).collect();
        path.reverse();
        path
    }

    pub fn is_ancestor(&self, ancestor: NodeId, of: NodeId) -> bool {
        std::iter::successors(Some(of), |id| self.parent(*id)).any(|id| id == ancestor)
    }

    /// The root or edit node that the line through `id` started from.
    pub fn segment_start(&self, id: NodeId) -> NodeId {
        std::iter::successors(Some(id), |id| self.parent(*id))
            .find(|id| self.node(*id).starts_segment())
            .unwrap_or(Self::ROOT)
    }

    /// All nodes still attached to the tree, parents before children.
    pub fn reachable(&self) -> Vec<NodeId> {
        let mut out = Vec::with_capacity(self.nodes.len());
        let mut stack = vec![Self::ROOT];
        while let Some(id) = stack.pop() {
            out.push(id);
            stack.extend(self.node(id).children.iter().rev());
        }
        out
    }

    // ----- editing the tree ------------------------------------------------

    /// Detaches a node and everything after it. Returns its former parent.
    pub fn remove(&mut self, id: NodeId) -> Option<NodeId> {
        let parent = self.parent(id)?;
        self.node_mut(parent).children.retain(|c| *c != id);
        Some(parent)
    }

    /// Like [`Game::remove`]. A pass that only existed for this move goes with it.
    pub fn remove_with_pass(&mut self, id: NodeId) -> Option<NodeId> {
        let parent = self.remove(id)?;
        let node = self.node(parent);
        if node.kind == NodeKind::Null && node.children.is_empty() {
            return self.remove(parent);
        }
        Some(parent)
    }

    /// Drops everything that branches off from the line through `id`. What remains is
    /// one straight line, which goes on after `id` with the first continuations. Its
    /// nodes are numbered from the beginning, so this returns the new name of `id`.
    #[must_use]
    pub fn keep_only_line(&mut self, id: NodeId) -> NodeId {
        let line = self.path(self.line_end(id));
        let name = |index: usize| NodeId(index as u32);
        let here = line.iter().position(|node| *node == id).map_or(Self::ROOT, name);
        self.nodes = line.iter().map(|id| self.nodes[id.0 as usize].clone()).collect();
        for (index, node) in self.nodes.iter_mut().enumerate() {
            let parent = index.checked_sub(1).map(name);
            let children = if index + 1 < line.len() { vec![name(index + 1)] } else { Vec::new() };
            // What stays as it is can still be shared.
            if node.parent != parent || node.children != children {
                let node = Arc::make_mut(node);
                (node.parent, node.children) = (parent, children);
            }
        }
        here
    }

    // ----- repetition and results ------------------------------------------

    /// Hashes of the positions before `id` that could be repeated: everything
    /// back to the last capture, pawn move, pass or edit. Oldest first.
    pub fn repeatable_hashes(&self, id: NodeId) -> Vec<u64> {
        let mut hashes = Vec::new();
        let mut current = id;
        while matches!(self.node(current).kind, NodeKind::Move(_))
            && self.node(current).setup.halfmove_clock > 0
        {
            let Some(parent) = self.parent(current) else { break };
            let Some(hash) = self.node(parent).hash else { break };
            hashes.push(hash);
            current = parent;
        }
        hashes.reverse();
        hashes
    }

    /// How often the position at `id` has occurred, including now.
    pub fn occurrences(&self, id: NodeId) -> usize {
        match self.node(id).hash {
            Some(hash) => 1 + self.repeatable_hashes(id).iter().filter(|h| **h == hash).count(),
            None => 1,
        }
    }

    /// How the game has ended at `id`, if it has.
    pub fn outcome(&self, id: NodeId) -> Option<Outcome> {
        let pos = self.position(id).ok()?;
        pos.outcome().or_else(|| {
            (self.occurrences(id) >= 3).then_some(Outcome::Draw(DrawReason::Repetition))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Square;

    fn play(game: &mut Game, mut at: NodeId, moves: &str) -> NodeId {
        for san in moves.split_whitespace() {
            let mv = game.position(at).unwrap().parse_san(san).unwrap();
            at = game.add_move(at, mv).unwrap();
        }
        at
    }

    #[test]
    fn replaying_a_move_reuses_the_node() {
        let mut game = Game::default();
        let a = play(&mut game, Game::ROOT, "e4 e5 Nf3");
        let b = play(&mut game, Game::ROOT, "e4 e5 Nf3");
        assert_eq!(a, b);
        assert_eq!(game.reachable().len(), 4);
    }

    #[test]
    fn different_move_becomes_a_variation() {
        let mut game = Game::default();
        let main = play(&mut game, Game::ROOT, "e4 e5 Nf3 Nc6");
        let after_e4 = game.next(Game::ROOT).unwrap();
        let side = play(&mut game, after_e4, "c5 Nf3");
        assert_eq!(game.line_end(Game::ROOT), main);
        assert_eq!(game.node(after_e4).children.len(), 2);

        let c5 = game.keep_only_line(game.parent(side).unwrap());
        assert_eq!(game.node(c5).san, "c5");
        let side = game.line_end(Game::ROOT);
        assert_eq!(game.path(side), (0..4).map(NodeId).collect::<Vec<_>>());
        assert_eq!(game.nodes.len(), 4, "nothing is left of the other line");
        assert_eq!(game.next(c5), Some(side));

        let parent = game.remove(side).unwrap();
        assert_eq!(game.node(parent).san, "c5");
        assert_eq!(game.line_end(Game::ROOT), parent);
    }

    #[test]
    fn copies_share_what_they_have_in_common() {
        let mut game = Game::default();
        let end = play(&mut game, Game::ROOT, "e4 e5 Nf3 Nc6");
        let earlier = game.clone();
        let _ = game.keep_only_line(end);
        play(&mut game, end, "Bb5");
        let shared = earlier.nodes.iter().zip(&game.nodes).filter(|(a, b)| Arc::ptr_eq(a, b));
        assert_eq!(shared.count(), 4, "only the last one has a new continuation");
        assert_eq!(earlier.line_end(Game::ROOT), end);
    }

    #[test]
    fn every_position_is_restored_exactly() {
        let mut game = Game::default();
        let end = play(&mut game, Game::ROOT, "e4 c5 e5 d5 exd6 e6 Nf3 Nf6 Be2 Bxd6 O-O O-O");
        let fens: Vec<String> =
            game.path(end).iter().map(|id| game.node(*id).setup.to_fen()).collect();
        assert_eq!(fens[4], "rnbqkbnr/pp2pppp/8/2ppP3/8/8/PPPP1PPP/RNBQKBNR w KQkq d6 0 3");
        assert_eq!(fens[12], "rnbq1rk1/pp3ppp/3bpn2/2p5/8/5N2/PPPPBPPP/RNBQ1RK1 w - - 2 7");
    }

    #[test]
    fn threefold_repetition() {
        let mut game = Game::default();
        let twice = play(&mut game, Game::ROOT, "Nf3 Nf6 Ng1 Ng8");
        assert_eq!(game.occurrences(twice), 2);
        assert_eq!(game.outcome(twice), None);
        let thrice = play(&mut game, twice, "Nf3 Nf6 Ng1 Ng8");
        assert_eq!(game.occurrences(thrice), 3);
        assert_eq!(game.outcome(thrice), Some(Outcome::Draw(DrawReason::Repetition)));
        // Losing castling rights makes the position a different one.
        let mut game = Game::new(Setup::from_fen("r3k3/8/8/8/8/8/8/R3K3 w Qq - 0 1").unwrap());
        let end = play(&mut game, Game::ROOT, "Ra2 Ra7 Ra1 Ra8 Ra2 Ra7 Ra1 Ra8");
        assert_eq!(game.occurrences(end), 2);
    }

    #[test]
    fn moves_out_of_turn_insert_a_pass() {
        let mut game = Game::default();
        let e4 = play(&mut game, Game::ROOT, "e4");
        let pos = game.position(e4).unwrap().with_turn(Color::White);
        let d4 = pos.find_move(Square::at(3, 1), Square::at(3, 3), None).unwrap();
        let node = game.add_move_by(e4, Color::White, d4).unwrap();
        assert_eq!(game.node(node).san, "d4");
        assert_eq!(game.node(game.parent(node).unwrap()).kind, NodeKind::Null);
        assert_eq!(
            game.node(node).setup.to_fen(),
            "rnbqkbnr/pppppppp/8/8/3PP3/8/PPP2PPP/RNBQKBNR b KQkq - 0 2"
        );
    }

    #[test]
    fn a_checking_side_may_move_again_on_the_analysis_board() {
        let fen = "rnb1kbnr/pppp1ppp/8/4p2Q/4P3/8/PPPP1PPP/RNB1KBNR b KQkq - 0 1";
        // White gives check on f7 next, then moves again without waiting.
        let mut game = Game::new(Setup::from_fen(fen).unwrap());
        let a6 = play(&mut game, Game::ROOT, "a6 Qxf7+");
        let white = game.position(a6).unwrap().with_turn(Color::White);
        let nf3 = white.parse_san("Nf3").unwrap();
        let node = game.add_move_by(a6, Color::White, nf3).unwrap();
        assert!(game.position(game.parent(node).unwrap()).is_err());
        assert!(game.position(node).unwrap().in_check());
        // The king itself can never be captured.
        assert!(white.legal_moves().iter().all(|mv| mv.to() != Square::E8));
    }

    #[test]
    fn edits_start_a_new_segment() {
        let mut game = Game::default();
        let e4 = play(&mut game, Game::ROOT, "e4");
        let edit = game.add_edit(e4, Setup::from_fen("8/8/8/8/8/8/8/K6k w - - 0 1").unwrap());
        let kb1 = play(&mut game, edit, "Kb1");
        assert_eq!(game.segment_start(kb1), edit);
        assert_eq!(game.segment_start(e4), Game::ROOT);
        assert!(game.repeatable_hashes(edit).is_empty());
    }
}
