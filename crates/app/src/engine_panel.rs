//! The engine's opinion: score, candidate moves and the evaluation bar.

use crate::analysis::{Candidate, Report, Status};
use crate::settings::Sides;
use crate::theme;
use crate::widgets::{dim, flat_button, primary_button};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Layout, Rect, RichText, Sense, Stroke, StrokeKind,
    Ui, UiBuilder, vec2,
};
use egui_phosphor::regular as icons;
use ferrum_core::{Color, Move, Outcome};
use ferrum_engine::Score;
use ferrum_engine::brilliant::Sacrifice;
use std::time::Duration;

const ROW_HEIGHT: f32 = 27.0;
const MINUS: char = '\u{2212}';

pub enum EngineAction {
    Start,
    Stop,
    /// Play the best move found so far.
    PlayBest,
    Play(Move),
    /// The pointer rests on this candidate.
    Preview(Move),
    /// Look for brilliant moves, or stop doing so.
    Brilliant(bool),
    /// Show the best moves of these sides, and hide those of the others.
    Show(Sides),
}

/// Everything the panel shows.
pub struct EngineView<'a> {
    pub report: Option<&'a Report>,
    pub status: Status,
    pub outcome: Option<Outcome>,
    /// The position can be analysed at all.
    pub available: bool,
    /// The side to move.
    pub color: Color,
    /// The engine plays by itself and is not to show any best moves. That takes no more
    /// than a line, which says whose turn it is.
    pub brief: Option<Turn>,
    /// The sides whose best moves are shown.
    pub shown: Sides,
    /// Rows to reserve, so that the panel does not jump around.
    pub lines: usize,
    /// The pointer has moved since the candidates changed. Nobody is pointing at what
    /// has just appeared below it.
    pub pointing: bool,
    /// The engine looks for brilliant moves.
    pub brilliant: bool,
}

/// Whose turn it is while the engine plays one side by itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Turn {
    /// The engine's, which is about to play.
    Engine,
    /// The engine's, but the game went on differently from here, or it was told to
    /// wait.
    EngineOnRequest,
    /// The other side's, whoever makes the moves for it.
    Other,
}

const HEADLINE_HEIGHT: f32 = 42.0;
/// What the box for brilliant moves needs next to the button, with a gap.
const BRILLIANT_BOX_WIDTH: f32 = 134.0;

