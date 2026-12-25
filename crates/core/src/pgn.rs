//! Portable Game Notation: reading and writing games with comments, annotation
//! glyphs, variations, custom starting positions and passes (`--`).

use crate::START_FEN;
use crate::game::{Game, NodeId, NodeKind};
use crate::setup::Setup;
use crate::types::Color;
use std::borrow::Cow;
use std::fmt::Write as _;

/// Deeper nesting than this only occurs in broken or malicious files.
const MAX_NESTING: usize = 64;

const ROSTER: [(&str, &str); 6] = [
    ("Event", "?"),
    ("Site", "?"),
    ("Date", "????.??.??"),
    ("Round", "?"),
    ("White", "?"),
    ("Black", "?"),
];

/// One game of a PGN file, split off but not yet interpreted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawGame<'a> {
    pub tags: Vec<(String, String)>,
    pub movetext: &'a str,
}

/// A game read from PGN. When the move text contains a mistake, `error`
/// describes it and `game` holds everything up to that point.
#[derive(Clone, Debug)]
pub struct ParsedGame {
    pub game: Game,
    pub error: Option<String>,
}

impl RawGame<'_> {
    pub fn tag(&self, name: &str) -> Option<&str> {
        self.tags.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// One-line summary for a list of games.
    pub fn title(&self) -> String {
        let get = |name| self.tag(name).filter(|v| !v.is_empty() && !v.starts_with('?'));
        let mut title = match (get("White"), get("Black")) {
            (None, None) => get("Event").unwrap_or("Untitled game").to_string(),
            (w, b) => format!("{} - {}", w.unwrap_or("?"), b.unwrap_or("?")),
        };
        if let Some(result) = get("Result").filter(|r| *r != "*") {
            let _ = write!(title, "  {result}");
        }
        if let Some(date) = get("Date") {
            let _ = write!(title, "  ({})", date.trim_end_matches(".??"));
        }
        title
    }

    /// Interprets the moves.
    pub fn parse(&self) -> Result<ParsedGame, String> {
        let setup = match self.tag("FEN") {
            Some(fen) => {
                Setup::from_fen(fen).map_err(|e| format!("The FEN tag is invalid. {e}"))?
            }
            None => Setup::standard(),
        };
        let mut game = Game::new(setup);
        game.tags = self
            .tags
            .iter()
            .filter(|(k, _)| !["FEN", "SetUp", "Result"].iter().any(|t| k.eq_ignore_ascii_case(t)))
            .cloned()
            .collect();
        if let Some(result) = self.tag("Result").and_then(result) {
            game.result = result.into();
        }
        let error = parse_movetext(&mut game, self.movetext).err();
        Ok(ParsedGame { game, error })
    }
}

/// Web pages and books like to put other dashes in the place of a hyphen.
pub(crate) fn with_hyphens(text: &str) -> Cow<'_, str> {
    match text.is_ascii() {
        true => text.into(),
        false => text.replace(['‐', '‑', '–', '—', '−'], "-").into(),
    }
}

/// Recognises the result of a game and returns its usual spelling.
fn result(token: &str) -> Option<&'static str> {
    Some(match &*with_hyphens(token) {
        "1-0" => "1-0",
        "0-1" => "0-1",
        "1/2-1/2" | "1/2" | "½-½" | "½" => "1/2-1/2",
        "*" => "*",
        _ => return None,
    })
}

/// Splits a PGN file into its games. Never fails: text that is not PGN simply
/// yields a game whose moves will not parse.
pub fn split(text: &str) -> Vec<RawGame<'_>> {
    let text = text.trim_start_matches('\u{feff}');
    let mut games = Vec::new();
    let mut rest = skip_blank(text);
    while !rest.is_empty() {
        let mut tags = Vec::new();
        while rest.starts_with('[') {
            let (tag, after) = read_tag(rest);
            tags.extend(tag);
            rest = skip_blank(after);
        }
        let end = movetext_end(rest);
        games.push(RawGame { tags, movetext: rest[..end].trim() });
        rest = skip_blank(&rest[end..]);
    }
    games
}

/// Skips white space and `%` escape lines.
fn skip_blank(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        if !text.starts_with('%') {
            return text;
        }
        text = text.split_once('\n').map_or("", |(_, rest)| rest);
    }
}

