//! The interactive chessboard.

use crate::pieces::PieceTextures;
use crate::settings::{BoardStyle, PieceSet};
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, LayerId, Order, Painter, Pos2, Rect, Sense,
    Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use ferrum_core::{Color, Move, Piece, PieceType, Setup, Square};

const ANIMATION_SECONDS: f64 = 0.16;
/// How far a touchpad has to scroll for one move, in points. A wheel does it with every
/// notch.
const SCROLL_PER_MOVE: f32 = 50.0;

const LAST_MOVE: Color32 = Color32::from_rgba_unmultiplied_const(0xF2, 0xC9, 0x3B, 110);
const SELECTED: Color32 = Color32::from_rgba_unmultiplied_const(0x4C, 0xBF, 0x86, 140);
const TARGET: Color32 = Color32::from_rgba_unmultiplied_const(0x12, 0x3B, 0x2A, 120);
const HOVER: Color32 = Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 60);
const MATED: Color32 = Color32::from_rgba_unmultiplied_const(0xD8, 0x2A, 0x1E, 215);

/// A king that has been mated falls over, which takes a moment to begin and a
/// moment to happen.
const FALL_DELAY: f64 = 0.2;
const FALL_SECONDS: f64 = 0.5;

/// What a press on the board does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    /// Play legal moves.
    Play,
    /// Editor: drag pieces anywhere, or off the board to remove them.
    Arrange,
    /// Editor: put this piece on every square touched.
    Place(Piece),
    /// Editor: clear every square touched.
    Erase,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Arrow {
    pub from: Square,
    pub to: Square,
    pub color: Color32,
    /// Relative width.
    pub weight: f32,
    /// The move has been played. The arrow ends in front of the piece.
    pub played: bool,
}

/// What stands on a [`Badge`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sign {
    Text(&'static str),
    Star,
    Check,
}

impl Sign {
    /// Paints the sign in white on a disc.
    pub fn paint(self, painter: &Painter, at: Pos2, radius: f32, color: Color32) {
        painter.circle_filled(at, radius, color);
        match self {
            Sign::Text(text) => {
                let font = theme::bold(radius * 1.15);
                painter.text(at, Align2::CENTER_CENTER, text, font, Color32::WHITE);
            }
            Sign::Star => {
                // Around the centre, alternating between the points and the corners in
                // between.
                let mut star = egui::Mesh::default();
                star.colored_vertex(at, Color32::WHITE);
                for i in 0..10 {
                    let angle = i as f32 * std::f32::consts::PI / 5.0;
                    let length = radius * if i % 2 == 0 { 0.68 } else { 0.3 };
                    let corner = at + length * vec2(angle.sin(), -angle.cos());
                    star.colored_vertex(corner, Color32::WHITE);
                    star.add_triangle(0, i + 1, (i + 1) % 10 + 1);
                }
                painter.add(star);
            }
            Sign::Check => {
                let tick = [vec2(-0.42, 0.04), vec2(-0.1, 0.36), vec2(0.44, -0.3)];
                let stroke = Stroke::new(radius * 0.24, Color32::WHITE);
                painter.line(tick.map(|v| at + radius * v).to_vec(), stroke);
            }
        }
    }
}

/// A small round mark in the corner of a square.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Badge {
    pub square: Square,
    pub sign: Sign,
    pub color: Color32,
}

/// What the user did in this frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Play(Move),
    /// Dropped a piece where it cannot go.
    Refused,
    Place(Square, Option<Piece>),
    Relocate(Square, Square),
    /// Go so many moves forward in the game, or back if that is negative.
    Browse(i32),
}

pub struct Board<'a> {
    pub setup: &'a Setup,
    pub flipped: bool,
    pub style: BoardStyle,
    pub piece_set: PieceSet,
    pub coordinates: bool,
    pub animate: bool,
    pub last_move: Option<Move>,
    /// Colour of its squares, if they should stand out more than usual.
    pub last_move_color: Option<Color32>,
    pub checks: &'a [Square],
    /// The king that has been mated.
    pub mated: Option<Square>,
    pub badges: &'a [Badge],
    /// Squares to tint, for recommended moves.
    pub hints: &'a [(Square, Color32)],
    pub arrow: Option<Arrow>,
    /// Mark the squares a piece can go to.
    pub show_targets: bool,
    pub tool: Tool,
    /// Legal moves of the piece on a square.
    pub moves_from: &'a dyn Fn(Square) -> Vec<Move>,
}

