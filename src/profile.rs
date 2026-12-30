//! The local profile: a name and a photo that never leave this computer.

use crate::{app::App, store};
use eframe::egui;
use std::path::Path;

fn avatar_path() -> std::path::PathBuf {
    store::dir().join("avatar.png")
}

fn color_image(img: image::DynamicImage) -> egui::ColorImage {
    let img = img.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw())
}

/// Centre crop to a square of at most 256 px.
fn square(img: image::DynamicImage) -> image::DynamicImage {
    let side = img.width().min(img.height());
    img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side).thumbnail(256, 256)
}

pub fn load_avatar(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let img = image::open(avatar_path()).ok()?;
    Some(ctx.load_texture("avatar", color_image(img), egui::TextureOptions::LINEAR))
}

pub fn app_icon(ctx: &egui::Context) -> egui::TextureHandle {
    let id = egui::Id::unique("app-icon");
    if let Some(texture) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return texture;
    }
    let img = image::load_from_memory(include_bytes!("../bundle/icon.png")).expect("bundled icon");
    let texture = ctx.load_texture("app-icon", color_image(img.thumbnail(128, 128)), egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    texture
}

fn save_avatar(source: &Path) -> Result<(), String> {
    let img = image::open(source).map_err(|_| "Не удалось открыть картинку (нужен PNG или JPEG)")?;
    std::fs::create_dir_all(store::dir()).map_err(|e| e.to_string())?;
    square(img).save(avatar_path()).map_err(|e| e.to_string())
}

impl App {
    pub fn set_avatar(&mut self, source: &Path) {
        match save_avatar(source) {
            Ok(()) => {
                self.avatar = load_avatar(&self.ctx);
                self.config.avatar_emoji.clear();
            }
            Err(e) => self.notify(crate::toast::Kind::Error, e),
        }
    }

    pub fn remove_avatar(&mut self) {
        let _ = std::fs::remove_file(avatar_path());
        self.avatar = None;
        self.config.avatar_emoji.clear();
        self.config.avatar_color = 0;
    }

    /// The standard file dialog, without extra dependencies.
    pub fn choose_avatar(&mut self) {
        self.task(|| {
            let picked = crate::sys::pick_picture(crate::i18n::tr("Фото профиля"));
            Box::new(move |app| {
                if let Some(path) = picked {
                    app.set_avatar(&path);
                }
            })
        });
    }
}