/// Reads one `[Name "Value"]` line; malformed tags are dropped.
fn read_tag(text: &str) -> (Option<(String, String)>, &str) {
    let body = &text[1..];
    let Some(quote) = body.find(['"', ']', '\n']).filter(|i| body[*i..].starts_with('"')) else {
        let end = body.find(['\n', ']']).map_or(body.len(), |i| i + 1);
        return (None, &body[end..]);
    };
    let name = body[..quote].trim().to_string();
    let mut value = String::new();
    let mut chars = body[quote + 1..].char_indices();
    let mut end = body.len();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => value.extend(chars.next().map(|(_, c)| c)),
            '"' | '\n' => {
                end = quote + 1 + i + 1;
                break;
            }
            _ => value.push(c),
        }
    }
    let after = &body[end..];
    let line_end = after.find(['\n', ']']).map_or(after.len(), |i| i + 1);
    ((!name.is_empty()).then_some((name, value)), &after[line_end..])
}

/// Byte offset where the move text of the first game in `text` ends.
fn movetext_end(text: &str) -> usize {
    let mut depth = 0usize;
    let mut line_start = true;
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                i = text[i..].find('}').map_or(text.len(), |n| i + n + 1);
                line_start = false;
                continue;
            }
            b';' => {
                i = text[i..].find('\n').map_or(text.len(), |n| i + n);
                continue;
            }
            b'%' if line_start => {
                i = text[i..].find('\n').map_or(text.len(), |n| i + n);
                continue;
            }
            b'[' if line_start => return i,
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            c if depth == 0 && (c == b'*' || c.is_ascii_digit()) => {
                let len = text[i..]
                    .find(|c: char| c.is_whitespace() || "(){};[".contains(c))
                    .unwrap_or(text.len() - i);
                if result(&text[i..i + len]).is_some() {
                    return i + len;
                }
                // Do not find a result in the tail of some longer token.
                i += len;
                line_start = false;
                continue;
            }
            _ => {}
        }
        line_start = bytes[i] == b'\n' || (line_start && bytes[i].is_ascii_whitespace());
        i += 1;
    }
    text.len()
}

fn parse_movetext(game: &mut Game, text: &str) -> Result<(), String> {
    let mut current = Game::ROOT;
    let mut stack: Vec<NodeId> = Vec::new();
    // What is said about a variation before its first move, while waiting for that.
    let mut introduction: Option<String> = None;
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        let Some(first) = rest.chars().next() else { break };
        match first {
            '{' | ';' => {
                let end = if first == '{' { '}' } else { '\n' };
                let (comment, after) = rest[1..].split_once(end).unwrap_or((&rest[1..], ""));
                match &mut introduction {
                    Some(text) => *text += &format!(" {comment}"),
                    None => add_comment(game, current, comment),
                }
                rest = after;
            }
            '(' => {
                let parent = game.parent(current).ok_or("A variation starts before any move.")?;
                if stack.len() >= MAX_NESTING {
                    return Err("The variations are nested too deeply.".into());
                }
                stack.push(current);
                current = parent;
                introduction = Some(String::new());
                rest = &rest[1..];
            }
            ')' => {
                current = stack.pop().ok_or("There is a ')' without a matching '('.")?;
                introduction = None;
                rest = &rest[1..];
            }
            _ => {
                // A glyph such as `$1` can follow a move without a space.
                let ends = |c: char| c.is_whitespace() || "(){};$".contains(c);
                let first = first.len_utf8();
                let len = rest[first..].find(ends).map_or(rest.len(), |i| first + i);
                let (token, after) = rest.split_at(len);
                rest = after;
                match result(token) {
                    Some(result) if stack.is_empty() => {
                        game.result = result.into();
                        break;
                    }
                    Some(_) => continue,
                    None => {}
                }
                let next = parse_token(game, current, token)?;
                if next != current {
                    add_comment(game, next, &introduction.take().unwrap_or_default());
                }
                current = next;
            }
        }
    }
    if stack.is_empty() { Ok(()) } else { Err("A variation is missing its closing ')'.".into()) }
}

fn add_comment(game: &mut Game, at: NodeId, comment: &str) {
    let text = comment.split_whitespace().collect::<Vec<_>>().join(" ");
    if !text.is_empty() {
        let target = &mut game.node_mut(at).comment;
        if !target.is_empty() {
            target.push(' ');
        }
        target.push_str(&text);
    }
}

