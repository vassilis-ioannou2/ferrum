//! Remembers the game between sessions, so that closing the window or a crash
//! never loses any work.
//!
//! PGN cannot express everything the application can: boards that were edited
//! in the middle of a game, impossible positions or an open editor. This has a
//! format of its own.

use crate::review::Opinion;
use crate::session::Session;
use ferrum_core::{Color, Game, NodeId, NodeKind, Setup};
use ferrum_engine::Score;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::{fs, io};

/// How a position came about.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Origin {
    /// Set up in the editor or loaded, as FEN.
    Board(String),
    /// Played, in coordinate notation.
    Move(String),
    Pass,
}

/// A position of the game tree.
#[derive(Serialize, Deserialize)]
struct Step {
    /// Index of the position before. The first one refers to itself.
    after: usize,
    origin: Origin,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    comment: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    nags: Vec<u8>,
}

/// What the review has found out about a position, so that it does not have to look
/// at the whole game again.
#[derive(Serialize, Deserialize)]
struct Known {
    hash: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    centipawns: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mate: Option<i32>,
    /// In coordinate notation.
    best: String,
    nodes: u64,
}

/// A copy of everything that is worth keeping about a session.
#[derive(Serialize, Deserialize)]
pub struct Autosave {
    /// Parents come before their continuations.
    steps: Vec<Step>,
    /// Index of the position on display.
    current: usize,
    tags: Vec<(String, String)>,
    result: String,
    /// The board in the position editor, if that is open.
    editor: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    known: Vec<Known>,
}

impl Autosave {
    /// `opinions` are those of the review.
    pub fn new(session: &Session, opinions: &[(u64, Opinion)]) -> Autosave {
        let game = session.game();
        let nodes = game.reachable();
        let index = |id: NodeId| nodes.iter().position(|n| *n == id).unwrap_or(0);
        let mut places = std::collections::HashMap::new();
        let steps = nodes
            .iter()
            .enumerate()
            .map(|(i, id)| {
                places.insert(*id, i);
                let node = game.node(*id);
                Step {
                    after: node.parent.map_or(0, |parent| places[&parent]),
                    origin: match node.kind {
                        NodeKind::Root | NodeKind::Edit => Origin::Board(node.setup.to_fen()),
                        NodeKind::Move(mv) => Origin::Move(mv.to_string()),
                        NodeKind::Null => Origin::Pass,
                    },
                    comment: node.comment.clone(),
                    nags: node.nags.clone(),
                }
            })
            .collect();
        Autosave {
            steps,
            current: index(session.current()),
            tags: game.tags.clone(),
            result: game.result.clone(),
            editor: session.is_editing().then(|| session.setup().to_fen()),
            known: opinions
                .iter()
                .map(|(hash, opinion)| {
                    let (centipawns, mate) = match opinion.score {
                        Score::Cp(centipawns) => (Some(centipawns), None),
                        Score::Mate(moves) => (None, Some(moves)),
                    };
                    let best = opinion.best.to_string();
                    Known { hash: *hash, centipawns, mate, best, nodes: opinion.nodes }
                })
                .collect(),
        }
    }

    /// The opinions of the review about the positions of this game.
    pub fn opinions(&self, game: &Game) -> Vec<(u64, Opinion)> {
        let nodes = game.reachable();
        let opinion = |known: &Known| {
            let id = nodes.iter().find(|id| game.node(**id).hash() == Some(known.hash))?;
            let best = game.position(*id).ok()?.parse_uci(&known.best)?;
            let score = known.centipawns.map(Score::Cp).or(known.mate.map(Score::Mate))?;
            Some((known.hash, Opinion { score, best, nodes: known.nodes }))
        };
        self.known.iter().filter_map(opinion).collect()
    }

    /// Rebuilds the game and the position on display.
    fn game(&self) -> Option<(Game, NodeId)> {
        let board = |step: &Step| match &step.origin {
            Origin::Board(fen) => Setup::from_fen(fen).ok(),
            _ => None,
        };
        let mut game = Game::new(board(self.steps.first()?)?);
        game.tags = self.tags.clone();
        game.result = self.result.clone();
        let mut ids: Vec<NodeId> = Vec::with_capacity(self.steps.len());
        for (i, step) in self.steps.iter().enumerate() {
            let id = if i == 0 {
                Game::ROOT
            } else {
                let parent = *ids.get(step.after)?;
                match &step.origin {
                    Origin::Board(_) => game.add_edit(parent, board(step)?),
                    Origin::Pass => game.add_null(parent),
                    Origin::Move(text) => play(&mut game, parent, text)?,
                }
            };
            let node = game.node_mut(id);
            node.comment = step.comment.clone();
            node.nags = step.nags.clone();
            ids.push(id);
        }
        Some((game, *ids.get(self.current)?))
    }

    /// Puts the game back. Returns `false` and changes nothing if the data
    /// makes no sense.
    pub fn restore(&self, session: &mut Session) -> bool {
        let Some((game, current)) = self.game() else { return false };
        session.resume(game, current);
        if let Some(setup) = self.editor.as_ref().and_then(|fen| Setup::from_fen(fen).ok()) {
            session.begin_edit();
            session.edit(|board| *board = setup);
        }
        true
    }

    /// Writes via a temporary file so that a crash cannot truncate the old one.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, serde_json::to_vec(self)?)?;
        fs::rename(&temporary, path)
    }

    /// Reads the game and moves the file aside. The next change writes a new
    /// one. Should the application ever crash because of a certain game, it
    /// will therefore not do so again at the next start.
    pub fn take(path: &Path) -> Option<Autosave> {
        let aside = path.with_extension("previous.json");
        fs::rename(path, &aside).ok()?;
        serde_json::from_slice(&fs::read(&aside).ok()?).ok()
    }
}