impl EngineView<'_> {
    pub fn show(&self, ui: &mut Ui) -> Option<EngineAction> {
        let mut action = None;
        match self.brief {
            Some(turn) => {
                self.summary(ui, turn, &mut action);
                self.brilliant_box(ui, &mut action);
            }
            None => {
                self.headline(ui, &mut action);
                self.candidates(ui, &mut action);
                // What this button plays depends on the box next to it.
                ui.horizontal(|ui| {
                    let width = ui.available_width() - BRILLIANT_BOX_WIDTH;
                    self.play_button(ui, width, &mut action);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.brilliant_box(ui, &mut action);
                    });
                });
            }
        }
        self.shown_boxes(ui, &mut action);
        action
    }

    /// A button at the end of the line, and what is on the left of it. The line
    /// always has the same height, so that nothing below it moves.
    fn line(ui: &mut Ui, button: impl FnOnce(&mut Ui), contents: impl FnOnce(&mut Ui)) {
        let size = vec2(ui.available_width(), HEADLINE_HEIGHT);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let layout = Layout::right_to_left(Align::Center);
        ui.scope_builder(UiBuilder::new().max_rect(rect).layout(layout), |ui| {
            button(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), contents);
        });
    }

    /// One or two short lines of text, vertically centred. Returns the second.
    fn text(ui: &mut Ui, title: RichText, detail: String) -> Option<egui::Response> {
        let detail = (!detail.is_empty()).then(|| dim(detail).size(12.0));
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let style = ui.style().clone();
            let height =
                |text: &RichText| ui.fonts_mut(|fonts| text.font_height(fonts, &style)) + 1.0;
            let needed = height(&title) + detail.as_ref().map_or(0.0, height);
            ui.add_space(((HEADLINE_HEIGHT - needed) / 2.0).max(0.0));
            ui.add(egui::Label::new(title).truncate());
            detail.map(|detail| ui.add(egui::Label::new(detail).truncate()))
        })
        .inner
    }

    /// A single line that says what is going on.
    fn summary(&self, ui: &mut Ui, turn: Turn, action: &mut Option<EngineAction>) {
        let (title, detail) = match (self.outcome, turn) {
            (Some(outcome), _) => (result(outcome), outcome.to_string()),
            (None, _) if self.status == Status::Failed => (self.activity().into(), String::new()),
            (None, Turn::Engine) => ("Thinking".into(), self.numbers()),
            (None, Turn::Other) => {
                (format!("Waiting for {}'s move", self.color.name()), String::new())
            }
            (None, Turn::EngineOnRequest) => {
                // The button says it all.
                let size = vec2(ui.available_width(), HEADLINE_HEIGHT);
                ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                    self.play_button(ui, size.x, action);
                });
                return;
            }
        };
        let button = |ui: &mut Ui| {
            if self.outcome.is_none() && turn != Turn::Other {
                self.play_button(ui, 156.0, action);
            }
        };
        let title = RichText::new(title).font(theme::bold(20.0)).color(Color32::WHITE);
        Self::line(ui, button, |ui| _ = Self::text(ui, title, detail));
    }

    /// The evaluation in figures and in words.
    fn headline(&self, ui: &mut Ui, action: &mut Option<EngineAction>) {
        let best = self.report.and_then(Report::best);
        let (score, verdict) = match (self.outcome, best) {
            (Some(outcome), _) => (result(outcome), outcome.to_string()),
            (None, Some(best)) => (score_text(best.score), verdict(best.score)),
            (None, None) => ("–".into(), self.activity().to_string()),
        };
        let button = |ui: &mut Ui| {
            if !self.has_moves() {
                return;
            }
            let (icon, label, hint, wish) = match (self.status, self.report) {
                (Status::Running, _) => {
                    (icons::PAUSE, "Stop", "Stop the analysis (A)", EngineAction::Stop)
                }
                (_, report) => {
                    let label = if report.is_some() { "Continue" } else { "Start" };
                    let hint = "Analyse this position until stopped (A)";
                    (icons::PLAY, label, hint, EngineAction::Start)
                }
            };
            if flat_button(ui, icon, label, true).on_hover_text(hint).clicked() {
                *action = Some(wish);
            }
        };
        Self::line(ui, button, |ui| {
            ui.label(RichText::new(score).font(theme::bold(27.0)).color(Color32::WHITE));
            ui.add_space(4.0);
            let detail = if self.outcome.is_none() { self.numbers() } else { String::new() };
            let detail = Self::text(ui, RichText::new(verdict).font(theme::medium(13.5)), detail);
            if let Some((detail, report)) = detail.zip(self.report) {
                detail.on_hover_text(explanation(report));
            }
        });
    }

    /// There is something to analyse and to play.
    fn has_moves(&self) -> bool {
        self.available && self.outcome.is_none()
    }

    fn activity(&self) -> &'static str {
        match self.status {
            Status::Running => "Analysing",
            Status::Failed => "The analysis failed",
            _ if !self.available => "Not a legal position",
            _ => "Analysis is off",
        }
    }

    /// How far the search has come.
    fn numbers(&self) -> String {
        self.report.map_or_else(String::new, |r| {
            let speed = compact(r.nodes_per_second);
            format!("Depth {} \u{b7} {speed}/s \u{b7} {}", r.depth, clock(r.time))
        })
    }

    fn candidates(&self, ui: &mut Ui, action: &mut Option<EngineAction>) {
        let hidden = self.has_moves() && !self.shown.has(self.color);
        let candidates = match self.report {
            Some(report) if self.outcome.is_none() && !hidden => report.candidates.as_slice(),
            _ => &[],
        };
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for i in 0..self.lines {
                let size = vec2(ui.available_width(), ROW_HEIGHT);
                let Some(candidate) = candidates.get(i) else {
                    // Fewer legal moves than requested, nothing known yet, or a secret.
                    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_size(size);
                        if hidden && i == 0 {
                            ui.label(dim(format!(
                                "The best moves for {} are hidden",
                                self.color.name()
                            )));
                        }
                    });
                    continue;
                };
                let sacrifice = self.report.filter(|report| i == 0 && report.is_brilliant());
                let sacrifice = sacrifice.and_then(|report| report.sacrifice.as_ref());
                let (response, pointed_at) = self.candidate(ui, i, candidate, sacrifice, size);
                if response.clicked() {
                    *action = Some(EngineAction::Play(candidate.mv));
                } else if pointed_at && action.is_none() {
                    *action = Some(EngineAction::Preview(candidate.mv));
                }
            }
        });
    }

    /// A move that can be played. `sacrifice` is there if it is a brilliant one. Also tells
    /// whether somebody is pointing at it.
    fn candidate(
        &self,
        ui: &mut Ui,
        index: usize,
        c: &Candidate,
        sacrifice: Option<&Sacrifice>,
        size: egui::Vec2,
    ) -> (egui::Response, bool) {
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let pointed_at = response.hovered() && self.pointing;
        let name = if sacrifice.is_some() { format!("{}!!", c.san) } else { c.san.clone() };
        let label = format!("Play {name}");
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        if pointed_at {
            ui.painter().rect_filled(rect, CornerRadius::same(6), theme::RAISED);
            ui.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let painter = ui.painter().with_clip_rect(rect);
        // The dot has the colour of the arrow, if there is one.
        let has_arrow = index == 0 || pointed_at;
        let color = match sacrifice {
            Some(_) => theme::BRILLIANT,
            None if has_arrow => theme::line_color(index),
            None => theme::TEXT_FAINT,
        };
        let middle = rect.center().y;
        painter.circle_filled(egui::pos2(rect.left() + 9.0, middle), 4.5, color);
        let text = |x: f32, text: &str, font, color| {
            let at = egui::pos2(rect.left() + x, middle);
            painter.text(at, Align2::LEFT_CENTER, text, font, color)
        };
        text(22.0, &score_text(c.score), theme::medium(13.0), theme::TEXT);
        let strong = if sacrifice.is_some() { theme::BRILLIANT_TEXT } else { Color32::WHITE };
        let mv = text(78.0, &name, theme::medium(14.0), strong);

        let start = (mv.right() - rect.left() + 10.0).max(130.0);
        let mut job = egui::text::LayoutJob::simple_singleline(
            c.continuation.clone(),
            theme::regular(12.5),
            theme::TEXT_DIM,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - start - 6.0);
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let at = egui::pos2(rect.left() + start, middle - galley.size().y / 2.0);
        painter.galley(at, galley, theme::TEXT_DIM);

        let response = response.on_hover_ui(|ui| {
            ui.set_max_width(340.0);
            ui.label(RichText::new(format!("{}  {}", score_text(c.score), c.san)).strong());
            if !c.continuation.is_empty() {
                ui.label(&c.continuation);
            }
            if let Some(sacrifice) = sacrifice {
                ui.label(format!(
                    "A sacrifice. The chance that it is accepted is about {} %.",
                    sacrifice.chance
                ));
            }
            ui.label(dim("Click to play this move").size(12.0));
        });
        (response, pointed_at)
    }

    fn brilliant_box(&self, ui: &mut Ui, action: &mut Option<EngineAction>) {
        let mut on = self.brilliant;
        let hint = "Prefer sacrifices that are as good as the best move, or nearly. The engine \
                    still plays to win.";
        if ui.checkbox(&mut on, "Brilliant moves").on_hover_text(hint).changed() {
            *action = Some(EngineAction::Brilliant(on));
        }
    }

    fn shown_boxes(&self, ui: &mut Ui, action: &mut Option<EngineAction>) {
        let mut shown = self.shown;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.label("Show best moves for");
            for (on, color) in [(&mut shown.white, Color::White), (&mut shown.black, Color::Black)]
            {
                let hint = format!(
                    "Show what the engine would play for {}, in the list and on the board. This \
                     is remembered separately for Auto respond.",
                    color.name()
                );
                ui.checkbox(on, color.name()).on_hover_text(hint);
            }
        });
        if shown != self.shown {
            *action = Some(EngineAction::Show(shown));
        }
    }

    fn play_button(&self, ui: &mut Ui, width: f32, action: &mut Option<EngineAction>) {
        if primary_button(ui, icons::PLAY, "Play Best Move", self.has_moves(), width)
            .on_hover_text("Play the best move found so far, right now (Space)")
            .clicked()
        {
            *action = Some(EngineAction::PlayBest);
        }
    }
}