fn parse_token(game: &mut Game, at: NodeId, token: &str) -> Result<NodeId, String> {
    let token = &*with_hyphens(token);
    // Strip move numbers, which may be glued to the move: "12.e4", "12...".
    let digits = token.len() - token.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let unnumbered = match token[digits..].chars().next() {
        None => "",
        Some('.' | '…') => token[digits..].trim_start_matches(['.', '…']),
        Some(_) => token,
    };
    if unnumbered.is_empty() || unnumbered == "e.p." {
        return Ok(at);
    }

    if let Some(code) = unnumbered.strip_prefix('$') {
        if let Ok(nag) = code.parse::<u8>() {
            game.node_mut(at).nags.push(nag);
        }
        return Ok(at);
    }

    let mv = unnumbered.trim_end_matches(['!', '?']);
    let suffix = &unnumbered[mv.len()..];
    let nag = match suffix {
        "!" => Some(1),
        "?" => Some(2),
        "!!" => Some(3),
        "??" => Some(4),
        "!?" => Some(5),
        "?!" => Some(6),
        _ => None,
    };
    if !mv.chars().any(char::is_alphanumeric) && mv != "--" {
        // A bare annotation such as "!", "+-" or "=".
        if let Some(nag) = nag {
            game.node_mut(at).nags.push(nag);
        }
        return Ok(at);
    }

    let next = if matches!(mv, "--" | "Z0" | "z0" | "null" | "@@@@") {
        game.add_null(at)
    } else {
        let setup = &game.node(at).setup;
        let place = format!(
            "Move {}{}",
            setup.fullmove_number,
            if setup.turn.is_white() { "." } else { "..." }
        );
        // A pass may leave the opponent in check, so do not insist on a
        // position that could be analysed.
        let turn = setup.turn;
        let previous = match game.node(at).kind {
            NodeKind::Null => game.parent(at),
            _ => None,
        };
        match previous.filter(|_| game.position(at).is_err()) {
            Some(before) => {
                let pos = game.position(before).map_err(|p| describe(&place, &p))?;
                let found =
                    pos.with_turn(turn).parse_san(mv).map_err(|e| format!("{place} {e}."))?;
                game.add_move_by(before, turn, found)
            }
            None => {
                let pos = game.position(at).map_err(|p| describe(&place, &p))?;
                let found = pos.parse_san(mv).map_err(|e| format!("{place} {e}."))?;
                game.add_move(at, found)
            }
        }
        .ok_or_else(|| format!("{place} '{mv}' is not a legal move here."))?
    };
    game.node_mut(next).nags.extend(nag);
    Ok(next)
}

fn describe(place: &str, problems: &[crate::Problem]) -> String {
    let text: Vec<String> = problems.iter().map(ToString::to_string).collect();
    format!("{place} cannot be played: {}", text.join(" "))
}

/// The annotation glyph for a brilliant move.
pub const BRILLIANT: u8 = 3;

/// Conventional symbol for the most common annotation glyphs.
pub fn nag_symbol(nag: u8) -> Option<&'static str> {
    Some(match nag {
        1 => "!",
        2 => "?",
        3 => "!!",
        4 => "??",
        5 => "!?",
        6 => "?!",
        10 => "=",
        13 => "∞",
        14 => "⩲",
        15 => "⩱",
        16 => "±",
        17 => "∓",
        18 => "+−",
        19 => "−+",
        _ => return None,
    })
}

