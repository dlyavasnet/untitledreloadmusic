//! The start of the app: a green light in the lower right corner draws into
//! the middle and becomes the icon; then the app comes softly through. The app is
//! drawn under it all along, so covers are already loading.

use crate::app::App;
use eframe::egui::{
    self, Color32, Id, Mesh, Order, Painter, Pos2, Rect, Sense, Shape, Stroke, Vec2, vec2,
};

const GREEN: Color32 = Color32::from_rgb(92, 255, 0);
const LEAF: Color32 = Color32::from_rgb(44, 122, 0);
/// Seconds: the least it stays, and the most it waits.
const LEAST: f64 = 2.2;
const MOST: f64 = 9.0;
/// How long the app takes to come through.
const LEAVE: f64 = 0.7;

#[derive(Default)]
pub struct Splash {
    start: Option<f64>,
    leaving: Option<f64>,
}

// The icon, in its own 500×500 picture.
const DIAMONDS: [(f32, f32); 8] =
    [(65., 37.), (250., 92.), (458., 129.), (65., 199.), (311., 178.), (240., 299.), (45., 349.), (131., 454.)];
/// Each claw: where it leaves one valley, its tip, and the next valley.
const CLAWS: [[(f32, f32); 3]; 4] = [
    [(251., 500.), (105., 326.), (342., 491.)],
    [(342., 491.), (153., 276.), (368., 440.)],
    [(368., 440.), (150., 60.), (400., 403.)],
    [(400., 403.), (346., 6.), (500., 280.)],
];
const HEART: (f32, f32) = (445., 475.);

fn part(t: f64, from: f64, length: f64) -> f32 {
    ((t - from) / length).clamp(0.0, 1.0) as f32
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// Runs a little past the end and settles.
fn spring(t: f32) -> f32 {
    let u = t - 1.0;
    1.0 + 2.4 * u * u * u + 1.4 * u * u
}

/// How solid the icon is at a place in its 500×500 picture: it melts into the
/// light before it reaches the right and lower sides, so it has no edges.
fn solid(x: f32, y: f32) -> f32 {
    let side = |v: f32| ((500.0 - v) / 160.0).clamp(0.0, 1.0);
    let a = side(x) * side(y);
    a * (2.0 - a)
}

/// A triangle cut into small ones, so that the melting is even across it.
fn triangle(p: &Painter, corners: [Pos2; 3], shade: impl Fn(Pos2) -> Color32) {
    const N: u32 = 14;
    let [a, b, c] = corners;
    let mut mesh = Mesh::default();
    for i in 0..=N {
        for j in 0..=N - i {
            let v = a + (b - a) * (i as f32 / N as f32) + (c - a) * (j as f32 / N as f32);
            mesh.colored_vertex(v, shade(v));
        }
    }
    // Where row `i` of the grid begins.
    let row = |i: u32| i * (N + 1) - i * i.saturating_sub(1) / 2;
    for i in 0..N {
        for j in 0..N - i {
            mesh.add_triangle(row(i) + j, row(i + 1) + j, row(i) + j + 1);
            if j + 1 < N - i {
                mesh.add_triangle(row(i + 1) + j, row(i + 1) + j + 1, row(i) + j + 1);
            }
        }
    }
    p.add(mesh);
}

/// A round glow that fades to nothing at its rim.
pub(crate) fn glow(p: &Painter, center: Pos2, radius: f32, color: Color32) {
    const STEPS: u32 = 48;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, color);
    for i in 0..STEPS {
        let a = i as f32 / STEPS as f32 * std::f32::consts::TAU;
        mesh.colored_vertex(center + vec2(a.cos(), a.sin()) * radius, Color32::TRANSPARENT);
    }
    for i in 0..STEPS {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % STEPS);
    }
    p.add(mesh);
}