/// `1–0`, `0–1` or `½–½`.
fn result(outcome: Outcome) -> String {
    outcome.result().replace("1/2-1/2", "½–½").replace('-', "–")
}

/// Everything there is to know about a search, for those who want to know.
fn explanation(report: &Report) -> String {
    let mut text = format!(
        "Looked {} half-moves ahead, up to {} in important lines.\n{} positions in {}, {} per \
         second.",
        report.depth,
        report.seldepth,
        compact(report.nodes),
        clock(report.time),
        compact(report.nodes_per_second),
    );
    if let Some(Score::Cp(cp)) = report.best().map(|best| best.score) {
        text +=
            &format!("\nEvaluation: {} centipawns.", signed(cp, &cp.unsigned_abs().to_string()));
    }
    text
}

/// `+0.34`, `−1.20` or `M5`, from White's point of view.
pub fn score_text(score: Score) -> String {
    match score {
        Score::Cp(cp) => {
            let n = cp.unsigned_abs();
            signed(cp, &format!("{}.{:02}", n / 100, n % 100))
        }
        Score::Mate(n) if n < 0 => format!("{MINUS}M{}", -n),
        Score::Mate(n) => format!("M{n}"),
    }
}

fn signed(value: i32, digits: &str) -> String {
    match value {
        0 => digits.to_string(),
        v if v < 0 => format!("{MINUS}{digits}"),
        _ => format!("+{digits}"),
    }
}

