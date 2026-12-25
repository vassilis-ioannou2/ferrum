//! Shows the review: the course of the game, and what the last move was worth.

use crate::board::Sign;
use crate::review::{Summary, Verdict};
use crate::session::Session;
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Mesh, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2,
    vec2,
};
use ferrum_core::{Color, Move, NodeId};

/// The graph of a short game does not fill the whole width, so that it grows to the
/// right like the game does.
const LEAST_STEPS: usize = 40;

/// Space for the accuracy, to the right of the graph.
const ACCURACY_WIDTH: f32 = 52.0;

/// With less space than this, everything stands on one line.
const LOW: f32 = 240.0;

/// What the user wants to see.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReviewAction {
    /// The position that was clicked in the graph.
    Show(NodeId),
    /// The move that would have been better, as long as the pointer is on it.
    PointAt(Move),
}

/// Draws everything. `about` is the move to comment on.
pub fn show(
    ui: &mut Ui,
    summary: &Summary,
    session: &Session,
    about: Option<NodeId>,
) -> Option<ReviewAction> {
    let low = ui.available_height() < LOW;
    let height = (ui.available_height() * 0.25).clamp(34.0, 64.0);
    ui.spacing_mut().item_spacing = Vec2::splat(8.0);
    let clicked = ui.horizontal(|ui| {
        let width = ui.available_width() - ACCURACY_WIDTH - 8.0;
        let clicked = graph(ui, summary, session, vec2(width, height));
        accuracy(ui, summary, height);
        clicked
    });
    let height = if low { 28.0 } else { 46.0 };
    let better = ui.horizontal(|ui| comment(ui, summary, session, about, height)).inner;
    clicked.inner.map(ReviewAction::Show).or(better.map(ReviewAction::PointAt))
}

/// White's chances to win throughout the game. The light part belongs to White.
fn graph(ui: &mut Ui, summary: &Summary, session: &Session, size: Vec2) -> Option<NodeId> {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Image, true, "The course of the game")
    });
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(4), theme::BLACK_SHARE);
    let line = &summary.line;
    let steps = line.len().saturating_sub(1).max(LEAST_STEPS);
    let x = |i: usize| rect.left() + rect.width() * i as f32 / steps as f32;
    let y = |chances: f32| rect.bottom() - rect.height() * chances;

    let points: Vec<_> =
        line.iter().enumerate().filter_map(|(i, (_, c))| Some((i, (*c)?))).collect();
    let mut area = Mesh::default();
    for pair in points.windows(2) {
        // There is nothing to see where nobody has looked yet.
        let [(i, a), (j, b)] = pair else { continue };
        if j - i > 1 {
            continue;
        }
        let first = area.vertices.len() as u32;
        for (at, height) in [(*i, y(*a)), (*i, rect.bottom()), (*j, y(*b)), (*j, rect.bottom())] {
            area.colored_vertex(pos2(x(at), height), theme::WHITE_SHARE);
        }
        area.add_triangle(first, first + 1, first + 2);
        area.add_triangle(first + 1, first + 2, first + 3);
    }
    painter.add(area);
    painter.hline(rect.x_range(), rect.center().y, Stroke::new(1.0, theme::ACCENT));

    if let Some(here) = line.iter().position(|(id, _)| *id == session.current()) {
        painter.vline(x(here), rect.y_range(), Stroke::new(1.5, theme::PRIMARY));
    }
    // What stands out: the brilliant moves and the bad ones.
    for (i, chances) in &points {
        let verdict = summary.judgements.get(&line[*i].0).map(|judgement| judgement.verdict);
        if let Some(verdict) = verdict.filter(|verdict| verdict.stands_out()) {
            let at = pos2(x(*i), y(*chances))
                .clamp(rect.min + vec2(3.5, 3.5), rect.max - vec2(3.5, 3.5));
            painter.circle(at, 3.0, verdict.color(), Stroke::new(1.0, theme::PANEL));
        }
    }

    let step = (response.hover_pos()?.x - rect.left()) / rect.width() * steps as f32;
    let (node, _) = *line.get(step.round() as usize).or(line.last())?;
    let text = describe(session, node, summary);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(text);
    response.clicked().then_some(node)
}

/// A move with its number and the sign it has earned, such as `12... Nf6?`.
fn describe(session: &Session, id: NodeId, summary: &Summary) -> String {
    let game = session.game();
    let node = game.node(id);
    let Some(before) = node.parent.filter(|_| !node.san.is_empty()) else {
        return "The beginning".into();
    };
    let setup = &game.node(before).setup;
    let dots = if setup.turn == Color::White { "." } else { "..." };
    let sign = summary.judgements.get(&id).map_or("", |judgement| judgement.verdict.sign());
    format!("{}{dots} {}{sign}", setup.fullmove_number, node.san)
}

