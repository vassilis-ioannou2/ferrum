//! Settings and the game picker.

use crate::pieces::PieceTextures;
use crate::settings::{
    ANALYSIS_TIMES, BoardStyle, Computer, HASH_RANGE_MB, MAX_DEPTH, MAX_LINES, PieceSet, Power,
    Settings,
};
use crate::theme;
use crate::widgets::{dim, row, section, segmented};
use eframe::egui::{
    self, Color32, CornerRadius, Id, Modal, Rect, RichText, ScrollArea, Sense, Slider, Stroke,
    StrokeKind, Ui, Vec2, vec2,
};
use ferrum_core::{Piece, pgn};

pub struct SettingsResponse {
    /// `false` once the window should be closed.
    pub open: bool,
    /// The user has changed the volume and would like to hear it.
    pub try_sound: bool,
}

const LEFT: f32 = 424.0;
const RIGHT: f32 = 356.0;
const GAP: f32 = 24.0;

/// Shows the settings. Everything that concerns the current game is in the main
/// window and therefore not repeated here.
pub fn settings(
    ctx: &egui::Context,
    settings: &mut Settings,
    previews: &mut Previews,
) -> SettingsResponse {
    let mut result = SettingsResponse { open: true, try_sound: false };
    let response = Modal::new(Id::unique("settings")).frame(frame(ctx)).show(ctx, |ui| {
        ui.set_width(LEFT + GAP + RIGHT);
        ui.horizontal(|ui| {
            ui.heading("Settings");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Close").clicked() {
                    result.open = false;
                }
            });
        });
        ui.add_space(6.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let column = |ui: &mut Ui, width: f32, contents: &mut dyn FnMut(&mut Ui)| {
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                    contents(ui);
                });
            };
            column(ui, LEFT, &mut |ui| appearance(ui, settings, previews));
            ui.add_space(GAP);
            column(ui, RIGHT, &mut |ui| {
                result.try_sound = sound(ui, settings);
                ui.add_space(12.0);
                engine(ui, settings);
            });
        });
        ui.add_space(8.0);
        if ui.button("Restore defaults").clicked() {
            // The game goes on as before.
            *settings = Settings {
                shown: settings.shown,
                shown_in_play: settings.shown_in_play,
                auto_respond: settings.auto_respond,
                engine_side: settings.engine_side,
                brilliant: settings.brilliant,
                thinking: settings.thinking,
                move_seconds: settings.move_seconds,
                longest_seconds: settings.longest_seconds,
                review: settings.review,
                flipped: settings.flipped,
                window: settings.window,
                maximized: settings.maximized,
                ..Default::default()
            };
        }
    });
    result.open &= !response.should_close();
    result
}

fn frame(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::window(&ctx.global_style())
}

fn appearance(ui: &mut Ui, settings: &mut Settings, previews: &mut Previews) {
    section(ui, "Board colours");
    ui.horizontal(|ui| {
        for style in BoardStyle::ALL {
            let selected = settings.board_style == style;
            let (rect, response) = swatch(ui, selected, style.name());
            let (light, dark) = theme::board_colors(style);
            let half = rect.size() / 2.0;
            for (i, color) in [light, dark, dark, light].into_iter().enumerate() {
                let offset = vec2((i % 2) as f32 * half.x, (i / 2) as f32 * half.y);
                let cell = Rect::from_min_size(rect.min + offset, half);
                ui.painter().rect_filled(cell, CornerRadius::ZERO, color);
            }
            if response.clicked() {
                settings.board_style = style;
            }
        }
    });
    ui.add_space(8.0);

    section(ui, "Pieces");
    ui.horizontal(|ui| {
        for set in PieceSet::ALL {
            let selected = settings.piece_set == set;
            let (rect, response) = swatch(ui, selected, set.name());
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(4),
                Color32::from_rgb(0x8C, 0x97, 0xA8),
            );
            previews.of(ui.ctx(), set).paint(ui.painter(), Piece::WhiteKnight, rect, 1.0);
            if response.clicked() {
                settings.piece_set = set;
            }
        }
    });
    ui.add_space(8.0);

    section(ui, "On the board");
    ui.checkbox(&mut settings.coordinates, "Letters and numbers at the edge");
    ui.checkbox(&mut settings.show_targets, "Dots where a piece can go");
    ui.checkbox(&mut settings.show_arrows, "Arrow for the best move");
    ui.checkbox(&mut settings.animations, "Pieces glide to their squares");
}