/// Plays a move in coordinate notation, in turn or not.
fn play(game: &mut Game, parent: NodeId, text: &str) -> Option<NodeId> {
    let node = game.node(parent);
    if node.kind != NodeKind::Null {
        let mv = game.position(parent).ok()?.parse_uci(text)?;
        return game.add_move(parent, mv);
    }
    // After a pass the position itself may be illegal, so the move has to be
    // played from the one before, together with the pass.
    let (before, turn): (NodeId, Color) = (node.parent?, node.setup.turn);
    let mv = game.position(before).ok()?.with_turn(turn).parse_uci(text)?;
    game.add_move_by(before, turn, mv)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrum_core::{Piece, Square, pgn};
    use std::path::PathBuf;

    fn temp_file(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("ferrum-test-{}-{name}", std::process::id()))
            .join("autosave.json")
    }

    fn sq(name: &str) -> Square {
        name.parse().unwrap()
    }

    fn play(session: &mut Session, from: &str, to: &str) {
        let moves = session.moves_from(sq(from));
        let mv = moves.into_iter().find(|m| m.to() == sq(to)).expect("a legal move");
        assert!(session.play(mv));
    }

    /// Everything about a game that can be seen.
    fn describe(session: &Session) -> Vec<String> {
        let game = session.game();
        let nodes = game.reachable();
        let mut lines: Vec<String> = nodes
            .iter()
            .map(|id| {
                let node = game.node(*id);
                let path = game.path(*id);
                let line: Vec<&str> = path.iter().map(|id| game.node(*id).san.as_str()).collect();
                format!("{line:?} {:?} {:?} {:?}", node.setup, node.comment, node.nags)
            })
            .collect();
        lines.push(format!("{:?} {}", game.tags, game.result));
        lines.push(format!("{}", game.path(session.current()).len()));
        lines.push(format!("{} {:?}", session.is_editing(), session.setup()));
        lines
    }

    fn after_restart(session: &Session, name: &str) -> Session {
        let path = temp_file(name);
        Autosave::new(session, &[]).save(&path).unwrap();
        let mut restored = Session::default();
        assert!(Autosave::take(&path).expect("a file").restore(&mut restored));
        assert!(!path.exists(), "a game that causes a crash must not come back forever");
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        restored
    }

    #[test]
    fn nothing_gets_lost() {
        let text = "[White \"A\"]\n[Black \"B\"]\n\n1. e4 {best by test} e5 (1... c5 2. Nf3 $1 \
                    (2. c3 d5)) 2. Nf3 Nc6 3. Bb5 a6 4. O-O $6 1/2-1/2";
        let game = pgn::split(text)[0].parse().unwrap().game;
        let mut session = Session::default();
        let end = game.line_end(Game::ROOT);
        session.load(game, end);
        // A move out of turn, twice for the same side.
        play(&mut session, "d2", "d4");
        play(&mut session, "d4", "e5");
        // A board that breaks all rules, and a position in the middle.
        session.begin_edit();
        session.edit_place(sq("e8"), None);
        session.edit_place(sq("a4"), Some(Piece::WhiteKing));
        session.finish_edit();
        assert_eq!(describe(&after_restart(&session, "board")), describe(&session));
        session.previous();
        session.previous();
        assert_eq!(describe(&after_restart(&session, "middle")), describe(&session));
        // With the editor open.
        session.begin_edit();
        session.edit_place(sq("h5"), Some(Piece::BlackQueen));
        let restored = after_restart(&session, "editor");
        assert_eq!(describe(&restored), describe(&session));
        assert!(restored.is_editing());
    }

    #[test]
    fn passes_that_leave_a_king_attacked_survive() {
        let mut session = Session::default();
        // White gives check and moves again.
        session.load_setup(Setup::from_fen("4k3/8/8/8/8/8/8/R3K3 w Q - 0 1").unwrap());
        play(&mut session, "a1", "a8");
        play(&mut session, "e1", "e2");
        assert_eq!(describe(&after_restart(&session, "check")), describe(&session));
    }

    #[test]
    fn damaged_files_are_ignored() {
        let path = temp_file("damaged");
        assert!(Autosave::take(&path).is_none());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{\"steps\":[").unwrap();
        assert!(Autosave::take(&path).is_none());
        let broken = [
            r#"{"steps":[],"current":0,"tags":[],"result":"*"}"#,
            r#"{"steps":[{"after":0,"origin":"pass"}],"current":0,"tags":[],"result":"*"}"#,
            r#"{"steps":[{"after":0,"origin":{"board":"8/8 w"}}],"current":0,"tags":[],"result":"*"}"#,
            r#"{"steps":[{"after":0,"origin":{"board":"8/8/8/8/8/8/8/8 w - - 0 1"}},{"after":7,"origin":"pass"}],"current":0,"tags":[],"result":"*"}"#,
            r#"{"steps":[{"after":0,"origin":{"board":"8/8/8/8/8/8/8/8 w - - 0 1"}},{"after":0,"origin":{"move":"e2e4"}}],"current":0,"tags":[],"result":"*"}"#,
            r#"{"steps":[{"after":0,"origin":{"board":"8/8/8/8/8/8/8/8 w - - 0 1"}}],"current":3,"tags":[],"result":"*"}"#,
        ];
        for text in broken {
            fs::write(&path, text).unwrap();
            let mut session = Session::default();
            let autosave = Autosave::take(&path).expect("valid JSON");
            assert!(!autosave.restore(&mut session), "{text}");
            assert!(session.game().is_blank());
        }
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