/// How close to the best moves White and Black came. Black's part of the graph is at
/// the top, and the dots look like the one that shows whose turn it is.
fn accuracy(ui: &mut Ui, summary: &Summary, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ACCURACY_WIDTH, height), Sense::hover());
    let [white, black] = summary.accuracy;
    let (top, bottom) = rect.split_top_bottom_at_fraction(0.5);
    let dark = Color32::from_rgb(12, 13, 16);
    for (name, color, accuracy, rect) in
        [("Black", dark, black, top), ("White", Color32::WHITE, white, bottom)]
    {
        let Some(accuracy) = accuracy else { continue };
        let text = format!("{accuracy:.0}%");
        let response = ui.interact(rect, ui.scope_id().with(name), Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
        let stroke = Stroke::new(1.0, theme::TEXT_FAINT);
        let painter = ui.painter();
        painter.circle(rect.left_center() + vec2(7.0, 0.0), 4.5, color, stroke);
        let at = rect.left_center() + vec2(17.0, 0.0);
        painter.text(at, Align2::LEFT_CENTER, text, theme::medium(13.0), theme::TEXT);
        response.on_hover_text(format!(
            "{name}'s accuracy: how close all moves together came to the best ones. 100% is \
             perfect."
        ));
    }
}

/// What was played and what would have been best, next to each other. Returns the
/// latter as long as the pointer is on it.
fn comment(
    ui: &mut Ui,
    summary: &Summary,
    session: &Session,
    about: Option<NodeId>,
    height: f32,
) -> Option<Move> {
    let width = ui.available_width();
    let game = session.game();
    let Some((id, judgement)) = about.and_then(|id| Some((id, summary.judgements.get(&id)?)))
    else {
        let text = match summary.waiting {
            _ if about.is_none() && session.is_at_end() => {
                "Judges every move as soon as it is played".into()
            }
            0 if about.is_none() => "Go through the moves to see how good they were".into(),
            0 => "There is nothing to say about this move".into(),
            1 | 2 => "Looking at this move".into(),
            n => format!("Looking at the game, {n} positions left"),
        };
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
        ui.painter().rect_filled(rect, CornerRadius::same(7), theme::CARD);
        let at = rect.left_center() + vec2(12.0, 0.0);
        let font = theme::regular(13.0);
        ui.painter().text(at, Align2::LEFT_CENTER, text, font, theme::TEXT_DIM);
        return None;
    };
    let verdict = judgement.verdict;
    let better = judgement.better.filter(|_| verdict != Verdict::Brilliant).and_then(|mv| {
        let before = game.position(game.parent(id)?).ok()?;
        Some((mv, before.san(mv)))
    });
    let played = Card {
        mark: verdict.mark(),
        color: verdict.color(),
        caption: "Played",
        remark: verdict.name(),
        mv: &game.node(id).san,
    };
    let Some((mv, san)) = better else {
        played.show(ui, vec2(width, height));
        return None;
    };
    let size = vec2((width - ui.spacing().item_spacing.x) / 2.0, height);
    played.show(ui, size);
    let best = Card {
        mark: Verdict::Best.mark(),
        color: Verdict::Best.color(),
        caption: "Best move",
        remark: "",
        mv: &san,
    };
    best.show(ui, size).hovered().then_some(mv)
}

/// A move in a box of its own colour.
struct Card<'a> {
    mark: Sign,
    color: Color32,
    caption: &'a str,
    remark: &'a str,
    mv: &'a str,
}

impl Card<'_> {
    fn show(&self, ui: &mut Ui, size: Vec2) -> Response {
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        response.widget_info(|| {
            let text = [self.caption, self.mv, self.remark].join(" ");
            egui::WidgetInfo::labeled(egui::Role::Label, true, text.trim())
        });
        let painter = ui.painter_at(rect);
        let corners = CornerRadius::same(7);
        painter.rect_filled(rect, corners, theme::PANEL.lerp_to_gamma(self.color, 0.26));
        let edge = Stroke::new(1.0, theme::PANEL.lerp_to_gamma(self.color, 0.75));
        painter.rect_stroke(rect, corners, edge, StrokeKind::Inside);

        let radius = size.y * 0.29;
        let badge = pos2(rect.left() + size.y * 0.46, rect.center().y);
        self.mark.paint(&painter, badge, radius, self.color);

        let left = badge.x + radius + 9.0;
        let light = self.color.lerp_to_gamma(Color32::WHITE, 0.45);
        let text = |text: &str, font, color| painter.layout_no_wrap(text.into(), font, color);
        let caption = text(self.caption, theme::medium(12.0), theme::TEXT_DIM);
        let remark = text(self.remark, theme::medium(12.0), light);
        if size.y < 40.0 {
            // On one line, the move comes first. The rest only has to fit.
            let mv = text(self.mv, theme::bold(14.0), Color32::WHITE);
            let addition = if self.remark.is_empty() { caption } else { remark };
            let mut x = left;
            for galley in [mv, addition] {
                let width = galley.size().x;
                if x == left || x + width <= rect.right() - 6.0 {
                    let y = rect.center().y - galley.size().y / 2.0;
                    painter.galley(pos2(x, y), galley, Color32::WHITE);
                }
                x += width + 7.0;
            }
        } else {
            let mv = text(self.mv, theme::bold(16.0), Color32::WHITE);
            let next = left + caption.size().x + 5.0;
            painter.galley(pos2(left, rect.top() + 6.0), caption, Color32::WHITE);
            painter.galley(pos2(next, rect.top() + 6.0), remark, Color32::WHITE);
            let y = rect.bottom() - 4.0 - mv.size().y;
            painter.galley(pos2(left, y), mv, Color32::WHITE);
        }
        response
    }
}
