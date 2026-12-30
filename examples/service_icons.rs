//! Turns the services' logos into small round marks: `cargo run --example service_icons -- <dir>`.

fn main() {
    let dir = std::env::args().nth(1).expect("directory with 8.png … 11.png");
    // (source file, result, crop in thousandths: left, top, side; corner radius in thousandths)
    for (file, name, crop, radius) in [
        ("8.png", "yandex", (0, 0, 1000), 110),
        ("9.png", "spotify", (106, 106, 788), 500),
        ("10.png", "soundcloud", (0, 0, 1000), 500),
        ("11.png", "youtube", (0, 0, 1000), 500),
    ] {
        let image = image::open(format!("{dir}/{file}")).unwrap().to_rgba8();
        let full = image.width().min(image.height());
        let part = |v: u32| full * v / 1000;
        let cut = image::imageops::crop_imm(&image, part(crop.0), part(crop.1), part(crop.2), part(crop.2)).to_image();
        let mut small = image::imageops::resize(&cut, 72, 72, image::imageops::FilterType::Lanczos3);
        let r = 72.0 * radius as f32 / 1000.0;
        for (x, y, pixel) in small.enumerate_pixels_mut() {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let dx = px - px.clamp(r, 72.0 - r);
            let dy = py - py.clamp(r, 72.0 - r);
            let cover = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            pixel.0[3] = (pixel.0[3] as f32 * cover) as u8;
        }
        small.save(format!("assets/services/{name}.png")).unwrap();
    }
}