#[derive(Clone, Copy)]
struct Drag {
    piece: Piece,
    /// `None` when the piece comes from the editor's palette.
    from: Option<Square>,
    /// The square was already selected, so releasing on it deselects.
    was_selected: bool,
}

struct Slide {
    piece: Piece,
    from: Square,
    to: Square,
}

struct Animation {
    start: f64,
    slides: Vec<Slide>,
    /// Pieces that disappear, such as captured ones.
    fading: Vec<(Piece, Square)>,
}

/// Interaction state that lives between frames.
#[derive(Default)]
pub struct BoardState {
    selected: Option<Square>,
    drag: Option<Drag>,
    /// Moves to choose from when a pawn promotes.
    promotion: Vec<Move>,
    animation: Option<Animation>,
    shown: Option<Setup>,
    /// Destination of the last drop, which must not slide in again.
    dropped: Option<Square>,
    /// Editor stroke in progress: what to paint, and the last square painted.
    stroke: Option<(Option<Piece>, Square)>,
    /// The mated king and when it begins to fall.
    fall: Option<(Square, f64)>,
    /// The part of a move that has already been scrolled.
    scrolled: f32,
    rect: Option<Rect>,
}

impl BoardState {
    /// Where the board was drawn last.
    pub fn rect(&self) -> Option<Rect> {
        self.rect
    }

    /// Forgets the selection and anything half done.
    pub fn reset_interaction(&mut self) {
        self.selected = None;
        self.drag = None;
        self.promotion.clear();
        self.stroke = None;
    }

    fn is_choosing_promotion(&self) -> bool {
        !self.promotion.is_empty()
    }

    /// Picks up a new piece from the editor's palette.
    pub fn pick_up(&mut self, piece: Piece) {
        self.drag = Some(Drag { piece, from: None, was_selected: false });
    }
}

/// Maps between squares and screen positions.
#[derive(Clone, Copy)]
struct Geometry {
    rect: Rect,
    flipped: bool,
}

impl Geometry {
    fn square_size(&self) -> f32 {
        self.rect.width() / 8.0
    }

    fn square_rect(&self, sq: Square) -> Rect {
        let (mut col, mut row) = (sq.file(), 7 - sq.rank());
        if self.flipped {
            (col, row) = (7 - col, 7 - row);
        }
        let size = self.square_size();
        let min = self.rect.min + vec2(col as f32, row as f32) * size;
        Rect::from_min_size(min, Vec2::splat(size))
    }

    fn square_at(&self, pos: Pos2) -> Option<Square> {
        let rel = (pos - self.rect.min) / self.square_size();
        if !(0.0..8.0).contains(&rel.x) || !(0.0..8.0).contains(&rel.y) {
            return None;
        }
        let (col, row) = (rel.x as u8, rel.y as u8);
        Some(if self.flipped { Square::at(7 - col, row) } else { Square::at(col, 7 - row) })
    }
}

