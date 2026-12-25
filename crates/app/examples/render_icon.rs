//! Renders `assets/icon.svg` to the formats that Windows, Linux and Macs want.
//! Only needed after changing the drawing:
//!
//! ```text
//! cargo run -p ferrum --example render_icon
//! ```

use eframe::egui::IconData;
use ferrum_app::icon;
use std::path::Path;

/// Wraps the image data in the PNG format, uncompressed colours and all.
fn png(image: &IconData) -> Vec<u8> {
    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(&mut data, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    let mut writer = encoder.write_header().expect("writing to memory works");
    writer.write_image_data(&image.rgba).expect("the size is right");
    writer.finish().expect("writing to memory works");
    data
}

/// An icon file for Windows is a directory followed by the images.
fn ico(sizes: &[u32]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes.iter().map(|size| png(&icon::render(*size))).collect();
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

/// On a Mac, icons have a margin, so that all of them look equally large.
fn with_margin(size: u32) -> IconData {
    let margin = (size as f32 * 0.078).round() as u32;
    let inner = icon::render(size - 2 * margin);
    let mut rgba = vec![0; (size * size * 4) as usize];
    for (y, row) in inner.rgba.chunks((inner.width * 4) as usize).enumerate() {
        let start = ((y as u32 + margin) * size + margin) as usize * 4;
        rgba[start..start + row.len()].copy_from_slice(row);
    }
    IconData { rgba, width: size, height: size }
}

/// In an icon file for Macs, the kind and the length stand in front of every image.
fn icns(images: &[(&[u8; 4], u32)]) -> Vec<u8> {
    let mut file = Vec::new();
    for (kind, size) in images {
        let image = png(&with_margin(*size));
        file.extend(*kind);
        file.extend((8 + image.len() as u32).to_be_bytes());
        file.extend(image);
    }
    let length = (8 + file.len() as u32).to_be_bytes();
    [b"icns", &length[..], &file].concat()
}

fn main() -> std::io::Result<()> {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    std::fs::write(assets.join("icon.ico"), ico(&[16, 24, 32, 48, 64, 128, 256]))?;
    std::fs::write(assets.join("icon.png"), png(&icon::render(256)))?;
    // The kinds stand for 16, 32, 128, 256 and 512 points on screens with a high resolution,
    // and for 128 points on others.
    let sizes = [
        (b"ic11", 32),
        (b"ic12", 64),
        (b"ic07", 128),
        (b"ic13", 256),
        (b"ic14", 512),
        (b"ic10", 1024),
    ];
    std::fs::write(assets.join("icon.icns"), icns(&sizes))?;
    println!("wrote icon.ico, icon.png and icon.icns in {}", assets.display());
    Ok(())
}
