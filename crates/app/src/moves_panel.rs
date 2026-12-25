//! The moves of the game.

use crate::review::Judgement;
use crate::session::Session;
use crate::theme;
use crate::widgets::dim;
use eframe::egui::{
    self, Align, Align2, Button, Color32, CornerRadius, Response, RichText, Sense, Ui, vec2,
};
use egui_phosphor::regular as icons;
use ferrum_core::{Color, Game, NodeId, NodeKind, Setup, pgn};
use std::collections::HashMap;

/// What the user asked for in the move list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MoveListAction {
    Show(NodeId),
    Delete(NodeId),
}

/// Who played the game and in which year, if that is known.
pub fn title(game: &Game) -> Option<String> {
    let tag = |name| game.tag(name).map(str::trim).filter(|v| !v.is_empty() && !v.starts_with('?'));
    let (white, black) = (tag("White"), tag("Black"));
    if white.is_none() && black.is_none() {
        return None;
    }
    let mut text = format!("{} - {}", white.unwrap_or("?"), black.unwrap_or("?"));
    let year = tag("Date").and_then(|date| date.get(..4));
    if let Some(year) = year.filter(|y| y.bytes().all(|b| b.is_ascii_digit())) {
        text.push_str(&format!(", {year}"));
    }
    Some(text)
}

/// What people want to read of a comment. Chess sites also write notes for programs
/// into it, such as the time that was left: `[%clk 0:09:58]`.
fn readable(comment: &str) -> String {
    let mut text = String::new();
    let mut rest = comment;
    while let Some((before, note)) = rest.split_once("[%") {
        text.push_str(before);
        rest = note.split_once(']').map_or("", |(_, after)| after);
    }
    text.push_str(rest);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub struct MoveList<'a> {
    session: &'a Session,
    /// What the review has found out so far.
    judgements: &'a HashMap<NodeId, Judgement>,
    /// Scroll the current move into view.
    pub follow: bool,
    action: Option<MoveListAction>,
}

/// One line of the main table.
#[derive(Default)]
struct Row {
    number: u32,
    white: Option<NodeId>,
    black: Option<NodeId>,
    /// Nothing follows after this row.
    is_last: bool,
}

impl<'a> MoveList<'a> {
    pub fn new(
        session: &'a Session,
        judgements: &'a HashMap<NodeId, Judgement>,
        follow: bool,
    ) -> Self {
        MoveList { session, judgements, follow, action: None }
    }

    pub fn show(mut self, ui: &mut Ui) -> Option<MoveListAction> {
        let game = self.session.game();
        ui.spacing_mut().item_spacing = vec2(4.0, 2.0);

        // Everybody knows the usual starting position.
        if game.node(Game::ROOT).setup != Setup::standard() {
            self.start_label(ui, Game::ROOT);
        } else if self.follow && self.session.current() == Game::ROOT {
            ui.scroll_to_cursor(Some(Align::Min));
        }
        self.comment(ui, &readable(&game.node(Game::ROOT).comment));

        let mut row = Row::default();
        let mut at = Game::ROOT;
        while let Some(next) = game.next(at) {
            let node = game.node(next);
            match node.kind {
                NodeKind::Move(_) => {
                    let before = &game.node(at).setup;
                    let white = before.turn == Color::White;
                    // Either side can move several times in a row.
                    if white || row.black.is_some() {
                        self.flush(ui, &mut row);
                    }
                    if row.white.is_none() {
                        row.number = before.fullmove_number;
                    }
                    *(if white { &mut row.white } else { &mut row.black }) = Some(next);
                }
                NodeKind::Null => {}
                NodeKind::Edit | NodeKind::Root => {
                    self.flush(ui, &mut row);
                    self.start_label(ui, next);
                }
            }
            let comment = readable(&node.comment);
            if !comment.is_empty() {
                self.flush(ui, &mut row);
                self.comment(ui, &comment);
            }
            at = next;
        }
        // The line ends with White's move; nothing is missing there.
        row.is_last = true;
        self.flush(ui, &mut row);
        self.action
    }

    /// Entry for a starting position: the root or an edited board.
    fn start_label(&mut self, ui: &mut Ui, id: NodeId) {
        let node = self.session.game().node(id);
        let text = if node.kind == NodeKind::Edit {
            format!("{}  Edited position", icons::PENCIL_SIMPLE)
        } else {
            format!("{}  Custom position", icons::FLAG)
        };
        let response = self.entry(ui, id, RichText::new(text).size(12.5), 0.0);
        if id != Game::ROOT {
            self.menu(&response, id);
        }
    }