impl Board<'_> {
    /// Draws the board into `rect` and reports what the user did.
    pub fn show(
        self,
        ui: &mut Ui,
        rect: Rect,
        state: &mut BoardState,
        textures: &mut PieceTextures,
    ) -> Option<Action> {
        // Whole pixels per square keep all edges crisp.
        let ppp = ui.ctx().pixels_per_point();
        let pixels = (rect.width().min(rect.height()) * ppp / 8.0).floor().max(4.0);
        let side = pixels * 8.0 / ppp;
        let min = rect.center() - Vec2::splat(side / 2.0);
        let min = pos2((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp);
        let geometry =
            Geometry { rect: Rect::from_min_size(min, Vec2::splat(side)), flipped: self.flipped };
        state.rect = Some(geometry.rect);
        textures.prepare(ui.ctx(), self.piece_set, pixels as u32);

        let response = ui.allocate_rect(geometry.rect, Sense::click_and_drag());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Chessboard"));

        self.track_changes(ui, state);
        self.track_fall(ui, state);
        let action = self.interact(ui, &response, geometry, state);
        self.paint(ui, geometry, state, textures);
        action
    }

    // ----- animation -------------------------------------------------------

    /// Starts sliding pieces when the board differs from the previous frame.
    fn track_changes(&self, ui: &Ui, state: &mut BoardState) {
        let Some(old) = state.shown.as_ref() else {
            state.shown = Some(self.setup.clone());
            return;
        };
        if old.board == self.setup.board {
            return;
        }
        let dropped = state.dropped.take();
        if self.animate && self.tool == Tool::Play {
            let now = ui.input(|i| i.time);
            state.animation = Some(diff(old, self.setup, dropped, now));
        }
        state.shown = Some(self.setup.clone());
        if self.tool == Tool::Play {
            state.reset_interaction();
        }
    }

    fn track_fall(&self, ui: &Ui, state: &mut BoardState) {
        if self.mated != state.fall.map(|(sq, _)| sq) {
            let begin = ui.input(|i| i.time) + FALL_DELAY;
            state.fall = self.mated.map(|sq| (sq, begin));
        }
    }

    /// How far the mated king has fallen, from 0 to 1.
    fn fallen(&self, ui: &Ui, state: &BoardState) -> f32 {
        let Some((_, begin)) = state.fall.filter(|_| self.animate) else { return 1.0 };
        let progress = (ui.input(|i| i.time) - begin) / FALL_SECONDS;
        if progress < 1.0 {
            ui.ctx().request_repaint();
        }
        bounce(progress.clamp(0.0, 1.0) as f32)
    }

    // ----- input -----------------------------------------------------------

    fn interact(
        &self,
        ui: &Ui,
        response: &egui::Response,
        geometry: Geometry,
        state: &mut BoardState,
    ) -> Option<Action> {
        let (pressed, released, down, pos) = ui.input(|i| {
            let p = &i.pointer;
            (p.primary_pressed(), p.primary_released(), p.primary_down(), p.interact_pos())
        });
        let over = pos.and_then(|p| geometry.square_at(p));
        let on_board = response.contains_pointer() || response.is_pointer_button_down_on();

        // Who has changed their mind can put the piece back.
        let (escape, right) =
            ui.input(|i| (i.key_pressed(egui::Key::Escape), i.pointer.secondary_pressed()));
        if escape || (right && self.tool == Tool::Play) {
            state.reset_interaction();
        }
        if state.is_choosing_promotion() {
            return self.choose_promotion(ui, response, geometry, state);
        }
        if self.tool == Tool::Play && response.contains_pointer() && state.drag.is_none() {
            let moves = scrolled_moves(ui, state);
            if moves != 0 {
                return Some(Action::Browse(moves));
            }
        }

        if on_board && let Some(sq) = over {
            let grabbable = match self.tool {
                Tool::Play => state.drag.is_none() && self.can_pick(sq),
                Tool::Arrange => self.setup.get(sq).is_some(),
                Tool::Place(_) | Tool::Erase => false,
            };
            if state.drag.is_some() {
                ui.set_cursor_icon(CursorIcon::Grabbing);
            } else if grabbable {
                ui.set_cursor_icon(CursorIcon::Grab);
            } else if matches!(self.tool, Tool::Place(_) | Tool::Erase) {
                ui.set_cursor_icon(CursorIcon::Crosshair);
            }
        }

        match self.tool {
            Tool::Play => {
                if pressed
                    && response.contains_pointer()
                    && let Some(sq) = over
                {
                    return self.press(sq, state);
                }
            }
            Tool::Arrange => {
                if response.secondary_clicked()
                    && let Some(sq) = over
                {
                    return self.setup.get(sq).map(|_| Action::Place(sq, None));
                }
                if pressed
                    && response.contains_pointer()
                    && let Some(sq) = over
                {
                    state.drag = self.setup.get(sq).map(|piece| Drag {
                        piece,
                        from: Some(sq),
                        was_selected: false,
                    });
                }
            }
            Tool::Place(_) | Tool::Erase => {
                if response.secondary_clicked()
                    && let Some(sq) = over
                {
                    return self.setup.get(sq).map(|_| Action::Place(sq, None));
                }
                if let Some(action) = self.paint_stroke(response, over, pressed, down, state) {
                    return Some(action);
                }
            }
        }

        if released && let Some(drag) = state.drag.take() {
            return self.drop(drag, over, state);
        }
        // The button may have been released outside the window.
        if !down && !pressed && !released {
            state.drag = None;
            state.stroke = None;
        }
        None
    }

    fn can_pick(&self, sq: Square) -> bool {
        self.setup.get(sq).is_some() && !(self.moves_from)(sq).is_empty()
    }

    /// Selects a piece, or completes a move that was started by a click.
    fn press(&self, sq: Square, state: &mut BoardState) -> Option<Action> {
        if let Some(from) = state.selected.filter(|from| *from != sq)
            && let Some(action) = self.try_move(from, sq, state)
        {
            return action;
        }
        if !self.can_pick(sq) {
            state.selected = None;
            return None;
        }
        let was_selected = state.selected == Some(sq);
        state.selected = Some(sq);
        state.drag = self.setup.get(sq).map(|piece| Drag { piece, from: Some(sq), was_selected });
        None
    }

    /// `Some(None)` means the move exists but its promotion must be chosen.
    fn try_move(&self, from: Square, to: Square, state: &mut BoardState) -> Option<Option<Action>> {
        let moves: Vec<Move> =
            (self.moves_from)(from).into_iter().filter(|mv| mv.to() == to).collect();
        match moves.as_slice() {
            [] => None,
            [mv] => {
                state.reset_interaction();
                Some(Some(Action::Play(*mv)))
            }
            _ => {
                state.reset_interaction();
                state.promotion = moves;
                Some(None)
            }
        }
    }

    fn drop(&self, drag: Drag, over: Option<Square>, state: &mut BoardState) -> Option<Action> {
        if self.tool == Tool::Play {
            let from = drag.from?;
            let Some(to) = over.filter(|to| *to != from) else {
                if drag.was_selected {
                    state.selected = None;
                }
                return None;
            };
            let Some(action) = self.try_move(from, to, state) else {
                return Some(Action::Refused);
            };
            if action.is_some() {
                state.dropped = Some(to);
            }
            return action;
        }
        match (drag.from, over) {
            (Some(from), Some(to)) => (from != to).then_some(Action::Relocate(from, to)),
            (Some(from), None) => Some(Action::Place(from, None)),
            (None, Some(to)) => Some(Action::Place(to, Some(drag.piece))),
            (None, None) => None,
        }
    }

    /// Editor brush: applies the tool to each square the pointer visits.
    fn paint_stroke(
        &self,
        response: &egui::Response,
        over: Option<Square>,
        pressed: bool,
        down: bool,
        state: &mut BoardState,
    ) -> Option<Action> {
        if !down || state.drag.is_some() {
            return None;
        }
        let sq = over?;
        let content = if pressed && response.contains_pointer() {
            // Pressing on a square that already holds the piece removes it.
            match self.tool {
                Tool::Place(piece) if self.setup.get(sq) != Some(piece) => Some(piece),
                _ => None,
            }
        } else {
            let (content, last) = state.stroke?;
            if last == sq {
                return None;
            }
            content
        };
        state.stroke = Some((content, sq));
        (self.setup.get(sq) != content).then_some(Action::Place(sq, content))
    }

    // ----- promotion -------------------------------------------------------

    /// Squares of the promotion menu: the target and three towards the middle.
    fn promotion_cells(&self, geometry: Geometry, moves: &[Move]) -> Vec<(Rect, Move, Piece)> {
        let Some(first) = moves.first() else { return Vec::new() };
        let color = if first.to().rank() == 7 { Color::White } else { Color::Black };
        let target = geometry.square_rect(first.to());
        let step = if target.center().y < geometry.rect.center().y { 1.0 } else { -1.0 };
        const ORDER: [PieceType; 4] =
            [PieceType::Queen, PieceType::Knight, PieceType::Rook, PieceType::Bishop];
        ORDER
            .into_iter()
            .enumerate()
            .filter_map(|(i, kind)| {
                let mv = moves.iter().find(|mv| mv.promoted() == Some(kind))?;
                let rect = target.translate(vec2(0.0, step * i as f32 * target.height()));
                Some((rect, *mv, Piece::new(color, kind)))
            })
            .collect()
    }

    fn choose_promotion(
        &self,
        ui: &Ui,
        response: &egui::Response,
        geometry: Geometry,
        state: &mut BoardState,
    ) -> Option<Action> {
        if response.clicked_elsewhere() {
            state.promotion.clear();
            return None;
        }
        if !ui.input(|i| i.pointer.primary_pressed()) || !response.contains_pointer() {
            return None;
        }
        let pos = ui.input(|i| i.pointer.interact_pos())?;
        let cells = self.promotion_cells(geometry, &state.promotion);
        let choice = cells.iter().find(|(rect, ..)| rect.contains(pos)).map(|(_, mv, _)| *mv);
        state.promotion.clear();
        choice.map(Action::Play)
    }

    // ----- painting --------------------------------------------------------

    fn paint(&self, ui: &Ui, g: Geometry, state: &mut BoardState, textures: &PieceTextures) {
        let painter = ui.painter_at(g.rect.expand(1.0));
        let size = g.square_size();
        let (light, dark) = theme::board_colors(self.style);
        let square_color = |sq: Square| if sq.is_light() { light } else { dark };

        painter.rect_filled(g.rect, CornerRadius::ZERO, dark);
        for sq in Square::all().filter(|sq| sq.is_light()) {
            painter.rect_filled(g.square_rect(sq), CornerRadius::ZERO, light);
        }

        if let Some(mv) = self.last_move {
            let color = self.last_move_color.map_or(LAST_MOVE, |color| color.gamma_multiply(0.6));
            for sq in [mv.from(), mv.to()] {
                painter.rect_filled(g.square_rect(sq), CornerRadius::ZERO, color);
            }
        }
        for (sq, color) in self.hints {
            let color = color.gamma_multiply(0.42);
            painter.rect_filled(g.square_rect(*sq), CornerRadius::ZERO, color);
        }
        for sq in self.checks {
            paint_check_glow(&painter, g.square_rect(*sq));
        }
        if let Some(sq) = self.mated {
            painter.rect_filled(g.square_rect(sq), CornerRadius::ZERO, MATED);
        }

        let origin = state.drag.map_or(state.selected, |drag| drag.from);
        if self.tool == Tool::Play
            && let Some(from) = origin
        {
            painter.rect_filled(g.square_rect(from), CornerRadius::ZERO, SELECTED);
        }

        if self.coordinates {
            self.paint_coordinates(&painter, g, square_color);
        }

        // The square under a dragged piece.
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let hovered = pointer.and_then(|p| g.square_at(p));
        if state.drag.is_some()
            && let Some(sq) = hovered
        {
            let rect = g.square_rect(sq).shrink(size * 0.025);
            let stroke = Stroke::new(size * 0.05, HOVER);
            painter.rect_stroke(rect, CornerRadius::ZERO, stroke, StrokeKind::Inside);
        }

        self.paint_pieces(ui, &painter, g, state, textures);

        if self.show_targets
            && self.tool == Tool::Play
            && let Some(from) = origin
        {
            for mv in (self.moves_from)(from) {
                let rect = g.square_rect(mv.to());
                if self.setup.get(mv.to()).is_some() || mv.is_en_passant() {
                    let stroke = Stroke::new(size * 0.085, TARGET);
                    painter.circle_stroke(rect.center(), size * 0.45, stroke);
                } else {
                    painter.circle_filled(rect.center(), size * 0.15, TARGET);
                }
            }
        }

        if let Some(arrow) = &self.arrow {
            paint_arrow(&painter, g, arrow);
        }
        for badge in self.badges {
            paint_badge(&painter, g, badge);
        }

        if state.is_choosing_promotion() {
            self.paint_promotion_menu(&painter, g, state, textures, pointer);
        }

        if let Some(drag) = state.drag
            && let Some(pos) = pointer
        {
            // On a layer of its own so that it can leave the board.
            let layer = LayerId::new(Order::Tooltip, egui::Id::unique("dragged-piece"));
            let painter = ui.ctx().layer_painter(layer);
            let rect = Rect::from_center_size(pos, Vec2::splat(size * 1.08));
            textures.paint(&painter, drag.piece, rect, 1.0);
        }
    }

    fn paint_coordinates(
        &self,
        painter: &Painter,
        g: Geometry,
        square_color: impl Fn(Square) -> Color32,
    ) {
        let size = g.square_size();
        let font = theme::bold((size * 0.16).clamp(8.0, 16.0));
        let inset = size * 0.05;
        for i in 0..8 {
            let (left_file, bottom_rank) = if self.flipped { (7, 7) } else { (0, 0) };
            let rank_sq = Square::at(left_file, i);
            let file_sq = Square::at(i, bottom_rank);
            // Each label takes the colour of the other kind of square.
            let contrast = |sq: Square| square_color(sq.flip_file());
            painter.text(
                g.square_rect(rank_sq).left_top() + vec2(inset, inset * 0.6),
                Align2::LEFT_TOP,
                rank_sq.rank_char(),
                font.clone(),
                contrast(rank_sq),
            );
            painter.text(
                g.square_rect(file_sq).right_bottom() - vec2(inset, inset * 0.3),
                Align2::RIGHT_BOTTOM,
                file_sq.file_char(),
                font.clone(),
                contrast(file_sq),
            );
        }
    }

    fn paint_pieces(
        &self,
        ui: &Ui,
        painter: &Painter,
        g: Geometry,
        state: &mut BoardState,
        textures: &PieceTextures,
    ) {
        let mut progress = 1.0;
        if let Some(animation) = &state.animation {
            let elapsed = ui.input(|i| i.time) - animation.start;
            progress = (elapsed / ANIMATION_SECONDS).clamp(0.0, 1.0) as f32;
            if progress < 1.0 {
                ui.ctx().request_repaint();
            } else {
                state.animation = None;
            }
        }
        // Ease out: start fast, settle gently.
        let eased = 1.0 - (1.0 - progress).powi(3);

        let lifted = state.drag.and_then(|drag| drag.from);
        let animation = state.animation.as_ref();
        if let Some(animation) = animation {
            for (piece, sq) in &animation.fading {
                textures.paint(painter, *piece, g.square_rect(*sq), 1.0 - eased);
            }
        }
        for sq in Square::all() {
            let Some(piece) = self.setup.get(sq) else { continue };
            let sliding = animation.is_some_and(|a| a.slides.iter().any(|s| s.to == sq));
            if sliding {
                continue;
            }
            let rect = g.square_rect(sq);
            if self.mated == Some(sq) {
                let angle = self.fallen(ui, state) * std::f32::consts::FRAC_PI_2;
                textures.paint_tilted(painter, piece, rect, angle);
                continue;
            }
            let opacity = if lifted == Some(sq) { 0.3 } else { 1.0 };
            textures.paint(painter, piece, rect, opacity);
        }
        if let Some(animation) = animation {
            for slide in &animation.slides {
                let (from, to) = (g.square_rect(slide.from), g.square_rect(slide.to));
                let rect = to.translate((from.min - to.min) * (1.0 - eased));
                textures.paint(painter, slide.piece, rect, 1.0);
            }
        }
    }

    fn paint_promotion_menu(
        &self,
        painter: &Painter,
        g: Geometry,
        state: &BoardState,
        textures: &PieceTextures,
        pointer: Option<Pos2>,
    ) {
        painter.rect_filled(g.rect, CornerRadius::ZERO, Color32::from_black_alpha(130));
        for (rect, _, piece) in self.promotion_cells(g, &state.promotion) {
            let hovered = pointer.is_some_and(|p| rect.contains(p));
            let fill = if hovered { theme::ACCENT } else { Color32::from_rgb(0xD5, 0xD9, 0xE0) };
            painter.circle_filled(rect.center(), rect.width() * 0.48, fill);
            let shrink = if hovered { 0.04 } else { 0.1 };
            textures.paint(painter, piece, rect.shrink(rect.width() * shrink), 1.0);
        }
    }
}

