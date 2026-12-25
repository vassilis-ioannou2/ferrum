//! The Ferrum desktop application.

pub mod analysis;
pub mod app;
pub mod autosave;
pub mod board;
mod dialogs;
mod editor_panel;
mod engine_panel;
mod files;
pub mod icon;
mod moves_panel;
mod pieces;
mod play_panel;
pub mod review;
mod review_panel;
pub mod session;
pub mod settings;
pub mod sound;
mod theme;
mod widgets;

pub use app::FerrumApp;
