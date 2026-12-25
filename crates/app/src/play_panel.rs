//! Letting the engine play one side by itself, no matter who plays the other one.

use crate::settings::{EngineSide, MOVE_TIMES, Settings, Thinking};
use crate::widgets::{row, segmented, switch};
use eframe::egui::Ui;

const CAPTION_WIDTH: f32 = 64.0;

/// A switch that makes the engine answer by itself, and below it how it does so. That
/// can be changed at any time: nobody wants to be surprised by old settings after
/// switching it on.
pub fn show(ui: &mut Ui, settings: &mut Settings) {
    switch(ui, &mut settings.auto_respond, "Auto respond").on_hover_text(
        "The engine plays one side by itself. You make the moves of the other side: your own, \
         or those of somebody else.",
    );
    row(ui, "It plays", CAPTION_WIDTH, |ui| {
        segmented(ui, &mut settings.engine_side, &EngineSide::ALL);
    });
    row(ui, "It thinks", CAPTION_WIDTH, |ui| {
        // Two settings, but a single choice: a certain time, or as long as it takes.
        let mut time = match settings.thinking {
            Thinking::Fixed => Some(settings.move_seconds),
            Thinking::UntilSure => None,
        };
        let [a, b, c, d] = MOVE_TIMES.map(|(seconds, text)| (Some(seconds), text));
        if segmented(ui, &mut time, &[a, b, c, d, (None, "Until sure")]) {
            settings.thinking = time.map_or(Thinking::UntilSure, |_| Thinking::Fixed);
            settings.move_seconds = time.unwrap_or(settings.move_seconds);
        }
    });
    ui.checkbox(&mut settings.show_both, "Show best moves for both").on_hover_text(
        "Also show what the engine would play for the other side. If not, it keeps that to \
         itself.",
    );
}
