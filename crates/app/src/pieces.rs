//! Piece artwork: embedded SVG files rendered to exactly the size needed.

use crate::settings::PieceSet;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use ferrum_core::Piece;
use resvg::{tiny_skia, usvg};

/// The twelve files of a set, in the order of [`Piece::ALL`].
macro_rules! artwork {
    ($dir:literal) => {
        [
            include_bytes!(concat!("../assets/pieces/", $dir, "/wP.svg")).as_slice(),
            include_bytes!(concat!("../assets/pieces/", $dir, "/bP.svg")),
            include_bytes!(concat!("../assets/pieces/", $dir, "/wN.svg")),
            include_bytes!(concat!("../assets/pieces/", $dir, "/bN.svg")),
            include_bytes!(concat!("../assets/pieces/", $dir, "/wB.svg")),
            include_bytes!(concat!("../assets/pieces/", $dir, "/bB.svg")),
            include_bytes!(concat!("../assets/pieces/", $dir, "/wR.svg")),
            include_bytes!(concat!("../assets/pieces/", $dir, "/bR.svg")),
            include_bytes!(concat!("../assets/pieces/", $dir, "/wQ.svg")),
            include_bytes!(concat!("../assets/pieces/", $dir, "/bQ.svg")),
            include_bytes!(concat!("../assets/pieces/", $dir, "/wK.svg")),
            include_bytes!(concat!("../assets/pieces/", $dir, "/bK.svg")),
        ]
    };
}

fn artwork(set: PieceSet) -> [&'static [u8]; 12] {
    match set {
        PieceSet::Classic => artwork!("classic"),
        PieceSet::Chessnut => artwork!("chessnut"),
        PieceSet::Modern => artwork!("modern"),
        PieceSet::Celtic => artwork!("celtic"),
        PieceSet::Fantasy => artwork!("fantasy"),
        PieceSet::Spatial => artwork!("spatial"),
    }
}

/// Renders one piece into a square image of `size` pixels.
pub fn render(set: PieceSet, piece: Piece, size: u32) -> ColorImage {
    let size = size.max(1);
    let mut pixmap = tiny_skia::Pixmap::new(size, size).expect("the size is not zero");
    let svg = artwork(set)[piece.idx()];
    if let Ok(tree) =
        usvg::Tree::from_data(svg, &usvg::Options::default(), &usvg::Resolvers::default())
    {
        let scale = size as f32 / tree.size().width().max(tree.size().height());
        let dx = (size as f32 - tree.size().width() * scale) / 2.0;
        let dy = (size as f32 - tree.size().height() * scale) / 2.0;
        let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy);
        resvg::render(&tree, transform, &mut pixmap.as_mut());
    }
    ColorImage::from_rgba_premultiplied([size as usize; 2], pixmap.data())
}

/// All of a texture.
const WHOLE: egui::Rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));

/// How long a new board size must be stable before pieces are rendered again.
const SETTLE_SECONDS: f64 = 0.12;

/// Textures for the selected piece set at the current board size.
#[derive(Default)]
pub struct PieceTextures {
    key: Option<(PieceSet, u32)>,
    textures: Vec<TextureHandle>,
    pending: Option<(u32, f64)>,
}

impl PieceTextures {
    /// Makes sure textures for `set` exist. While the window is being resized
    /// the old ones are scaled, and sharp ones follow as soon as it rests.
    pub fn prepare(&mut self, ctx: &egui::Context, set: PieceSet, size: u32) {
        let size = size.clamp(16, 512);
        if self.key == Some((set, size)) {
            self.pending = None;
            return;
        }
        if self.key.is_some_and(|(old, _)| old == set) {
            let now = ctx.input(|i| i.time);
            let since = match self.pending {
                Some((pending, since)) if pending == size => since,
                _ => now,
            };
            self.pending = Some((size, since));
            let left = SETTLE_SECONDS - (now - since);
            if left > 0.0 {
                ctx.request_repaint_after_secs(left as f32);
                return;
            }
        }
        self.pending = None;
        self.key = Some((set, size));
        self.textures = Piece::ALL
            .into_iter()
            .map(|piece| {
                let name = format!("piece-{}", piece.letter());
                ctx.load_texture(name, render(set, piece, size), TextureOptions::LINEAR)
            })
            .collect();
    }

    pub fn paint(&self, painter: &egui::Painter, piece: Piece, rect: egui::Rect, opacity: f32) {
        if let Some(texture) = self.textures.get(piece.idx()) {
            let tint = egui::Color32::from_white_alpha((opacity * 255.0) as u8);
            painter.image(texture.id(), rect, WHOLE, tint);
        }
    }

    /// Paints a piece that is not standing upright, turned clockwise by `angle`.
    pub fn paint_tilted(
        &self,
        painter: &egui::Painter,
        piece: Piece,
        rect: egui::Rect,
        angle: f32,
    ) {
        if let Some(texture) = self.textures.get(piece.idx()) {
            let mut mesh = egui::Mesh::with_texture(texture.id());
            mesh.add_rect_with_uv(rect, WHOLE, egui::Color32::WHITE);
            mesh.rotate(egui::emath::Rot2::from_angle(angle), rect.center());
            painter.add(egui::Shape::mesh(mesh));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_piece_of_every_set_renders() {
        for set in PieceSet::ALL {
            for piece in Piece::ALL {
                let image = render(set, piece, 64);
                assert_eq!(image.resolution(), [64, 64]);
                let drawn = image.pixels().iter().filter(|p| p.a() > 128).count();
                assert!(drawn > 300, "{} {piece:?} covers only {drawn} pixels", set.name());
                assert!(drawn < 3600, "{} {piece:?} fills the whole square", set.name());
            }
        }
    }
}
