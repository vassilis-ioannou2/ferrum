//! The picture of the engine, an ingot of iron, which is also the application's
//! icon.

use eframe::egui::{
    self, Color32, ColorImage, IconData, Rect, TextureHandle, TextureOptions, Ui, pos2,
};
use resvg::{tiny_skia, usvg};

const DRAWING: &[u8] = include_bytes!("../assets/icon.svg");
/// The same without the atomic number, for sizes in which nobody could read it.
const SMALL_DRAWING: &[u8] = include_bytes!("../assets/icon-small.svg");

/// Renders the picture with `size` pixels on each side.
pub fn render(size: u32) -> IconData {
    let size = size.max(1);
    let drawing = if size <= 32 { SMALL_DRAWING } else { DRAWING };
    let mut pixmap = tiny_skia::Pixmap::new(size, size).expect("the size is not zero");
    if let Ok(tree) =
        usvg::Tree::from_data(drawing, &usvg::Options::default(), &usvg::Resolvers::default())
    {
        let scale = size as f32 / tree.size().width();
        resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    }
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    IconData { rgba, width: size, height: size }
}

/// Paints the picture into a square, always sharp.
pub fn paint(ui: &Ui, square: Rect) {
    let pixels = (square.width() * ui.pixels_per_point()).round().clamp(1.0, 1024.0) as u32;
    let id = egui::Id::unique(("picture of the engine", square.width().round() as u32));
    let known: Option<(u32, TextureHandle)> = ui.data(|d| d.get_temp(id));
    let texture = match known {
        Some((rendered, texture)) if rendered == pixels => texture,
        _ => {
            let IconData { rgba, width, height } = render(pixels);
            let image =
                ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &rgba);
            let texture = ui.ctx().load_texture("engine", image, TextureOptions::LINEAR);
            ui.data_mut(|d| d.insert_temp(id, (pixels, texture.clone())));
            texture
        }
    };
    let everything = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(texture.id(), square, everything, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_has_a_shape() {
        let icon = render(64);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        let alpha = |x: usize, y: usize| icon.rgba[(y * 64 + x) * 4 + 3];
        assert_eq!(alpha(0, 0), 0, "the corners are round");
        assert_eq!(alpha(32, 32), 255);
    }

    #[test]
    fn small_icons_have_their_own_drawing() {
        // In the large drawing, the atomic number is in the upper left corner.
        let brightest = |size: usize| {
            let icon = render(size as u32);
            let corner = |i: &usize| i % size < size / 2 && i / size < size / 4;
            let opaque = |i: &usize| icon.rgba[i * 4 + 3] == 255;
            let pixels = (0..size * size).filter(corner).filter(opaque);
            pixels.map(|i| icon.rgba[i * 4]).max()
        };
        assert!(brightest(64) > Some(200));
        assert!(brightest(32) < Some(120));
    }
}
