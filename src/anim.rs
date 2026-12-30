//! Small movements. Nothing here fades a whole page: a page that blinks on
//! every click reads as a reload.

use eframe::egui::{Context, Id};

/// How long a carousel takes to travel after an arrow.
const GLIDE: f64 = 0.45;

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// 0…1, following `on` softly. The first call answers with `on` at once.
pub fn follow(ctx: &Context, id: Id, on: bool, seconds: f32) -> f32 {
    ctx.animate_bool_with_time(id, on, seconds)
}

/// 0…1 for the card at `index` of a shelf: each arrives a little after the one
/// before it, and only the first time that shelf is seen.
pub fn arrive(ctx: &Context, shelf: &str, index: usize) -> f32 {
    let id = Id::unique(("arrive", shelf));
    let now = ctx.input(|i| i.time);
    let since = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || now));
    let t = ((now - since - index.min(8) as f64 * 0.045) / 0.42) as f32;
    if t < 1.0 {
        ctx.request_repaint();
    }
    ease(t)
}

/// A carousel on its way from one offset to another.
#[derive(Clone, Copy)]
pub struct Glide {
    pub from: f32,
    pub to: f32,
    pub since: f64,
}

impl Glide {
    /// Where it is now, and whether it has arrived.
    pub fn at(&self, now: f64) -> (f32, bool) {
        let t = ((now - self.since) / GLIDE) as f32;
        (self.from + (self.to - self.from) * ease(t), t >= 1.0)
    }
}
