//! Tokens and fonts of the UNTITLED design: near black surfaces, white accent,
//! Space Mono for text and Unbounded for headings.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke};
use crate::store::{Config, CustomColors, FontChoice};
use std::sync::{OnceLock, RwLock, atomic::{AtomicUsize, Ordering}};

pub const THEMES: [&str; 4] = ["Тёмная", "Чёрная", "Белая", "Кофе"];

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static CUSTOM: RwLock<CustomColors> = RwLock::new(CustomColors {
    background: [18, 19, 30], surface: [35, 38, 57], foreground: [235, 230, 255],
});
pub const CUSTOM_THEME: usize = 4;


fn light() -> bool {
    match CURRENT.load(Ordering::Relaxed) {
        CUSTOM_THEME => {
            let [r, g, b] = CUSTOM.read().unwrap().background;
            0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32 > 145.0
        }
        theme => theme >= 2,
    }
}

/// The CSS variables of the four themes: bg, s1..s4, text, soft, muted, faint, g5, g8.
const PALETTES: [[u32; 11]; 4] = [
    [0x000000, 0x0c0c0c, 0x141414, 0x1e1e1e, 0x282828, 0xffffff, 0xe5e5e5, 0x888888, 0x666666, 0x777777, 0xcccccc],
    [0x000000, 0x050505, 0x0a0a0a, 0x111111, 0x181818, 0xffffff, 0xe5e5e5, 0x777777, 0x555555, 0x666666, 0xbbbbbb],
    [0xf5f5f5, 0xefefef, 0xe8e8e8, 0xdddddd, 0xd0d0d0, 0x111111, 0x111111, 0x777777, 0xaaaaaa, 0x999999, 0x333333],
    [0xf2ece4, 0xede5db, 0xe6ddd2, 0xddd3c5, 0xd4c9b8, 0x1a0e05, 0x2a1a0a, 0x7a6a5a, 0xb0a090, 0x9a8a7a, 0x3a2a1a],
];

fn color(slot: usize) -> Color32 {
    let theme = CURRENT.load(Ordering::Relaxed);
    if theme == CUSTOM_THEME {
        let c = *CUSTOM.read().unwrap();
        let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
        let back = rgb(c.background);
        let panel = rgb(c.surface);
        let text = rgb(c.foreground);
        let mix = |a: Color32, b: Color32, t: f32| Color32::from_rgb(
            egui::lerp(a.r() as f32..=b.r() as f32, t) as u8,
            egui::lerp(a.g() as f32..=b.g() as f32, t) as u8,
            egui::lerp(a.b() as f32..=b.b() as f32, t) as u8,
        );
        return match slot {
            0 => back, 1 => panel, 2 => mix(panel, text, 0.05), 3 => mix(panel, text, 0.10),
            4 => mix(panel, text, 0.18), 5 => text, 6 => mix(text, back, 0.1),
            7 => mix(text, back, 0.43), 8 => mix(text, back, 0.6),
            9 => mix(text, back, 0.5), _ => mix(text, back, 0.2),
        };
    }
    let hex = PALETTES[theme.min(3)][slot];
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

macro_rules! slots {
    ($($name:ident = $slot:expr),*) => { $(pub fn $name() -> Color32 { color($slot) })* };
}
slots!(bg = 0, s1 = 1, s2 = 2, s3 = 3, s4 = 4, fg = 5, soft = 6, muted = 7, faint = 8, g5 = 9, g8 = 10);

/// White on dark themes, black on light ones, with the given opacity.
pub fn ink(alpha: u8) -> Color32 {
    if light() { Color32::from_black_alpha(alpha) } else { Color32::from_white_alpha(alpha) }
}

pub fn bd() -> Color32 {
    ink(18)
}

pub fn bd2() -> Color32 {
    ink(33)
}

fn named(name: &str, size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(name.into()))
}

/// Unbounded 900, for page titles.
pub fn display(size: f32) -> FontId {
    named("display", size)
}

/// Unbounded 600, for section titles.
pub fn label(size: f32) -> FontId {
    named("label", size)
}

pub fn bold(size: f32) -> FontId {
    named("bold", size)
}

/// Fonts of the system for the letters the bundled ones lack.
#[cfg(not(windows))]
const FALLBACK: &[(&str, &str)] = &[("sfmono", "/System/Library/Fonts/SFNSMono.ttf"), ("sf", "/System/Library/Fonts/SFNS.ttf")];
#[cfg(windows)]
const FALLBACK: &[(&str, &str)] = &[("sfmono", r"C:\Windows\Fonts\consola.ttf"), ("sf", r"C:\Windows\Fonts\segoeui.ttf"), ("symbols", r"C:\Windows\Fonts\seguisym.ttf")];
#[cfg(not(windows))]
const FALLBACK_BOLD: &str = "/System/Library/Fonts/SFNSMono.ttf";
#[cfg(windows)]
const FALLBACK_BOLD: &str = r"C:\Windows\Fonts\consolab.ttf";

const UNBOUNDED: &[u8] = include_bytes!("../assets/fonts/Unbounded.ttf");
const MONO: &[u8] = include_bytes!("../assets/fonts/SpaceMono-Regular.ttf");
const MONO_BOLD: &[u8] = include_bytes!("../assets/fonts/SpaceMono-Bold.ttf");