    fn flush(&mut self, ui: &mut Ui, row: &mut Row) {
        let row = std::mem::take(row);
        if row.white.is_none() && row.black.is_none() {
            return;
        }
        ui.horizontal(|ui| {
            let height = 26.0;
            ui.allocate_ui_with_layout(
                vec2(34.0, height),
                egui::Layout::right_to_left(Align::Center),
                |ui| {
                    ui.set_min_size(vec2(34.0, height));
                    ui.label(RichText::new(format!("{}.", row.number)).color(theme::TEXT_FAINT));
                },
            );
            let width = (ui.available_width() - 4.0) / 2.0;
            for cell in [row.white, row.black] {
                match cell {
                    Some(id) => self.move_cell(ui, id, width),
                    None if row.is_last && row.white.is_some() => {}
                    None => {
                        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
                        let at = rect.left_center() + vec2(ui.spacing().button_padding.x, 0.0);
                        let font = theme::medium(14.0);
                        ui.painter().text(at, Align2::LEFT_CENTER, "...", font, theme::TEXT_FAINT);
                    }
                }
            }
        });
    }

    fn move_cell(&mut self, ui: &mut Ui, id: NodeId, width: f32) {
        let text = RichText::new(self.label(id)).font(theme::medium(14.0));
        let response = self.entry(ui, id, text, width);
        self.menu(&response, id);
    }

    fn label(&self, id: NodeId) -> String {
        let node = self.session.game().node(id);
        let mut text = node.san.clone();
        // The first six are about how good the move was, and the review knows better.
        let judgement = self.judgements.get(&id);
        text.push_str(judgement.map_or("", |judgement| judgement.verdict.sign()));
        let nags = node.nags.iter().filter(|nag| judgement.is_none() || **nag > 6);
        for symbol in nags.filter_map(|nag| pgn::nag_symbol(*nag)) {
            text.push_str(symbol);
        }
        text
    }

    /// The colour of moves that stand out.
    fn color(&self, id: NodeId) -> Color32 {
        let verdict = self.judgements.get(&id).map(|judgement| judgement.verdict);
        let brilliant = self.session.game().node(id).nags.contains(&pgn::BRILLIANT);
        match verdict {
            Some(verdict) if verdict.stands_out() => verdict.color(),
            None if brilliant => theme::BRILLIANT,
            _ => theme::TEXT,
        }
    }

    /// A clickable move or position.
    fn entry(&mut self, ui: &mut Ui, id: NodeId, text: RichText, width: f32) -> Response {
        let current = self.session.current() == id;
        let fill = if current { theme::RAISED_HOVER } else { Color32::TRANSPARENT };
        let color = match self.color(id) {
            theme::TEXT if current => Color32::WHITE,
            color => color,
        };
        let mut button =
            Button::new(text.color(color)).fill(fill).corner_radius(CornerRadius::same(5));
        if width > 0.0 {
            // An empty text on the right pushes the move to the left.
            button = button.min_size(vec2(width, 26.0)).right_text("");
        }
        let response = ui.add(button);
        let name = self.label(id);
        if !name.is_empty() {
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, current, &name)
            });
        }
        if response.clicked() {
            self.action = Some(MoveListAction::Show(id));
        }
        if current && self.follow {
            response.scroll_to_me(Some(Align::Center));
        }
        response
    }

    fn menu(&mut self, response: &Response, id: NodeId) {
        response.context_menu(|ui| {
            if ui.button("Delete from here").clicked() {
                self.action = Some(MoveListAction::Delete(id));
                ui.close();
            }
        });
    }

    fn comment(&self, ui: &mut Ui, text: &str) {
        if text.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.add_space(38.0);
            ui.label(dim(text).size(12.5).italics());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_are_titled_with_what_is_known() {
        let title_of = |tags: &str| {
            let text = format!("{tags}\n\n1. e4 *\n");
            title(&pgn::split(&text)[0].parse().unwrap().game)
        };
        let names = "[White \"Morphy, Paul\"]\n[Black \"Isouard\"]\n";
        assert_eq!(title_of(names).unwrap(), "Morphy, Paul - Isouard");
        let dated = format!("{names}[Date \"1858.??.??\"]");
        assert_eq!(title_of(&dated).unwrap(), "Morphy, Paul - Isouard, 1858");
        let undated = format!("{names}[Date \"????.??.??\"]");
        assert_eq!(title_of(&undated).unwrap(), "Morphy, Paul - Isouard");
        assert_eq!(title_of("[White \"Morphy\"]").unwrap(), "Morphy - ?");
        assert_eq!(title_of("[White \"?\"]\n[Black \"?\"]"), None);
    }

    #[test]
    fn comments_are_shown_without_notes_for_programs() {
        assert_eq!(readable("[%clk 0:03:00]"), "");
        assert_eq!(readable("[%eval 0.25] [%clk 0:02:59]"), "");
        assert_eq!(readable("Too [%csl Rd4] slow. [%clk 0:01:07]"), "Too slow.");
        assert_eq!(
            readable("Better is 5. d4 [Fischer] by 10%"),
            "Better is 5. d4 [Fischer] by 10%"
        );
        assert_eq!(readable("cut off [%clk 0:0"), "cut off");
    }
}