/// Returns `true` when the user should hear what has been set.
fn sound(ui: &mut Ui, settings: &mut Settings) -> bool {
    section(ui, "Sound");
    ui.horizontal(|ui| {
        ui.set_height(28.0);
        let switched = ui.checkbox(&mut settings.sound, "Sound on").changed() && settings.sound;
        ui.add_space(14.0);
        let mut moved = false;
        ui.add_enabled_ui(settings.sound, |ui| {
            let label = ui.label("Volume");
            ui.spacing_mut().slider_width = 110.0;
            let slider = Slider::new(&mut settings.volume, 0.0..=1.0).show_value(false);
            let slider = ui.add(slider).labelled_by(label.id);
            // Once per change, not all the time while it is being dragged.
            moved = slider.drag_stopped() || (slider.changed() && !slider.dragged());
            ui.label(dim(format!("{:.0}%", settings.volume * 100.0)));
        });
        switched || moved
    })
    .inner
}

const CAPTION_WIDTH: f32 = 92.0;

fn engine(ui: &mut Ui, settings: &mut Settings) {
    section(ui, "Engine");
    row(ui, "Power", CAPTION_WIDTH, |ui| segmented(ui, &mut settings.power, &Power::ALL));
    let computer = Computer::this();
    if settings.power == Power::Custom {
        own_values(ui, settings, computer);
    } else {
        let given = settings.resources();
        let character = match settings.power {
            Power::Low => "Quiet and cool.",
            Power::High => "Strongest, but the computer gets warm.",
            _ => "Strong, and the computer stays pleasant to use.",
        };
        let threads = if given.threads == 1 { "thread" } else { "threads" };
        let text = format!(
            "{character}\nUses {} of {} processor {threads} and {} of memory.",
            given.threads,
            computer.threads,
            memory(given.hash_mb),
        );
        ui.label(dim(text).size(12.5));
    }
    ui.add_space(4.0);
    row(ui, "Analyse for", CAPTION_WIDTH, |ui| {
        segmented(ui, &mut settings.analysis_seconds, &ANALYSIS_TIMES);
    });
    row(ui, "Show", CAPTION_WIDTH, |ui| {
        let options: [(usize, String); MAX_LINES] = std::array::from_fn(|i| {
            let n = i + 1;
            (n, n.to_string())
        });
        let options = options.each_ref().map(|(n, text)| (*n, text.as_str()));
        segmented(ui, &mut settings.lines, &options);
        ui.label(if settings.lines == 1 { "best move" } else { "best moves" });
    });
    ui.checkbox(&mut settings.auto_analysis, "Analyse every position automatically");
}

/// Exact values for those who want them. The sliders end where the computer
/// would become slow for everything else.
fn own_values(ui: &mut Ui, settings: &mut Settings, computer: Computer) {
    ui.spacing_mut().slider_width = 126.0;
    row(ui, "Threads", CAPTION_WIDTH, |ui| {
        let most = computer.most_threads();
        let slider = Slider::new(&mut settings.threads, 1..=most.max(2));
        ui.add_enabled(most > 1, slider)
            .on_hover_text("More threads search faster, but use more of the processor");
    });
    row(ui, "Memory", CAPTION_WIDTH, |ui| {
        // Only powers of two, so the slider moves over their exponents.
        let mut exponent = settings.hash_mb.ilog2();
        let range = HASH_RANGE_MB.0.ilog2()..=computer.most_hash_mb().ilog2();
        let slider = Slider::new(&mut exponent, range)
            .custom_formatter(|n, _| memory(1 << n as u32))
            .custom_parser(|text| Some(f64::from(megabytes(text)?.max(1).ilog2())));
        ui.add(slider).on_hover_text("For remembering positions that were already searched");
        settings.hash_mb = 1 << exponent;
    });
    row(ui, "Depth", CAPTION_WIDTH, |ui| {
        let slider = Slider::new(&mut settings.max_depth, 0..=MAX_DEPTH)
            .custom_formatter(|n, _| if n == 0.0 { NO_LIMIT.into() } else { format!("{n} plies") })
            .custom_parser(|text| if text == NO_LIMIT { Some(0.0) } else { leading_number(text) });
        ui.add(slider).on_hover_text("Stop searching after so many half-moves");
    });
}

const NO_LIMIT: &str = "No limit";

fn memory(megabytes: usize) -> String {
    if megabytes >= 1024 { format!("{} GB", megabytes / 1024) } else { format!("{megabytes} MB") }
}

