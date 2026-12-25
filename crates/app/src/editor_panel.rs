//! Controls for constructing arbitrary positions.

use crate::board::Tool;
use crate::pieces::PieceTextures;
use crate::session::Session;
use crate::theme;
use crate::widgets::{dim, divider, labeled_button, primary_button, row, segmented};
use eframe::egui::{
    self, ComboBox, CornerRadius, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
    vec2,
};
use egui_phosphor::regular as icons;
use ferrum_core::{CastlingRights, Color, Piece, PieceType, Setup, Warning};

/// What the editor panel wants the application to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditorAction {
    /// Start dragging a new piece onto the board.
    PickUp(Piece),
    Finish,
    Cancel,
}

const CAPTION_WIDTH: f32 = 104.0;

const ORDER: [PieceType; 6] = [
    PieceType::King,
    PieceType::Queen,
    PieceType::Rook,
    PieceType::Bishop,
    PieceType::Knight,
    PieceType::Pawn,
];

pub fn show(
    ui: &mut Ui,
    session: &mut Session,
    tool: &mut Tool,
    textures: &PieceTextures,
) -> Option<EditorAction> {
    let mut action = None;

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        for color in Color::ALL {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let size = ((ui.available_width() - 25.0) / 6.0).min(56.0);
                for kind in ORDER {
                    let piece = Piece::new(color, kind);
                    if palette_piece(ui, piece, size, tool, textures) {
                        action = Some(EditorAction::PickUp(piece));
                    }
                }
            });
        }
        ui.label(dim("Drag pieces onto the board. A right-click removes one.").size(12.0));
        ui.horizontal(|ui| {
            tool_button(ui, tool, Tool::Arrange, icons::HAND_GRABBING, "Move pieces");
            tool_button(ui, tool, Tool::Erase, icons::ERASER, "Remove pieces");
        });
    });
    divider(ui);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.horizontal(|ui| {
            if labeled_button(ui, icons::TRASH, "Clear board", true).clicked() {
                session.edit_clear();
            }
            if labeled_button(ui, icons::ARROW_COUNTER_CLOCKWISE, "Starting position", true)
                .clicked()
            {
                session.edit_reset();
            }
        });

        let mut turn = session.setup().turn;
        let sides = [(Color::White, "White"), (Color::Black, "Black")];
        if row(ui, "Side to move", CAPTION_WIDTH, |ui| segmented(ui, &mut turn, &sides)) {
            session.edit(|setup| {
                setup.turn = turn;
                // The target square belonged to the other side's last move.
                setup.en_passant = None;
            });
        }

        for color in Color::ALL {
            row(ui, &format!("{} castling", color.name()), CAPTION_WIDTH, |ui| {
                for (right, label) in [
                    (CastlingRights::king_side(color), "Kingside"),
                    (CastlingRights::queen_side(color), "Queenside"),
                ] {
                    let mut on = session.setup().castling.contains(right);
                    let response = ui.checkbox(&mut on, label);
                    response.widget_info(|| {
                        let name = format!("{} {label} castling", color.name());
                        egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, name)
                    });
                    if response.changed() {
                        session.edit_castling(right, on);
                    }
                }
            });
        }

        row(ui, "En passant", CAPTION_WIDTH, |ui| en_passant(ui, session));
    });

    action
}

/// The square on which a pawn that has just moved two squares can be taken.
fn en_passant(ui: &mut Ui, session: &mut Session) {
    let mut square = session.setup().en_passant;
    let candidates = session.setup().en_passant_candidates();
    if candidates.is_empty() && square.is_none() {
        ui.label(dim("Not possible here"))
            .on_hover_text("No pawn can have just moved two squares.");
        return;
    }
    let text = square.map_or("None".to_string(), |sq| sq.to_string());
    let combo = ComboBox::from_id_salt("en-passant").selected_text(text).show_ui(ui, |ui| {
        ui.selectable_value(&mut square, None, "None");
        for sq in &candidates {
            ui.selectable_value(&mut square, Some(*sq), sq.to_string());
        }
    });
    combo
        .response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "En passant square"));
    if square != session.setup().en_passant {
        session.edit(|setup| setup.en_passant = square);
    }
}

/// The part that always stays in view: is the position valid, and what now?
pub fn footer(ui: &mut Ui, session: &Session) -> Option<EditorAction> {
    let mut action = None;
    ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        validity(ui, session);
    });
    let width = ui.available_width();
    if primary_button(ui, icons::CHECK, "Done", true, width).clicked() {
        action = Some(EditorAction::Finish);
    }
    if ui.add_sized(vec2(width, 28.0), egui::Button::new("Discard changes")).clicked() {
        action = Some(EditorAction::Cancel);
    }
    action
}

fn tool_button(ui: &mut Ui, current: &mut Tool, tool: Tool, icon: &str, label: &str) {
    let selected = *current == tool;
    let fill = if selected { theme::ACCENT_DARK } else { theme::RAISED };
    let response = ui.add(egui::Button::new(format!("{icon}  {label}")).fill(fill));
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, label));
    if response.clicked() {
        *current = tool;
    }
}

/// Returns `true` when the user starts dragging the piece.
fn palette_piece(
    ui: &mut Ui,
    piece: Piece,
    size: f32,
    tool: &mut Tool,
    textures: &PieceTextures,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click_and_drag());
    let selected = *tool == Tool::Place(piece);
    let name = format!("{} {}", piece.color().name(), piece.kind().name());
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, &name));

    // Neutral squares on which both colours of pieces stand out.
    let fill = egui::Color32::from_rgb(0x7E, 0x89, 0x9A);
    let fill = if response.hovered() { fill.gamma_multiply(1.15) } else { fill };
    ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
    if selected {
        let stroke = Stroke::new(3.0, theme::ACCENT);
        ui.painter().rect_stroke(rect, CornerRadius::same(7), stroke, StrokeKind::Inside);
    }
    let inner = Rect::from_center_size(rect.center(), Vec2::splat(size * 0.9));
    textures.paint(ui.painter(), piece, inner, 1.0);

    if response.clicked() {
        *tool = if selected { Tool::Arrange } else { Tool::Place(piece) };
    }
    response.on_hover_text(name).drag_started()
}

/// Explains why a position cannot be analysed, or what is being ignored.
pub fn validity(ui: &mut Ui, session: &Session) {
    let setup = session.setup();
    let problems = setup.problems();
    if problems.is_empty() {
        for text in warnings(setup) {
            message(ui, theme::WARNING, icons::INFO, &text);
        }
    } else {
        for problem in problems {
            message(ui, theme::ERROR, icons::WARNING_CIRCLE, &problem.to_string());
        }
    }
}

fn message(ui: &mut Ui, color: egui::Color32, icon: &str, text: &str) {
    ui.horizontal_top(|ui| {
        ui.add_space(2.0);
        ui.label(RichText::new(icon).color(color).size(17.0));
        ui.vertical(|ui| {
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(text).size(13.0)).wrap());
        });
    });
}

/// The warnings about a setup. Several unusable castling rights usually have
/// the same reason and are summed up.
fn warnings(setup: &Setup) -> Vec<String> {
    let (castling, others): (Vec<_>, Vec<_>) =
        setup.warnings().into_iter().partition(|w| matches!(w, Warning::CastlingIgnored(_)));
    let mut texts: Vec<String> = others.iter().map(Warning::to_string).collect();
    match castling.as_slice() {
        [] => {}
        [single] => texts.push(single.to_string()),
        several => texts.push(format!(
            "{} castling rights are ignored because the king or the rook is not on its \
             original square.",
            several.len()
        )),
    }
    texts
}