/// The score in plain words.
fn verdict(score: Score) -> String {
    if let Score::Mate(n) = score {
        let side = if n > 0 { Color::White } else { Color::Black };
        return format!("{} mates in {}", side.name(), n.abs());
    }
    let expected = score.expected_points();
    let side = if expected >= 0.5 { Color::White } else { Color::Black }.name();
    match (expected - 0.5).abs() {
        x if x < 0.05 => "About equal".into(),
        x if x < 0.15 => format!("{side} is slightly better"),
        x if x < 0.30 => format!("{side} is better"),
        x if x < 0.43 => format!("{side} is much better"),
        _ => format!("{side} is winning"),
    }
}

/// `1.75M`, `812k` or `640`.
fn compact(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{}k", n / 1_000),
        1_000_000..100_000_000 => format!("{:.1}M", n as f64 / 1e6),
        100_000_000..1_000_000_000 => format!("{}M", n / 1_000_000),
        _ => format!("{:.1}B", n as f64 / 1e9),
    }
}

fn clock(time: Duration) -> String {
    match time.as_secs() {
        0..10 => format!("{:.1} s", time.as_secs_f64()),
        s @ 10..60 => format!("{s} s"),
        s => format!("{}:{:02}", s / 60, s % 60),
    }
}

/// What the evaluation bar shows, kept between positions so that it moves
/// smoothly instead of jumping back to the middle.
#[derive(Clone, Debug, PartialEq)]
pub struct EvalBar {
    /// White's expected share of the point.
    expected: f32,
    text: String,
    known: bool,
}

impl Default for EvalBar {
    fn default() -> Self {
        EvalBar { expected: 0.5, text: String::new(), known: false }
    }
}

