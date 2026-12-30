//! Colour emoji for the profile picture, drawn by the system's own emoji font.

use eframe::egui::{self, Color32};
#[cfg(target_os = "macos")]
use std::ffi::{CString, c_char};

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn ur_render_emoji(text: *const c_char, size: i32, out: *mut u8) -> i32;
}

const SIDE: usize = 160;

/// Backgrounds to choose from, behind an emoji or a letter.
pub const PALETTE: [u32; 12] = [
    0xff5a5f, 0xff8a3d, 0xffc53d, 0x6ee05a, 0x2bd4a7, 0x3db8ff, 0x5b6bff, 0x9b5cff, 0xff5cb8, 0xf2f2f2, 0x3a3a3a, 0x8a8a8a,
];

/// Some to pick with one click.
pub const PRESETS: [&str; 12] = ["🎧", "🎵", "🔥", "🌙", "✨", "🦊", "🐼", "🌈", "💿", "🎸", "👾", "🍉"];

/// The colour for a stored choice; `None` while nothing was chosen (0).
pub fn swatch(choice: usize) -> Option<Color32> {
    let rgb = *PALETTE.get(choice.checked_sub(1)?)?;
    Some(Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
}

/// The first emoji of whatever was typed or pasted, joiners and tones included.
pub fn first_emoji(text: &str) -> String {
    let mut chars = text.chars().filter(|c| !c.is_whitespace() && !c.is_ascii_alphanumeric()).peekable();
    let mut out = String::new();
    let Some(first) = chars.next() else { return out };
    out.push(first);
    let regional = |c: char| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c);
    if regional(first) {
        if let Some(second) = chars.next_if(|c| regional(*c)) {
            out.push(second);
        }
        return out;
    }
    while let Some(next) = chars.peek().copied() {
        let tone = ('\u{1F3FB}'..='\u{1F3FF}').contains(&next);
        if next == '\u{FE0F}' || tone {
            out.push(next);
            chars.next();
        } else if next == '\u{200D}' {
            out.push(next);
            chars.next();
            if let Some(joined) = chars.next() {
                out.push(joined);
            }
        } else {
            break;
        }
    }
    out
}

/// SIDE by SIDE pixels, RGBA, premultiplied.
#[cfg(target_os = "macos")]
fn render(emoji: &str) -> Option<Vec<u8>> {
    let text = CString::new(emoji).ok()?;
    let mut pixels = vec![0u8; SIDE * SIDE * 4];
    // SAFETY: the buffer holds SIDE * SIDE RGBA pixels, as the call expects.
    let drawn = unsafe { ur_render_emoji(text.as_ptr(), SIDE as i32, pixels.as_mut_ptr()) };
    (drawn != 0).then_some(pixels)
}

/// The same through Direct2D, which knows the colour layers of Segoe UI Emoji.
#[cfg(windows)]
fn render(emoji: &str) -> Option<Vec<u8>> {
    use windows::{
        Win32::{
            Graphics::{
                Direct2D::{Common::*, *},
                DirectWrite::*,
                Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
                Imaging::*,
            },
            System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
        },
        core::w,
    };
    let side = SIDE as f32;
    let text: Vec<u16> = emoji.encode_utf16().collect();
    // SAFETY: COM objects are used on this thread only and released on return;
    // the pixels are copied into a buffer of the size given with it.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let imaging: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let bitmap = imaging.CreateBitmap(SIDE as u32, SIDE as u32, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad).ok()?;
        let drawing: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
        let writing: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        let format = writing.CreateTextFormat(
            w!("Segoe UI Emoji"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, side * 0.72, w!("en-us"),
        ).ok()?;
        format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER).ok()?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER).ok()?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).ok()?;
        let settings = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let target = drawing.CreateWicBitmapRenderTarget(&bitmap, &settings).ok()?;
        let ink = target.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, None).ok()?;
        target.BeginDraw();
        target.Clear(None);
        let place = D2D_RECT_F { left: 0.0, top: 0.0, right: side, bottom: side };
        target.DrawText(&text, &format, &place, &ink, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
        target.EndDraw(None, None).ok()?;
        let mut pixels = vec![0u8; SIDE * SIDE * 4];
        bitmap.CopyPixels(std::ptr::null(), SIDE as u32 * 4, &mut pixels).ok()?;
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        pixels.iter().any(|v| *v != 0).then_some(pixels)
    }
}

/// The emoji as a texture, drawn once and kept.
pub fn texture(ctx: &egui::Context, emoji: &str) -> Option<egui::TextureHandle> {
    let id = egui::Id::new(("emoji", emoji));
    if let Some(found) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(found);
    }
    let pixels = render(emoji)?;
    let image = egui::ColorImage::from_rgba_premultiplied([SIDE, SIDE], &pixels);
    let handle = ctx.load_texture("emoji", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, handle.clone()));
    Some(handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_only_the_first_emoji() {
        assert_eq!(first_emoji("🎧🎵"), "🎧");
        assert_eq!(first_emoji(" 🇷🇺🇺🇸"), "🇷🇺");
        assert_eq!(first_emoji("👍🏽x"), "👍🏽");
        assert_eq!(first_emoji("abc"), "");
        assert_eq!(first_emoji("👨\u{200D}💻🎧"), "👨\u{200D}💻");
    }

    #[test]
    fn nothing_chosen_has_no_colour() {
        assert!(swatch(0).is_none());
        assert!(swatch(1).is_some());
        assert!(swatch(PALETTE.len()).is_some());
        assert!(swatch(PALETTE.len() + 1).is_none());
    }

    #[test]
    fn the_system_font_draws_colour() {
        let ctx = egui::Context::default();
        let texture = texture(&ctx, "🔥").expect("drawn");
        assert_eq!(texture.size(), [SIDE, SIDE]);
    }
}
