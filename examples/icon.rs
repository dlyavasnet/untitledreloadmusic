//! Renders bundle/icon.png into a macOS iconset (rounded square with margins).
//! Usage: cargo run --release --example icon -- <iconset directory>

use image::{Rgba, RgbaImage, imageops};

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).expect("output directory"));
    std::fs::create_dir_all(&out).unwrap();
    let source = image::load_from_memory(include_bytes!("../bundle/icon.png")).unwrap();
    // Apple's grid: an 824 px tile with 185 px corners inside 1024 px.
    let tile = source.resize_exact(824, 824, imageops::FilterType::Lanczos3).to_rgba8();
    let mut master = RgbaImage::from_pixel(1024, 1024, Rgba([0, 0, 0, 0]));
    let radius = 185.0_f32;
    for (x, y, pixel) in tile.enumerate_pixels() {
        let dx = (radius - x as f32 - 0.5).max(x as f32 + 0.5 - (824.0 - radius)).max(0.0);
        let dy = (radius - y as f32 - 0.5).max(y as f32 + 0.5 - (824.0 - radius)).max(0.0);
        let cover = (radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
        let mut p = *pixel;
        p[3] = (p[3] as f32 * cover) as u8;
        master.put_pixel(x + 100, y + 100, p);
    }
    for size in [16u32, 32, 128, 256, 512] {
        for scale in [1u32, 2] {
            let name = if scale == 1 { format!("icon_{size}x{size}.png") } else { format!("icon_{size}x{size}@2x.png") };
            imageops::resize(&master, size * scale, size * scale, imageops::FilterType::Lanczos3)
                .save(out.join(name))
                .unwrap();
        }
    }
}