/// Reads what [`memory`] writes, and what people type instead.
fn megabytes(text: &str) -> Option<usize> {
    let unit = if text.to_ascii_lowercase().contains('g') { 1024.0 } else { 1.0 };
    Some((leading_number(text)? * unit) as usize)
}

/// The number that a text such as `12 plies` begins with.
fn leading_number(text: &str) -> Option<f64> {
    let text = text.trim();
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    text[..end].parse().ok()
}

/// A selectable tile with a caption. The caller paints its contents.
fn swatch(ui: &mut Ui, selected: bool, name: &str) -> (Rect, egui::Response) {
    let size = 52.0;
    let (outer, response) = ui.allocate_exact_size(vec2(64.0, 78.0), Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, name));
    let rect = Rect::from_min_size(outer.min + vec2(6.0, 4.0), Vec2::splat(size));
    if selected || response.hovered() {
        let color = if selected { theme::ACCENT } else { theme::RAISED_HOVER };
        ui.painter().rect_stroke(
            rect.expand(3.0),
            CornerRadius::same(5),
            Stroke::new(2.0, color),
            StrokeKind::Outside,
        );
    }
    let color = if selected { theme::TEXT } else { theme::TEXT_DIM };
    ui.painter().text(
        outer.center_bottom(),
        egui::Align2::CENTER_BOTTOM,
        name,
        theme::regular(12.0),
        color,
    );
    (rect, response)
}

/// Small textures of every piece set for the settings window.
#[derive(Default)]
pub struct Previews(Vec<PieceTextures>);

impl Previews {
    fn of(&mut self, ctx: &egui::Context, set: PieceSet) -> &PieceTextures {
        self.0.resize_with(PieceSet::ALL.len(), PieceTextures::default);
        let index = PieceSet::ALL.iter().position(|s| *s == set).unwrap_or(0);
        let size = (52.0 * ctx.pixels_per_point()).round() as u32;
        self.0[index].prepare(ctx, set, size);
        &self.0[index]
    }
}

/// Lets the user choose one of several games in a file.
pub struct GamePicker {
    text: String,
    titles: Vec<String>,
    filter: String,
}

pub enum PickerResult {
    Open,
    Cancelled,
    /// Index of the chosen game.
    Chosen(usize),
}

impl GamePicker {
    pub fn new(text: String) -> GamePicker {
        let titles = pgn::split(&text).iter().map(pgn::RawGame::title).collect();
        GamePicker { text, titles, filter: String::new() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn show(&mut self, ctx: &egui::Context) -> PickerResult {
        let mut result = PickerResult::Open;
        let response = Modal::new(Id::unique("game-picker")).frame(frame(ctx)).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading("Choose a game");
            ui.label(dim(format!("This file contains {} games.", self.titles.len())));
            ui.horizontal(|ui| {
                let label = ui.label("Search");
                let field = egui::TextEdit::singleline(&mut self.filter);
                ui.add(field.desired_width(f32::INFINITY)).labelled_by(label.id);
            });
            let needle = self.filter.to_lowercase();
            let matches: Vec<usize> = (0..self.titles.len())
                .filter(|i| self.titles[*i].to_lowercase().contains(&needle))
                .collect();
            ScrollArea::vertical().max_height(400.0).auto_shrink([false, true]).show_rows(
                ui,
                26.0,
                matches.len(),
                |ui, rows| {
                    for &index in &matches[rows] {
                        let text = RichText::new(format!("{}.  {}", index + 1, self.titles[index]));
                        let button = egui::Button::new(text)
                            .fill(Color32::TRANSPARENT)
                            .min_size(vec2(ui.available_width(), 26.0))
                            .truncate();
                        if ui.add(button).clicked() {
                            result = PickerResult::Chosen(index);
                        }
                    }
                },
            );
            if ui.button("Cancel").clicked() {
                result = PickerResult::Cancelled;
            }
        });
        if response.should_close() && matches!(result, PickerResult::Open) {
            result = PickerResult::Cancelled;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_can_be_typed_the_way_they_are_shown() {
        for exponent in 0..16 {
            assert_eq!(megabytes(&memory(1 << exponent)), Some(1 << exponent));
        }
        for (typed, expected) in [("2g", 2048), (" 512 ", 512), ("1.5 GB", 1536), ("64mb", 64)] {
            assert_eq!(megabytes(typed), Some(expected), "{typed}");
        }
        assert_eq!(leading_number("15 plies"), Some(15.0));
        for junk in ["", "GB", ".", "-5", "a lot"] {
            assert_eq!((megabytes(junk), leading_number(junk)), (None, None), "{junk}");
        }
    }
}
