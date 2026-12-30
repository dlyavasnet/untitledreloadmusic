//! The line icons of the UNTITLED design, rasterised from their SVG sources.

use eframe::egui::{self, Color32, Rect, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Icon {
    Home,
    Sidebar,
    Heart,
    HeartFilled,
    Dislike,
    Shuffle,
    Prev,
    Play,
    Pause,
    Next,
    Repeat,
    RepeatOne,
    Queue,
    Devices,
    Mic,
    Mini,
    Full,
    Volume,
    Muted,
    Back,
    Forward,
    Plus,
    Eq,
    Close,
    Clock,
    Download,
    Info,
    User,
    Link,
}

/// (body, stroke width). A width of zero means a filled glyph.
fn source(icon: Icon) -> (&'static str, f32) {
    const HEART: &str = r#"<path d="M20.84 4.61a5.5 5.5 0 00-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 00-7.78 7.78l1.06 1.06L12 21.23l7.78-7.78 1.06-1.06a5.5 5.5 0 000-7.78z"/>"#;
    match icon {
        Icon::Home => (r#"<path d="M3 9l9-7 9 7v11a2 2 0 01-2 2H5a2 2 0 01-2-2z"/>"#, 2.5),
        Icon::Sidebar => (r#"<rect x="3" y="4" width="18" height="16" rx="2"/><line x1="9" y1="4" x2="9" y2="20"/>"#, 2.2),
        Icon::Heart => (HEART, 2.5),
        Icon::HeartFilled => (HEART, 0.0),
        Icon::Dislike => (r#"<path d="M7 3H4a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h3m0-12h11a2 2 0 0 1 2 2l-1 8a2 2 0 0 1-2 2h-4l1 5a2 2 0 0 1-3 2l-4-7V3z"/>"#, 2.0),
        Icon::Shuffle => (r#"<polyline points="16 3 21 3 21 8"/><line x1="4" y1="20" x2="21" y2="3"/><polyline points="21 16 21 21 16 21"/><line x1="15" y1="15" x2="21" y2="21"/>"#, 2.5),
        Icon::Prev => (r#"<path d="M6 6h2v12H6zm3.5 6l8.5 6V6z"/>"#, 0.0),
        Icon::Play => (r#"<path d="M8 5v14l11-7z"/>"#, 0.0),
        Icon::Pause => (r#"<path d="M6 19h4V5H6zm8-14v14h4V5z"/>"#, 0.0),
        Icon::Next => (r#"<path d="M6 18l8.5-6L6 6v12zm2-8.14L11.03 12 8 14.14V9.86zM16 6h2v12h-2z"/>"#, 0.0),
        Icon::Repeat => (r#"<polyline points="17 1 21 5 17 9"/><path d="M3 11V9a4 4 0 014-4h14"/><polyline points="7 23 3 19 7 15"/><path d="M21 13v2a4 4 0 01-4 4H3"/>"#, 2.5),
        Icon::RepeatOne => (r#"<polyline points="17 1 21 5 17 9"/><path d="M3 11V9a4 4 0 014-4h14"/><polyline points="7 23 3 19 7 15"/><path d="M21 13v2a4 4 0 01-4 4H3"/><path d="M11 10l1.5-1v6"/>"#, 2.5),
        Icon::Queue => (r#"<line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><line x1="3" y1="6" x2="3.01" y2="6"/><line x1="3" y1="12" x2="3.01" y2="12"/><line x1="3" y1="18" x2="3.01" y2="18"/>"#, 2.5),
        Icon::Devices => (r#"<rect x="4" y="2" width="16" height="20" rx="2"/><circle cx="12" cy="14" r="4"/><line x1="12" y1="6" x2="12.01" y2="6"/>"#, 2.5),
        Icon::Mic => (r#"<rect x="9" y="2" width="6" height="11" rx="3"/><path d="M5 10a7 7 0 0 0 14 0"/><line x1="12" y1="17" x2="12" y2="22"/><line x1="8" y1="22" x2="16" y2="22"/>"#, 2.5),
        Icon::Mini => (r#"<rect x="2" y="4" width="20" height="16" rx="2"/><rect x="12" y="12" width="7" height="5"/>"#, 2.5),
        Icon::Full => (r#"<polyline points="15 3 21 3 21 9"/><polyline points="9 21 3 21 3 15"/><line x1="21" y1="3" x2="14" y2="10"/><line x1="3" y1="21" x2="10" y2="14"/>"#, 2.5),
        Icon::Volume => (r#"<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 010 7.07"/>"#, 2.5),
        Icon::Muted => (r#"<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><line x1="23" y1="9" x2="17" y2="15"/><line x1="17" y1="9" x2="23" y2="15"/>"#, 2.5),
        Icon::Back => (r#"<polyline points="15 18 9 12 15 6"/>"#, 2.5),
        Icon::Forward => (r#"<polyline points="9 18 15 12 9 6"/>"#, 2.5),
        Icon::Eq => (r#"<line x1="4" y1="21" x2="4" y2="14"/><line x1="4" y1="10" x2="4" y2="3"/><line x1="12" y1="21" x2="12" y2="12"/><line x1="12" y1="8" x2="12" y2="3"/><line x1="20" y1="21" x2="20" y2="16"/><line x1="20" y1="12" x2="20" y2="3"/><line x1="1" y1="14" x2="7" y2="14"/><line x1="9" y1="8" x2="15" y2="8"/><line x1="17" y1="16" x2="23" y2="16"/>"#, 2.5),
        Icon::Clock => (r#"<circle cx="12" cy="12" r="9"/><polyline points="12 7 12 12 16 14"/>"#, 2.5),
        Icon::Close => (r#"<line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>"#, 2.5),
        Icon::Download => (r#"<path d="M12 3v12"/><polyline points="7 11 12 16 17 11"/><path d="M4 20h16"/>"#, 2.5),
        Icon::Info => (r#"<circle cx="12" cy="12" r="9"/><line x1="12" y1="11" x2="12" y2="16"/><line x1="12" y1="8" x2="12.01" y2="8"/>"#, 2.5),
        Icon::User => (r#"<circle cx="12" cy="8" r="4"/><path d="M4 21a8 8 0 0116 0"/>"#, 2.5),
        Icon::Link => (r#"<path d="M10 14a4 4 0 006 0l3-3a4 4 0 00-6-6l-1 1"/><path d="M14 10a4 4 0 00-6 0l-3 3a4 4 0 006 6l1-1"/>"#, 2.5),
        Icon::Plus => (r#"<line x1="12" y1="5" x2="12" y2="19"/><line x1="5" y1="12" x2="19" y2="12"/>"#, 2.5),
    }
}

fn rasterise(icon: Icon, px: u32) -> Option<egui::ColorImage> {
    use resvg::{tiny_skia, usvg};
    let (body, width) = source(icon);
    let style = if width > 0.0 {
        format!(r##"fill="none" stroke="#fff" stroke-width="{width}""##)
    } else {
        r##"fill="#fff""##.to_string()
    };
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" {style}>{body}</svg>"#);
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default()).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(px, px)?;
    let scale = px as f32 / 24.0;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    Some(egui::ColorImage::from_rgba_premultiplied([px as usize; 2], pixmap.data()))
}

/// Draws an icon of `size` points centred on `center`.
pub fn paint(p: &egui::Painter, center: egui::Pos2, icon: Icon, size: f32, color: Color32) {
    let ctx = p.ctx();
    let px = (size * ctx.pixels_per_point()).round().max(1.0) as u32;
    let id = egui::Id::unique(("icon", icon, px));
    let texture = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)).or_else(|| {
        let texture = ctx.load_texture("icon", rasterise(icon, px)?, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
        Some(texture)
    });
    if let Some(texture) = texture {
        let rect = Rect::from_center_size(center, vec2(size, size));
        p.image(texture.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_rasterises() {
        use Icon::*;
        for icon in [Home, Sidebar, Heart, HeartFilled, Dislike, Clock, Shuffle, Prev, Play, Pause, Next, Repeat, RepeatOne, Queue, Devices, Mic, Mini, Full, Volume, Muted, Back, Forward, Plus, Download, Info, User, Link] {
            let image = rasterise(icon, 32).unwrap();
            assert!(image.as_raw().iter().any(|&byte| byte > 0));
        }
    }
}