/// How many moves the wheel has gone forward, or back if that is negative.
fn scrolled_moves(ui: &Ui, state: &mut BoardState) -> i32 {
    let moves = |event: &egui::Event| match event {
        // This changes the size of everything.
        egui::Event::MouseWheel { modifiers, .. } if modifiers.any() => 0.0,
        egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, .. } => {
            -delta.y / SCROLL_PER_MOVE
        }
        egui::Event::MouseWheel { delta, .. } => -delta.y,
        _ => 0.0,
    };
    let scrolled: f32 = ui.input(|i| i.events.iter().map(moves).sum());
    if scrolled * state.scrolled < 0.0 {
        state.scrolled = 0.0;
    }
    state.scrolled += scrolled;
    let whole = state.scrolled.trunc();
    state.scrolled -= whole;
    whole as i32
}

/// Works out which pieces moved between two boards.
fn diff(old: &Setup, new: &Setup, dropped: Option<Square>, now: f64) -> Animation {
    let mut vanished: Vec<(Piece, Square)> = Vec::new();
    let mut appeared: Vec<(Piece, Square)> = Vec::new();
    for sq in Square::all() {
        let (before, after) = (old.get(sq), new.get(sq));
        if before != after {
            vanished.extend(before.map(|p| (p, sq)));
            appeared.extend(after.map(|p| (p, sq)));
        }
    }
    let mut slides = Vec::new();
    for (piece, to) in appeared {
        // Match each new piece with the nearest one of its kind that left.
        let nearest = vanished
            .iter()
            .enumerate()
            .filter(|(_, (p, _))| *p == piece)
            .min_by_key(|(_, (_, from))| from.distance(to))
            .map(|(i, _)| i);
        if let Some(i) = nearest {
            let (_, from) = vanished.swap_remove(i);
            if dropped != Some(to) {
                slides.push(Slide { piece, from, to });
            }
        }
    }
    Animation { start: now, slides, fading: vanished }
}

