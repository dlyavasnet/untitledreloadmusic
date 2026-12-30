//! The services' marks, used wherever their names used to be written.

use crate::{
    model::Source,
    theme::{bd, bd2, bold, fg, muted, s3},
    views::{centred, width_of},
};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

fn bytes(source: Source) -> &'static [u8] {
    match source {
        Source::Yandex => include_bytes!("../assets/services/yandex.png"),
        Source::Spotify => include_bytes!("../assets/services/spotify.png"),
        Source::SoundCloud => include_bytes!("../assets/services/soundcloud.png"),
        Source::YouTube => include_bytes!("../assets/services/youtube.png"),
    }
}

fn texture(ctx: &egui::Context, source: Source) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique(("brand", source));
    ctx.data(|d| d.get_temp(id)).or_else(|| {
        let image = image::load_from_memory(bytes(source)).ok()?.to_rgba8();
        let size = [image.width() as usize, image.height() as usize];
        let pixels = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
        let options = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
        let texture = ctx.load_texture("brand", pixels, options);
        ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
        Some(texture)
    })
}

/// The mark of a service, `size` points wide; `dim` for one that is not chosen.
pub fn mark(p: &egui::Painter, center: Pos2, source: Source, size: f32, dim: bool) {
    if let Some(texture) = texture(p.ctx(), source) {
        let rect = Rect::from_center_size(center, vec2(size, size));
        let tint = if dim { Color32::from_white_alpha(170) } else { Color32::WHITE };
        p.image(texture.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
    }
}

/// The mark in greys only, for screens that keep to black and white.
pub fn mark_mono(p: &egui::Painter, center: Pos2, source: Source, size: f32, tint: Color32) {
    let ctx = p.ctx();
    let id = egui::Id::new(("brand-mono", source as u8));
    let texture: Option<egui::TextureHandle> = ctx.data(|d| d.get_temp(id)).or_else(|| {
        let image = image::load_from_memory(bytes(source)).ok()?.to_rgba8();
        let size = [image.width() as usize, image.height() as usize];
        let grey: Vec<u8> = image
            .pixels()
            .flat_map(|px| {
                let luma = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32) as u8;
                [luma, luma, luma, px[3]]
            })
            .collect();
        let pixels = egui::ColorImage::from_rgba_unmultiplied(size, &grey);
        let options = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
        let texture = ctx.load_texture("brand-mono", pixels, options);
        ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
        Some(texture)
    });
    if let Some(texture) = texture {
        let rect = Rect::from_center_size(center, vec2(size, size));
        p.image(texture.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
    }
}

/// The mark in the corner of a track's cover.
pub fn badge(p: &egui::Painter, cover: Rect, source: Source) {
    let size = (cover.width() * 0.36).clamp(12.0, 22.0);
    let center = cover.max - vec2(size * 0.35, size * 0.35);
    p.circle_filled(center, size * 0.5 + 1.5, Color32::from_black_alpha(210));
    mark(p, center, source, size, false);
}

/// A filter pill showing a service's mark and, optionally, some text.
pub fn chip(ui: &mut Ui, source: Source, text: &str, active: bool) -> bool {
    let words = if text.is_empty() { 0.0 } else { width_of(ui.painter(), text, bold(9.0), 0.54) + 6.0 };
    let (rect, res) = ui.allocate_exact_size(vec2(32.0 + words, 22.0), Sense::click());
    let border = if active { fg() } else if res.hovered() { bd2() } else { bd() };
    let on = crate::anim::follow(ui.ctx(), res.id, active, 0.2);
    let fill = s3().gamma_multiply(on);
    ui.painter().rect(rect, 11.0, fill, Stroke::new(if active { 1.5 } else { 1.0 }, border), StrokeKind::Inside);
    mark(ui.painter(), pos2(rect.left() + 16.0, rect.center().y), source, 14.0, !active && !res.hovered());
    if !text.is_empty() {
        let at = pos2(rect.left() + 26.0 + words / 2.0 - 3.0, rect.center().y);
        centred(ui.painter(), at, text, bold(9.0), if active { fg() } else { muted() }, 0.54);
    }
    res.clicked()
}