/// The icon at time `t`, filling `tile`; its parts grow from `born` on.
pub(crate) fn icon(p: &Painter, tile: Rect, t: f64, born: f64, alpha: f32) {
    let unit = tile.width() / 500.0;
    let at = |(x, y): (f32, f32)| tile.min + vec2(x, y) * unit;
    for (i, &(x, y)) in DIAMONDS.iter().enumerate() {
        let shown = part(t, born + 0.2 + 0.04 * i as f64, 0.35);
        if shown == 0.0 {
            continue;
        }
        // They settle into place and keep drifting.
        let drift = ((t * 1.6 + i as f64 * 1.7).sin() * 2.5) as f32;
        let size = spring(shown);
        let center = (x, y + drift - 14.0 * (1.0 - ease(shown)));
        let points = [(-6.0, -16.0), (10.0, 3.0), (4.0, 16.0), (-10.0, -2.0)]
            .map(|(dx, dy)| at((center.0 + dx * size, center.1 + dy * size)));
        p.add(Shape::convex_polygon(points.to_vec(), LEAF.gamma_multiply(alpha), Stroke::NONE));
    }

    let heart = at(HEART);
    let mass = ease(part(t, born, 0.35));
    if mass == 0.0 {
        return;
    }
    let grown = |v: (f32, f32), k: f32| heart + (at(v) - heart) * k;
    let shade = move |v: Pos2| {
        let own = (v - tile.min) / unit;
        GREEN.gamma_multiply(alpha * solid(own.x, own.y))
    };
    // A fine line along each side keeps the claws smooth.
    let edge = |a: Pos2, b: Pos2| {
        let steps: Vec<Pos2> = (0..=14).map(|i| a + (b - a) * (i as f32 / 14.0)).collect();
        for pair in steps.windows(2) {
            p.line_segment([pair[0], pair[1]], Stroke::new(1.0, shade(pair[0] + (pair[1] - pair[0]) * 0.5)));
        }
    };
    for (i, [left, tip, right]) in CLAWS.iter().enumerate() {
        // One claw after another tears out of the light.
        let k = spring(part(t, born + 0.08 + 0.07 * i as f64, 0.4));
        let (l, r) = (grown(*left, mass), grown(*right, mass));
        let point = grown(*tip, mass.min(0.55) + (k - 0.55).max(0.0));
        triangle(p, [heart, l, point], shade);
        triangle(p, [heart, point, r], shade);
        edge(l, point);
        edge(point, r);
    }
    // The foot of the claws.
    for pair in [(500.0, 280.0), (500.0, 500.0), (251.0, 500.0)].windows(2) {
        triangle(p, [heart, grown(pair[0], mass), grown(pair[1], mass)], shade);
    }
}

impl App {
    /// Draws the start screen over everything; false once it is gone.
    pub(crate) fn splash_screen(&mut self, ctx: &egui::Context) -> bool {
        let Some(splash) = &mut self.splash else { return false };
        let now = ctx.input(|i| i.time);
        let t = now - *splash.start.get_or_insert(now);
        let skip = t > 0.5 && ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if splash.leaving.is_none() && (skip || t >= MOST || (t >= LEAST && self.player.playback_ready())) {
            splash.leaving = Some(now);
        }
        let leave = splash.leaving.map_or(0.0, |since| part(now, since, LEAVE));
        if leave >= 1.0 {
            self.splash = None;
            ctx.request_repaint();
            return false;
        }
        ctx.request_repaint();

        let screen = ctx.content_rect();
        egui::Area::new(Id::unique("splash")).order(Order::Foreground).fixed_pos(screen.min).fade_in(false).show(ctx, |ui| {
            // Nothing under the screen can be clicked.
            ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            ui.set_clip_rect(screen);
            // The whole screen thins out and the app shows through.
            let mut painter = ui.painter().clone();
            painter.multiply_opacity(1.0 - leave * leave * (3.0 - 2.0 * leave));
            let p = &painter;
            p.rect_filled(screen, 0.0, Color32::BLACK);

            let center = screen.center();
            // The light: up in the corner, then on its way to the middle.
            let lit = ease(part(t, 0.05, 0.6));
            let way = part(t, 0.6, 0.85);
            let way = way * way * (3.0 - 2.0 * way);
            let corner = screen.right_bottom();
            let at = corner + (center - corner) * way;
            let spread = screen.width() * 0.75;
            let radius = spread + (130.0 - spread) * way;
            let breathe = 1.0 + 0.04 * (t * 2.4).sin() as f32 * way;
            glow(p, at, radius * breathe, GREEN.gamma_multiply((0.24 - 0.09 * way) * lit));
            // Its bright core tightens as it travels, and the icon takes its place.
            let born = part(t, 1.15, 0.45);
            let core = 260.0 + (42.0 - 260.0) * way;
            glow(p, at, core, GREEN.gamma_multiply(0.55 * lit * (1.0 - ease(born))));

            if born > 0.0 {
                let side = 76.0 * (0.55 + 0.45 * spring(born));
                icon(p, Rect::from_center_size(center, Vec2::splat(side)), t, 1.15, ease(born));
            }
        });
        true
    }
}
