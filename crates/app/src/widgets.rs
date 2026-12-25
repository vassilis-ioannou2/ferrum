//! Small building blocks shared by the panels.

use crate::theme;
use eframe::egui::{
    self, Align2, Button, Color32, CornerRadius, Frame, Margin, Rect, Response, RichText, Sense,
    Stroke, Ui, lerp, pos2, vec2,
};

/// A thin line between two parts of a panel.
pub fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    let line = Stroke::new(1.0, theme::BORDER);
    ui.painter().hline(rect.x_range(), rect.center().y, line);
}

/// A button showing a single icon. The label is used for the tooltip and by
/// screen readers.
pub fn icon_button(ui: &mut Ui, icon: &str, label: &str, enabled: bool, width: f32) -> Response {
    let button = Button::new(RichText::new(icon).size(17.0))
        .min_size(vec2(width, 28.0))
        .frame_when_inactive(false);
    let response = ui.add_enabled(enabled, button);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    response.on_hover_text(label).on_disabled_hover_text(label)
}

/// A button that is only an icon and a text until the pointer is on it.
pub fn flat_button(ui: &mut Ui, icon: &str, label: &str, enabled: bool) -> Response {
    let button = Button::new(format!("{icon}  {label}")).frame_when_inactive(false);
    let response = ui.add_enabled(enabled, button);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    response
}

/// A button with an icon in front of its text.
pub fn labeled_button(ui: &mut Ui, icon: &str, label: &str, enabled: bool) -> Response {
    let response = ui.add_enabled(enabled, Button::new(format!("{icon}  {label}")));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    response
}

/// A flat button that looks pressed as long as something is on.
pub fn toggle_button(ui: &mut Ui, icon: &str, label: &str, on: bool) -> Response {
    let mut button = Button::new(format!("{icon}  {label}")).frame_when_inactive(on);
    if on {
        button = button.fill(theme::ACCENT_DARK);
    }
    let response = ui.add(button);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
    response
}

const BIG_BUTTON_HEIGHT: f32 = 34.0;

/// The most important action of a panel, with its text in the middle.
pub fn primary_button(ui: &mut Ui, icon: &str, label: &str, enabled: bool, width: f32) -> Response {
    let fill = if enabled { theme::PRIMARY } else { theme::RAISED };
    let size = vec2(width, BIG_BUTTON_HEIGHT);
    let text = RichText::new(format!("{icon}  {label}")).color(Color32::WHITE);
    let button = Button::new(text).fill(fill).min_size(size);
    let layout = egui::Layout::centered_and_justified(egui::Direction::LeftToRight);
    let response =
        ui.allocate_ui_with_layout(size, layout, |ui| ui.add_enabled(enabled, button)).inner;
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    response
}

/// A title and a switch at the end of the line. All of it can be clicked.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let size = vec2(ui.available_width(), 28.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let state = *on;
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, state, label));
    if response.hovered() {
        ui.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    let font = theme::medium(14.5);
    painter.text(rect.left_center(), Align2::LEFT_CENTER, label, font, theme::TEXT);

    let how_far = ui.ctx().animate_bool_responsive(response.id, *on);
    let track = Rect::from_min_size(rect.right_center() - vec2(38.0, 10.0), vec2(38.0, 20.0));
    let off = if response.hovered() { theme::RAISED_HOVER } else { theme::RAISED };
    let fill = if *on { theme::PRIMARY } else { off };
    painter.rect_filled(track, CornerRadius::same(10), fill);
    let knob = pos2(lerp(track.left() + 10.0..=track.right() - 10.0, how_far), track.center().y);
    let color = if *on { Color32::WHITE } else { theme::TEXT_DIM };
    painter.circle_filled(knob, 7.0, color);
    response
}

/// A row of mutually exclusive choices. Returns `true` when the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(theme::BACKGROUND)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                ui.spacing_mut().button_padding.x = 8.0;
                for (option, label) in options {
                    let selected = value == option;
                    let color = if selected { Color32::WHITE } else { theme::TEXT_DIM };
                    let fill = if selected { theme::RAISED_HOVER } else { Color32::TRANSPARENT };
                    let button = Button::new(RichText::new(*label).color(color))
                        .fill(fill)
                        .corner_radius(CornerRadius::same(6));
                    let response = ui.add(button);
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, *label)
                    });
                    if response.clicked() && !selected {
                        *value = *option;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// A small heading above a group of controls.
pub fn section(ui: &mut Ui, title: &str) -> Response {
    ui.label(RichText::new(title.to_uppercase()).font(theme::bold(11.0)).color(theme::TEXT_FAINT))
}

/// Height of a line with controls.
const ROW_HEIGHT: f32 = 32.0;

/// A control with a caption in front of it. Captions of one column line up.
pub fn row<R>(ui: &mut Ui, label: &str, width: f32, control: impl FnOnce(&mut Ui) -> R) -> R {
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), ROW_HEIGHT), layout, |ui| {
        ui.set_min_height(ROW_HEIGHT);
        ui.allocate_ui_with_layout(vec2(width, ROW_HEIGHT), layout, |ui| {
            ui.set_min_width(width);
            ui.label(label);
        });
        control(ui)
    })
    .inner
}

pub fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::TEXT_DIM)
}
