//! Renders `assets/icon.svg` to the formats that Windows and Linux want.
//! Only needed after changing the drawing:
//!
//! ```text
//! cargo run -p ferrum --example render_icon
//! ```

use std::path::Path;

/// Wraps the image data in the PNG format, uncompressed colours and all.
fn png(size: u32) -> Vec<u8> {
    let image = ferrum_app::icon::render(size);
    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(&mut data, size, size);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("writing to memory works");
    writer.write_image_data(&image.rgba).expect("the size is right");
    writer.finish().expect("writing to memory works");
    data
}

/// An icon file is a directory followed by the images.
fn ico(sizes: &[u32]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes.iter().map(|size| png(*size)).collect();
    let mut file = Vec::new();
    file.extend([0u8, 0, 1, 0]);
    file.extend((sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (size, image) in sizes.iter().zip(&images) {
        // 256 is written as 0.
        file.extend([*size as u8, *size as u8, 0, 0, 1, 0, 32, 0]);
        file.extend((image.len() as u32).to_le_bytes());
        file.extend(offset.to_le_bytes());
        offset += image.len() as u32;
    }
    for image in images {
        file.extend(image);
    }
    file
}

fn main() -> std::io::Result<()> {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    std::fs::write(assets.join("icon.ico"), ico(&[16, 24, 32, 48, 64, 128, 256]))?;
    std::fs::write(assets.join("icon.png"), png(256))?;
    println!("wrote icon.ico and icon.png in {}", assets.display());
    Ok(())
}