/// Writes the part of the game that starts at a root or edit node. Boards that
/// were edited further on cannot be expressed in the same PGN game and are left
/// out.
pub fn write(game: &Game, start: NodeId) -> String {
    let start_node = game.node(start);
    let end = line_end_within_segment(game, start);
    let result = match game.outcome(end) {
        Some(outcome) => outcome.result(),
        None if start == Game::ROOT => game.result.as_str(),
        None => "*",
    };

    let mut out = String::new();
    let mut tag = |name: &str, value: &str| {
        let value = value.replace('\\', "\\\\").replace('"', "\\\"").replace(['\n', '\r'], " ");
        let _ = writeln!(out, "[{name} \"{value}\"]");
    };
    for (name, default) in ROSTER {
        tag(name, game.tag(name).unwrap_or(default));
    }
    tag("Result", result);
    for (name, value) in &game.tags {
        if !ROSTER.iter().any(|(k, _)| k.eq_ignore_ascii_case(name)) {
            tag(name, value);
        }
    }
    let fen = start_node.setup.to_fen();
    if fen != START_FEN {
        tag("SetUp", "1");
        tag("FEN", &fen);
    }

    let mut tokens = Vec::new();
    push_comment(&mut tokens, &start_node.comment);
    write_line(game, start, true, &mut tokens);
    tokens.push(result.to_string());

    out.push('\n');
    let mut column = 0;
    for token in tokens {
        for word in token.split(' ') {
            let width = word.chars().count();
            if column > 0 && column + 1 + width > 80 {
                out.push('\n');
                column = 0;
            } else if column > 0 {
                out.push(' ');
                column += 1;
            }
            out.push_str(word);
            column += width;
        }
    }
    out.push('\n');
    out
}

/// Continuations that belong to the same PGN game.
fn continuations(game: &Game, id: NodeId) -> Vec<NodeId> {
    let children = &game.node(id).children;
    children.iter().copied().filter(|c| game.node(*c).kind != NodeKind::Edit).collect()
}

fn line_end_within_segment(game: &Game, mut id: NodeId) -> NodeId {
    while let Some(next) = continuations(game, id).first() {
        id = *next;
    }
    id
}

fn push_comment(tokens: &mut Vec<String>, comment: &str) {
    if !comment.is_empty() {
        tokens.push(format!("{{{}}}", comment.replace('}', ")")));
    }
}

/// Emits the moves after `from`, recursing only into side variations. Black's
/// moves get a number when `need_number` is set or something interrupts them.
fn write_line(game: &Game, from: NodeId, mut need_number: bool, tokens: &mut Vec<String>) {
    let mut at = from;
    loop {
        let children = continuations(game, at);
        let Some((&main, variations)) = children.split_first() else { return };
        write_move(game, main, need_number, tokens);
        need_number = !game.node(main).comment.is_empty();
        for &variation in variations {
            let start = tokens.len();
            write_move(game, variation, true, tokens);
            write_line(game, variation, !game.node(variation).comment.is_empty(), tokens);
            tokens[start].insert(0, '(');
            if let Some(last) = tokens.last_mut() {
                last.push(')');
            }
            need_number = true;
        }
        at = main;
    }
}