/// Something falls over, bounces once and lies still.
fn bounce(t: f32) -> f32 {
    const TOUCHES: f32 = 0.62;
    if t < TOUCHES {
        (t / TOUCHES).powi(2)
    } else {
        let after = (t - TOUCHES) / (1.0 - TOUCHES);
        1.0 - 0.12 * 4.0 * after * (1.0 - after)
    }
}

fn paint_badge(painter: &Painter, g: Geometry, badge: &Badge) {
    let square = g.square_rect(badge.square);
    let radius = square.width() * 0.2;
    // On the corner of the square, but always completely on the board.
    let inside = g.rect.shrink(radius + 1.0);
    let at = inside.clamp(square.right_top() + vec2(-radius, radius) * 0.6);
    painter.circle_filled(
        at + vec2(0.0, radius * 0.08),
        radius * 1.06,
        Color32::from_black_alpha(90),
    );
    badge.sign.paint(painter, at, radius, badge.color);
    painter.circle_stroke(at, radius, Stroke::new(radius * 0.12, Color32::WHITE));
}

fn paint_check_glow(painter: &Painter, rect: Rect) {
    // Concentric circles approximate a radial gradient well enough.
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    const STEPS: u32 = 14;
    for i in 0..STEPS {
        let t = (i + 1) as f32 / STEPS as f32;
        let radius = rect.width() * 0.72 * (1.0 - t * 0.82);
        let color = Color32::from_rgba_unmultiplied(0xE8, 0x2A, 0x20, 26);
        painter.circle_filled(rect.center(), radius, color);
    }
}

