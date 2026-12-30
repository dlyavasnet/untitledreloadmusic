//! Cover art, downloaded in the background.

use crate::http;
use eframe::egui;
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

pub struct ArtCache {
    textures: HashMap<String, Option<egui::TextureHandle>>,
    tints: HashMap<String, egui::Color32>,
    failed: HashSet<String>,
    jobs: Sender<String>,
    priority: Sender<String>,
    done: Receiver<(String, Option<egui::ColorImage>)>,
}

impl ArtCache {
    pub fn new(ctx: egui::Context) -> Self {
        let (jobs, job_rx) = channel::<String>();
        let (priority, urgent_rx) = channel::<String>();
        let (done_tx, done) = channel();
        let job_rx = std::sync::Arc::new(std::sync::Mutex::new(job_rx));
        let urgent_rx = std::sync::Arc::new(std::sync::Mutex::new(urgent_rx));
        // Keep a worker free for the current cover even while a long list is loading.
        for worker in 0..5 {
            let job_rx = if worker == 0 { urgent_rx.clone() } else { job_rx.clone() };
            let (done_tx, ctx) = (done_tx.clone(), ctx.clone());
            thread::spawn(move || {
                loop {
                    let job = job_rx.lock().unwrap().recv();
                    let Ok(url) = job else { break };
                    let image = fetch(&url);
                    if done_tx.send((url, image)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }
        ArtCache { textures: HashMap::new(), tints: HashMap::new(), failed: HashSet::new(), jobs, priority, done }
    }

    pub fn prepare(&mut self, url: &str) {
        if !self.textures.contains_key(url) {
            self.textures.insert(url.to_owned(), None);
            let _ = self.priority.send(url.to_owned());
        }
    }

    /// A heavily blurred copy of the cover, for backgrounds.
    pub fn blurred(&mut self, ctx: &egui::Context, url: &str) -> Option<egui::TextureHandle> {
        self.get(ctx, &format!("{BLUR}{url}"))
    }

    /// The average colour of the cover, once its blurred copy has loaded.
    pub fn tint(&mut self, ctx: &egui::Context, url: &str) -> Option<egui::Color32> {
        let _ = self.blurred(ctx, url)?;
        self.tints.get(url).copied()
    }

    pub fn get(&mut self, ctx: &egui::Context, url: &str) -> Option<egui::TextureHandle> {
        while let Ok((url, image)) = self.done.try_recv() {
            if image.is_none() {
                self.failed.insert(url.clone());
            }
            if let (Some(source), Some(i)) = (url.strip_prefix(BLUR), &image) {
                let sum = i.pixels().iter().fold([0u32; 3], |s, p| [s[0] + p.r() as u32, s[1] + p.g() as u32, s[2] + p.b() as u32]);
                let n = i.pixels().len().max(1) as u32;
                let tint = egui::Color32::from_rgb((sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8);
                self.tints.insert(source.to_string(), tint);
            }
            let texture = image.map(|i| ctx.load_texture(&url, i, egui::TextureOptions::LINEAR));
            self.textures.insert(url, texture);
        }
        if !self.textures.contains_key(url) {
            self.textures.insert(url.to_string(), None);
            let _ = self.jobs.send(url.to_string());
        }
        self.textures[url].clone()
    }

    pub fn is_failed(&self, url: &str) -> bool {
        self.failed.contains(url)
    }
}

const BLUR: &str = "blur ";

fn spotify_cover(url: &str) -> Option<String> {
    let id = url.strip_prefix("https://i.scdn.co/image/")?;
    if id.len() != 40 || !id.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    if !matches!(&id[..16], "ab67616d00004851" | "ab67616d00001e02") { return None; }
    Some(format!("https://i.scdn.co/image/ab67616d0000b273{}", &id[16..]))
}

fn fetch(url: &str) -> Option<egui::ColorImage> {
    let blur = url.starts_with(BLUR);
    let url = url.strip_prefix(BLUR).unwrap_or(url);
    let large = spotify_cover(url);
    let bytes = large.as_deref().and_then(cover_bytes).or_else(|| cover_bytes(url))?;
    let img = image::load_from_memory(&bytes).ok()?;
    // Square centre crop, since video thumbnails are wide.
    let side = img.width().min(img.height());
    let img = img
        .crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side)
        .thumbnail(480, 480);
    let img = if blur { img.thumbnail(64, 64).blur(5.0) } else { img };
    let img = img.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
}

fn cover_bytes(url: &str) -> Option<Vec<u8>> {
    let file = crate::store::dir().join("cache/art").join(format!("{:x}", md5::compute(url)));
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(_) => {
            let mut res = http::agent().get(url).call().ok()?;
            if !res.status().is_success() {
                return None;
            }
            let bytes = res.body_mut().read_to_vec().ok()?;
            let _ = file.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(&file, &bytes);
            bytes
        }
    };
    Some(bytes)
}