fn write_move(game: &Game, id: NodeId, need_number: bool, tokens: &mut Vec<String>) {
    let node = game.node(id);
    let Some(parent) = node.parent else { return };
    let before = &game.node(parent).setup;
    if before.turn == Color::White {
        tokens.push(format!("{}.", before.fullmove_number));
    } else if need_number {
        tokens.push(format!("{}...", before.fullmove_number));
    }
    tokens.push(node.san.clone());
    for nag in &node.nags {
        tokens.push(format!("${nag}"));
    }
    push_comment(tokens, &node.comment);
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPERA: &str = r#"[Event "Paris Opera"]
[Site "Paris FRA"]
[Date "1858.??.??"]
[Round "?"]
[White "Morphy, Paul"]
[Black "Duke Karl / Count Isouard"]
[Result "1-0"]
[ECO "C41"]

1.e4 e5 2.Nf3 d6 3.d4 Bg4 {This is a weak move already.} 4.dxe5 Bxf3 5.Qxf3 dxe5
6.Bc4 Nf6 7.Qb3 Qe7 8.Nc3 c6 9.Bg5 b5?! 10.Nxb5 cxb5 11.Bxb5+ Nbd7 12.O-O-O Rd8
13.Rxd7! Rxd7 14.Rd1 Qe6 15.Bxd7+ Nxd7 16.Qb8+!! Nxb8 17.Rd8# 1-0
"#;

    fn parse_one(text: &str) -> ParsedGame {
        let games = split(text);
        assert_eq!(games.len(), 1, "{games:?}");
        games[0].parse().unwrap()
    }

    fn mainline(game: &Game) -> String {
        let path = game.path(game.line_end(Game::ROOT));
        path[1..].iter().map(|id| game.node(*id).san.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn reads_a_classic() {
        let parsed = parse_one(OPERA);
        assert_eq!(parsed.error, None);
        let game = parsed.game;
        assert_eq!(game.tag("White"), Some("Morphy, Paul"));
        assert_eq!(game.result, "1-0");
        let end = game.line_end(Game::ROOT);
        assert_eq!(game.path(end).len(), 1 + 33);
        assert_eq!(
            game.node(end).setup.to_fen(),
            "1n1Rkb1r/p4ppp/4q3/4p1B1/4P3/8/PPP2PPP/2K5 b k - 1 17"
        );
        assert_eq!(game.outcome(end).unwrap().result(), "1-0");
    }

    #[test]
    fn writes_what_it_read() {
        let game = parse_one(OPERA).game;
        let text = write(&game, Game::ROOT);
        assert!(text.contains("[ECO \"C41\"]"));
        let one_line = text.replace('\n', " ");
        assert!(one_line.contains("3. d4 Bg4 {This is a weak move already.} 4. dxe5"), "{text}");
        assert!(text.lines().all(|l| l.len() <= 80));
        let again = parse_one(&text).game;
        assert_eq!(mainline(&again), mainline(&game));
        assert_eq!(write(&again, Game::ROOT), text);
    }

    #[test]
    fn variations_comments_and_glyphs_survive() {
        let text = "1. e4 {best by test} e5 (1... c5 2. Nf3 (2. c3 $5 d5) 2... d6) 2. Nf3 $1 \
                    Nc6 ; line comment\n 3. Bb5 a6 (3... Nf6) *";
        let parsed = parse_one(text);
        assert_eq!(parsed.error, None);
        let written = write(&parsed.game, Game::ROOT);
        let body = written.split("\n\n").nth(1).unwrap().replace('\n', " ");
        assert_eq!(
            body.trim(),
            "1. e4 {best by test} 1... e5 (1... c5 2. Nf3 (2. c3 $5 d5) 2... d6) 2. Nf3 $1 Nc6 \
             {line comment} 3. Bb5 a6 (3... Nf6) *"
        );
        let again = parse_one(&written);
        assert_eq!(write(&again.game, Game::ROOT), written);
    }

    #[test]
    fn what_introduces_a_variation_stays_there() {
        let text = "1. e4 {Yes.} e5 ({Or this:} {the} 1... c5 {Sicilian}) ({nothing}) 2. Nf3 *";
        let parsed = parse_one(text);
        assert_eq!(parsed.error, None);
        let written = write(&parsed.game, Game::ROOT).replace('\n', " ");
        let expected = "1. e4 {Yes.} 1... e5 (1... c5 {Or this: the Sicilian}) 2. Nf3 *";
        assert!(written.ends_with(&format!("{expected} ")), "{written}");
    }

    #[test]
    fn unusual_spellings_are_understood() {
        let parsed = parse_one("1.e4$1 e5$2$10 2.Nf3 $14 0-0-0?");
        assert_eq!(mainline(&parsed.game), "e4 e5 Nf3");
        let e4 = parsed.game.next(Game::ROOT).unwrap();
        let e5 = parsed.game.next(e4).unwrap();
        assert_eq!(
            (&parsed.game.node(e4).nags[..], &parsed.game.node(e5).nags[..]),
            (&[1][..], &[2, 10][..])
        );
        let parsed = parse_one("1. e2–e4 e5 2. Nf3 Nf6 3. Bc4 Bc5 4. 0–0 O—O 0–1");
        assert_eq!(
            (mainline(&parsed.game).as_str(), parsed.error),
            ("e4 e5 Nf3 Nf6 Bc4 Bc5 O-O O-O", None)
        );
        assert_eq!(parsed.game.result, "0-1");
        for draw in ["1/2", "½-½", "½–½", "½", "1/2-1/2", "1/2–1/2"] {
            let parsed = parse_one(&format!("[Result \"{draw}\"]\n\n1. e4 e5 {draw}"));
            assert_eq!((parsed.error, parsed.game.result.as_str()), (None, "1/2-1/2"), "{draw}");
            let games = format!("1. e4 {draw}\n\n[White \"A\"]\n\n1. d4 {draw}\n");
            assert_eq!(split(&games).len(), 2, "{draw}");
        }
    }

    #[test]
    fn custom_start_position() {
        let text =
            "[SetUp \"1\"]\n[FEN \"4k3/8/8/8/8/8/4P3/4K3 b - - 0 30\"]\n\n30... Kd7 31. e4 *";
        let parsed = parse_one(text);
        assert_eq!(parsed.error, None);
        assert_eq!(mainline(&parsed.game), "Kd7 e4");
        let written = write(&parsed.game, Game::ROOT);
        assert!(written.contains("[FEN \"4k3/8/8/8/8/8/4P3/4K3 b - - 0 30\"]"), "{written}");
        assert!(written.contains("30... Kd7 31. e4 *"), "{written}");
    }

    #[test]
    fn several_games_in_one_file() {
        let text = format!("{OPERA}\n{OPERA}\n1. d4 d5 0-1\n\n1. c4 *\n\n[Event \"last\"]\n\n*\n");
        let games = split(&text);
        assert_eq!(games.len(), 5);
        assert_eq!(games[0].title(), "Morphy, Paul - Duke Karl / Count Isouard  1-0  (1858)");
        assert_eq!(mainline(&games[2].parse().unwrap().game), "d4 d5");
        assert_eq!(games[2].parse().unwrap().game.result, "0-1");
        assert_eq!(games[4].tag("Event"), Some("last"));
    }

    #[test]
    fn errors_keep_the_readable_part() {
        let parsed = parse_one("1. e4 e5 2. Nf3 Nf9 3. Bb5 *");
        assert_eq!(mainline(&parsed.game), "e4 e5 Nf3");
        assert_eq!(parsed.error.unwrap(), "Move 2... 'Nf9' is not a chess move.");
        let parsed = parse_one("1. e4 e5 2. Ke3 *");
        assert_eq!(parsed.error.unwrap(), "Move 2. 'Ke3' is not a legal move here.");
        assert!(parse_one("1. e4 (1. d4").error.is_some());
        assert!(parse_one("1. e4 ) e5").error.is_some());
        assert!(parse_one("( 1. e4 )").error.is_some());
        assert!(split("[FEN \"nonsense\"]\n\n1. e4 *")[0].parse().is_err());
    }

    #[test]
    fn junk_never_panics() {
        for text in [
            "",
            "   ",
            "[",
            "[[[",
            "[Event",
            "[Event \"x",
            "{",
            "1.",
            "$",
            "$999",
            "hello world",
            "♔♕♖",
            "1. e4 {unterminated",
            "%escape\n1. e4",
            "[A \"\\\"]\n",
            "((((((((((",
        ] {
            for raw in split(text) {
                let _ = raw.title();
                let _ = raw.parse();
            }
        }
        assert!(split("").is_empty());
        assert_eq!(mainline(&parse_one("%skip me\n1. e4 ! e5 +- *").game), "e4 e5");
    }

    #[test]
    fn tags_with_quotes_round_trip() {
        let mut game = Game::default();
        game.tags.push(("Event".into(), "The \"Big\" \\ one".into()));
        let text = write(&game, Game::ROOT);
        assert_eq!(parse_one(&text).game.tag("Event"), Some("The \"Big\" \\ one"));
    }

    #[test]
    fn passes_round_trip() {
        let parsed = parse_one("1. e4 -- 2. d4 -- 3. Nf3 d5 *");
        assert_eq!(parsed.error, None);
        assert_eq!(mainline(&parsed.game), "e4 -- d4 -- Nf3 d5");
        let written = write(&parsed.game, Game::ROOT);
        assert!(written.contains("1. e4 -- 2. d4 -- 3. Nf3 d5 *"), "{written}");
        // Passing while in check, then moving another piece.
        let parsed = parse_one("1. e4 f6 2. Qh5+ -- 3. Nf3 *");
        assert_eq!(parsed.error, None);
        assert_eq!(mainline(&parsed.game), "e4 f6 Qh5+ -- Nf3+");
    }

    #[test]
    fn an_edited_board_is_a_game_of_its_own() {
        let mut game = parse_one("1. e4 e5 *").game;
        let e4 = game.next(Game::ROOT).unwrap();
        let edit = game.add_edit(e4, Setup::from_fen("8/8/8/8/8/8/8/K6k w - - 0 1").unwrap());
        let mv = game.position(edit).unwrap().parse_san("Kb1").unwrap();
        game.add_move(edit, mv).unwrap();
        assert!(!write(&game, Game::ROOT).contains("Kb1"));
        assert_eq!(mainline(&parse_one(&write(&game, edit)).game), "Kb1");
    }
}