pub fn apply(ctx: &egui::Context) {
    apply_font(ctx, None);
}

pub fn apply_font(ctx: &egui::Context, choice: Option<&FontChoice>) {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, data: FontData| {
        fonts.font_data.insert(name.into(), data.into());
    };
    add("spacemono", FontData::from_static(MONO));
    add("spacemono-bold", FontData::from_static(MONO_BOLD));
    for (name, weight) in [("unbounded-900", 900.0), ("unbounded-600", 600.0)] {
        let mut data = FontData::from_static(UNBOUNDED);
        data.tweak.coords.push(b"wght", weight);
        add(name, data);
    }
    // Space Mono has no Cyrillic, so the system mono font covers it.
    let mut fallback = Vec::new();
    for (name, path) in FALLBACK {
        if let Ok(bytes) = std::fs::read(path) {
            add(name, FontData::from_owned(bytes));
            fallback.push(name.to_string());
        }
    }
    // Cyrillic must be bold too where the design asks for bold.
    if let Ok(bytes) = std::fs::read(FALLBACK_BOLD) {
        #[allow(unused_mut)]
        let mut data = FontData::from_owned(bytes);
        #[cfg(target_os = "macos")]
        data.tweak.coords.push(b"wght", 700.0);
        add("sfmono-bold", data);
    }
    fallback.extend(fonts.families[&FontFamily::Proportional].clone());
    let family = |first: &str| {
        let mut list = vec![first.to_string()];
        list.extend(fallback.clone());
        list
    };
    fonts.families.insert(FontFamily::Proportional, family("spacemono"));
    fonts.families.insert(FontFamily::Monospace, family("spacemono"));
    let mut heavy = family("spacemono-bold");
    if fonts.font_data.contains_key("sfmono-bold") {
        heavy.insert(1, "sfmono-bold".into());
    }
    fonts.families.insert(FontFamily::Name("bold".into()), heavy);
    fonts.families.insert(FontFamily::Name("display".into()), family("unbounded-900"));
    fonts.families.insert(FontFamily::Name("label".into()), family("unbounded-600"));
    if let Some(choice) = choice {
        if let Ok(bytes) = std::fs::read(&choice.path) {
            let mut data = FontData::from_owned(bytes);
            data.index = choice.index;
            fonts.font_data.insert("user-font".into(), data.into());
            for family in fonts.families.values_mut() {
                family.insert(0, "user-font".into());
            }
        }
    }
    ctx.set_fonts(fonts);
}

fn choice(face: &fontdb::FaceInfo) -> Option<FontChoice> {
    let path = match &face.source {
        fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => path.clone(),
        _ => return None,
    };
    let name = face.post_script_name.clone();
    if name.is_empty() || name.starts_with('.') { return None; }
    Some(FontChoice { name, path, index: face.index })
}

pub fn system_fonts() -> &'static [FontChoice] {
    static FONTS: OnceLock<Vec<FontChoice>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let mut fonts: Vec<_> = db.faces().filter_map(choice).collect();
        fonts.sort_by_key(|font| font.name.to_lowercase());
        fonts.dedup_by(|a, b| a.name == b.name);
        fonts
    })
}

pub fn import_font(path: &std::path::Path) -> Result<FontChoice, String> {
    let mut db = fontdb::Database::new();
    db.load_font_file(path).map_err(|e| e.to_string())?;
    let mut font = db.faces().find_map(choice).ok_or("Не удалось прочитать шрифт")?;
    let extension = path.extension().and_then(|ext| ext.to_str()).unwrap_or("otf");
    let target = crate::store::dir().join(format!("custom-font.{extension}"));
    std::fs::create_dir_all(crate::store::dir()).map_err(|e| e.to_string())?;
    if font.path != target {
        std::fs::copy(&font.path, &target).map_err(|e| e.to_string())?;
    }
    font.path = target;
    Ok(font)
}

pub fn set_config(ctx: &egui::Context, config: &Config) {
    *CUSTOM.write().unwrap() = config.custom_colors;
    set(ctx, config.theme);
}

pub fn set(ctx: &egui::Context, theme: usize) {
    CURRENT.store(theme.min(CUSTOM_THEME), Ordering::Relaxed);

    let mode = if light() { egui::Theme::Light } else { egui::Theme::Dark };
    ctx.set_theme(mode);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.panel_fill = bg();
        v.window_fill = s2();
        v.extreme_bg_color = s2();
        v.override_text_color = Some(fg());
        v.selection.bg_fill = ink(70);
        v.selection.stroke = Stroke::new(1.0, fg());
        v.text_cursor.stroke = Stroke::new(2.0, fg());
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(8);
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke.color = fg();
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, bd());
        v.window_stroke = Stroke::new(1.0, bd2());
        v.widgets.inactive.weak_bg_fill = s2();
        v.widgets.inactive.bg_fill = s3();
        v.widgets.hovered.weak_bg_fill = s3();
        v.widgets.hovered.bg_fill = s3();
        v.widgets.active.weak_bg_fill = s4();
        v.widgets.active.bg_fill = s4();
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.interaction.selectable_labels = false;
        // No hints that pop up over a resting pointer.
        style.interaction.tooltip_delay = f32::INFINITY;
    });
}