impl EvalBar {
    pub fn set_score(&mut self, score: Score) {
        let text = match score {
            Score::Cp(cp) => {
                let tenths = (cp.abs() + 5) / 10;
                format!("{}.{}", tenths / 10, tenths % 10)
            }
            Score::Mate(n) => format!("M{}", n.abs()),
        };
        *self = EvalBar { expected: score.expected_points() as f32, text, known: true };
    }

    pub fn set_outcome(&mut self, outcome: Outcome) {
        let (expected, text) = match outcome {
            Outcome::Checkmate { winner: Color::White } => (1.0, "1"),
            Outcome::Checkmate { winner: Color::Black } => (0.0, "1"),
            _ => (0.5, "½"),
        };
        *self = EvalBar { expected, text: text.into(), known: true };
    }

    /// There is no evaluation and none is being worked on.
    pub fn clear(&mut self) {
        *self = EvalBar::default();
    }

    pub fn show(&self, ui: &mut Ui, rect: Rect, flipped: bool) {
        let id = egui::Id::unique("evaluation bar");
        let shown = ui.ctx().animate_value_with_time(id, self.expected, 0.35);
        let radius = CornerRadius::same(5);
        let (white, black) = if self.known {
            (theme::WHITE_SHARE, theme::BLACK_SHARE)
        } else {
            (Color32::from_rgb(0x6E, 0x74, 0x80), Color32::from_rgb(0x34, 0x39, 0x44))
        };
        let painter = ui.painter_at(rect.expand(1.0));
        painter.rect_filled(rect, radius, black);
        // White's part grows from White's side of the board.
        let height = rect.height() * shown;
        let part = if flipped {
            Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.top() + height))
        } else {
            Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - height), rect.max)
        };
        painter.with_clip_rect(part).rect_filled(rect, radius, white);
        let middle = rect.center().y;
        painter.hline(rect.x_range(), middle, Stroke::new(1.5, theme::ACCENT));
        painter.rect_stroke(rect, radius, Stroke::new(1.0, theme::BORDER), StrokeKind::Outside);

        // The number stands at the end of the side that is ahead.
        let white_ahead = self.expected >= 0.5;
        let at_bottom = white_ahead != flipped;
        let color = if white_ahead { Color32::from_rgb(0x20, 0x23, 0x2A) } else { theme::TEXT };
        let (at, anchor) = if at_bottom {
            (rect.center_bottom() - vec2(0.0, 5.0), Align2::CENTER_BOTTOM)
        } else {
            (rect.center_top() + vec2(0.0, 5.0), Align2::CENTER_TOP)
        };
        painter.text(at, anchor, &self.text, theme::bold(10.5), color);

        let response = ui.allocate_rect(rect, Sense::hover());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, "Evaluation")
        });
        if self.known {
            let percent = (self.expected * 100.0).round();
            response.on_hover_text(format!("White's expected score: {percent}%"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_read_naturally() {
        assert_eq!(score_text(Score::Cp(34)), "+0.34");
        assert_eq!(score_text(Score::Cp(-120)), "\u{2212}1.20");
        assert_eq!(score_text(Score::Cp(0)), "0.00");
        assert_eq!(score_text(Score::Mate(5)), "M5");
        assert_eq!(score_text(Score::Mate(-3)), "\u{2212}M3");
        assert_eq!(verdict(Score::Cp(3)), "About equal");
        assert_eq!(verdict(Score::Mate(-3)), "Black mates in 3");
        assert!(verdict(Score::Cp(900)).contains("White is winning"));
        assert!(verdict(Score::Cp(-40)).contains("Black is slightly better"));
    }

    #[test]
    fn numbers_are_compact() {
        assert_eq!(compact(640), "640");
        assert_eq!(compact(812_345), "812k");
        assert_eq!(compact(1_750_000), "1.8M");
        assert_eq!(compact(431_000_000), "431M");
        assert_eq!(compact(2_300_000_000), "2.3B");
        assert_eq!(clock(Duration::from_millis(7140)), "7.1 s");
        assert_eq!(clock(Duration::from_secs(75)), "1:15");
    }
}