fn paint_arrow(painter: &Painter, g: Geometry, arrow: &Arrow) {
    let size = g.square_size();
    let from = g.square_rect(arrow.from).center();
    let to = g.square_rect(arrow.to).center();
    let length = (to - from).length();
    if length < 1.0 {
        return;
    }
    let direction = (to - from) / length;
    let normal = direction.rot90();
    let shaft = size * 0.085 * arrow.weight;
    let head_width = size * 0.23 * arrow.weight.max(0.75);
    let head_length = size * 0.36 * arrow.weight.max(0.75);
    let start = from + direction * size * 0.3;
    let tip = to - direction * size * if arrow.played { 0.34 } else { 0.08 };
    let neck = tip - direction * head_length;

    let color = arrow.color.gamma_multiply(0.86);
    // One quad for the shaft and one triangle for the head, which only touch
    // and therefore blend evenly.
    let quad = vec![
        start + normal * shaft,
        neck + normal * shaft,
        neck - normal * shaft,
        start - normal * shaft,
    ];
    painter.add(Shape::convex_polygon(quad, color, Stroke::NONE));
    let triangle = vec![neck + normal * head_width, tip, neck - normal * head_width];
    painter.add(Shape::convex_polygon(triangle, color, Stroke::NONE));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sq(name: &str) -> Square {
        name.parse().unwrap()
    }

    #[test]
    fn squares_and_positions_agree_in_both_orientations() {
        for flipped in [false, true] {
            let rect = Rect::from_min_size(pos2(10.0, 20.0), Vec2::splat(800.0));
            let g = Geometry { rect, flipped };
            for s in Square::all() {
                assert_eq!(g.square_at(g.square_rect(s).center()), Some(s));
            }
            assert_eq!(g.square_at(pos2(5.0, 100.0)), None);
            assert_eq!(g.square_at(pos2(900.0, 100.0)), None);
        }
        let g =
            Geometry { rect: Rect::from_min_size(Pos2::ZERO, Vec2::splat(80.0)), flipped: false };
        assert_eq!(g.square_at(pos2(1.0, 79.0)), Some(sq("a1")));
        let g = Geometry { flipped: true, ..g };
        assert_eq!(g.square_at(pos2(1.0, 79.0)), Some(sq("h8")));
    }

    #[test]
    fn a_falling_king_ends_up_lying_down() {
        assert_eq!((bounce(0.0), bounce(1.0)), (0.0, 1.0));
        let steps: Vec<f32> = (0..=50).map(|i| bounce(i as f32 / 50.0)).collect();
        assert!(steps.iter().all(|x| (0.0..=1.0).contains(x)), "{steps:?}");
        assert!(steps.windows(2).all(|w| (w[1] - w[0]).abs() < 0.1), "{steps:?}");
    }

    #[test]
    fn castling_slides_king_and_rook() {
        let before = Setup::from_fen("4k3/8/8/8/8/8/8/4K2R w K - 0 1").unwrap();
        let after = Setup::from_fen("4k3/8/8/8/8/8/8/5RK1 b - - 1 1").unwrap();
        let animation = diff(&before, &after, None, 0.0);
        assert_eq!(animation.slides.len(), 2);
        assert!(animation.fading.is_empty());
        // A piece the user dropped by hand is already where it belongs.
        assert_eq!(diff(&before, &after, Some(sq("g1")), 0.0).slides.len(), 1);
    }

    #[test]
    fn captures_fade_the_victim() {
        let before = Setup::from_fen("4k3/8/8/3p4/4P3/8/8/4K3 w - - 0 1").unwrap();
        let after = Setup::from_fen("4k3/8/8/3P4/8/8/8/4K3 b - - 0 1").unwrap();
        let animation = diff(&before, &after, None, 0.0);
        assert_eq!(animation.slides.len(), 1);
        assert_eq!(animation.slides[0].from, sq("e4"));
        assert_eq!(animation.fading, [(Piece::BlackPawn, sq("d5"))]);
    }
}
