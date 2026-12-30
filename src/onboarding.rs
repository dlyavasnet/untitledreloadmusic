use crate::{
    app::{self, App},
    emoji,
    model::Source,
    sources, theme,
};
use crate::i18n::{Lang, tr};
use eframe::egui::{
    self, Align2, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, ViewportCommand, pos2,
    vec2,
};
use std::time::Duration;

/// The first window is the welcome card with its clear margin around it.
pub const INTRO_SIZE: [f32; 2] = [600.0, 440.0];
pub const CARD_MIN: [f32; 2] = [240.0, 200.0];

/// Clear space around the card; the pulse and the glow of the last step live in it.
const MARGIN: f32 = 20.0;
/// How long the window takes to open into the player.
const OPENING: f64 = 0.85;
/// The first start: the screen darkens, then the card pops out of the glow.
const INTRO_DELAY: f64 = 0.55;
const DIM_HOLD: f64 = 1.7;
const DIM_FADE: f64 = 0.8;

// The setup keeps to black, white and the services' own colours.
const CARD: Color32 = Color32::from_rgb(0x0a, 0x0a, 0x0a);
const ROW: Color32 = Color32::from_rgb(0x15, 0x15, 0x15);
const WHITE: Color32 = Color32::WHITE;
const DIM: Color32 = Color32::from_rgb(0x8e, 0x8e, 0x8e);
const LINE: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x2b);
const BLACK: Color32 = Color32::from_rgb(0x0a, 0x0a, 0x0a);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Welcome,
    Services,
    Profile,
    Ready,
}

impl Step {
    fn next(self) -> Option<Self> {
        match self {
            Self::Welcome => Some(Self::Services),
            Self::Services => Some(Self::Profile),
            Self::Profile => Some(Self::Ready),
            Self::Ready => None,
        }
    }

    fn previous(self) -> Option<Self> {
        match self {
            Self::Welcome => None,
            Self::Services => Some(Self::Welcome),
            Self::Profile => Some(Self::Services),
            Self::Ready => Some(Self::Profile),
        }
    }

    fn action(self) -> &'static str {
        match self {
            Self::Welcome | Self::Services | Self::Profile => tr("Продолжить"),
            Self::Ready => tr("Начать"),
        }
    }

    /// The card of this step; it grows a little with the first ones.
    fn card(self) -> Vec2 {
        match self {
            Self::Welcome => vec2(560.0, 400.0),
            Self::Services => vec2(660.0, 528.0),
            Self::Profile => vec2(560.0, 560.0),
            Self::Ready => vec2(560.0, 400.0),
        }
    }

    /// The window: the card and its margin.
    fn window(self) -> Vec2 {
        self.card() + Vec2::splat(MARGIN * 2.0)
    }
}

struct WindowMotion {
    from: Vec2,
    to: Vec2,
    center: Option<Pos2>,
    started: f64,
    duration: f64,
    smooth: bool,
}

impl WindowMotion {
    fn new(ctx: &egui::Context, target: Vec2, now: f64, duration: f64, smooth: bool) -> Self {
        let fallback = ctx.content_rect().size();
        let (from, center, monitor) = ctx.input(|i| {
            let viewport = i.viewport();
            (
                viewport.inner_rect.map_or(fallback, |rect| rect.size()),
                viewport.outer_rect.map(|rect| rect.center()),
                viewport.monitor_size,
            )
        });
        let mut to = target;
        if let Some(size) = monitor {
            to = to.min(size - vec2(32.0, 64.0));
        }
        to = to.max(Vec2::from(CARD_MIN));
        Self { from, to, center, started: now, duration, smooth }
    }

    fn tick(&self, ctx: &egui::Context, now: f64) -> bool {
        let progress = ((now - self.started) / self.duration).clamp(0.0, 1.0) as f32;
        let eased = if self.smooth { ease_in_out(progress) } else { ease(progress) };
        let size = self.from + (self.to - self.from) * eased;
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        if let Some(center) = self.center {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(center - size / 2.0));
        }
        if progress < 1.0 {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        progress >= 1.0
    }
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// Overshoots a little before it lands.
fn back_out(t: f32) -> f32 {
    let (c1, c3) = (1.70158_f32, 2.70158_f32);
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}

/// 0…1 for something that arrives `delay` seconds after the step began.
fn rise(since: f64, delay: f64) -> f32 {
    ease(((since - delay) / 0.5).clamp(0.0, 1.0) as f32)
}

pub struct Onboarding {
    step: Step,
    entered: Option<f64>,
    step_entered: f64,
    finishing: Option<f64>,
    first_window: bool,
    motion: Option<WindowMotion>,
    /// The size the window had before the setup, and gets back after it.
    restore: Vec2,
    /// What is being typed into the box for an emoji of one's own.
    emoji_box: String,
    /// The window covers the whole screen while it darkens.
    fullscreen: bool,
    /// The dimming is leaving and the window is about to shrink to the card.
    shrinking: bool,
    fade_from: Option<f64>,
    center: Pos2,
}

impl Onboarding {
    pub fn new(first_window: bool) -> Self {
        Self {
            step: Step::Welcome,
            entered: None,
            step_entered: 0.0,
            finishing: None,
            first_window,
            motion: None,
            restore: Vec2::from(app::SIZE),
            emoji_box: String::new(),
            fullscreen: false,
            shrinking: false,
            fade_from: None,
            center: Pos2::ZERO,
        }
    }

    fn navigate(&mut self, ctx: &egui::Context, step: Step, now: f64) {
        self.step = step;
        self.step_entered = now;
        self.motion = Some(WindowMotion::new(ctx, step.window(), now, 0.5, false));
    }
}

impl App {
    pub fn open_onboarding(&mut self) {
        self.settings_open = false;
        self.splash = None;
        self.onboarding = Some(Onboarding::new(false));
        self.ctx.set_zoom_factor(1.0);
        self.ctx.request_repaint();
    }

    /// Leaving the streaming services out: only those that are not signed in go
    /// away, so YouTube always remains.
    fn skip_services(&mut self) {
        for source in Source::ALL {
            if source != Source::YouTube && !sources::signed_in(source, &self.config) {
                self.set_enabled(source, false);
            }
        }
    }

    pub fn onboarding_screen(&mut self, ui: &mut Ui) {
        let Some(mut flow) = self.onboarding.take() else { return };
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        if flow.entered.is_none() {
            flow.entered = Some(now);
            flow.step_entered = now;
            crate::views::card_window(&ctx, true);
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(Vec2::from(CARD_MIN)));
            if !flow.first_window {
                flow.restore = ctx.input(|i| i.viewport().inner_rect.map_or(flow.restore, |rect| rect.size()));
                flow.motion = Some(WindowMotion::new(&ctx, flow.step.window(), now, 0.5, false));
            } else if let Some(monitor) = ctx.input(|i| i.viewport().monitor_size) {
                // Windows takes a window of exactly the screen's size for a full-screen game and paints it black.
                let monitor = if cfg!(windows) { monitor - vec2(0.0, 1.0) } else { monitor };
                flow.fullscreen = true;
                flow.center = pos2(monitor.x / 2.0, monitor.y / 2.0);
                flow.step_entered = now + INTRO_DELAY;
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(monitor));
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::ZERO));
            }
        }
        if flow.motion.as_ref().is_some_and(|motion| motion.tick(&ctx, now)) {
            flow.motion = None;
        }
        crate::views::card_shadow();
        if flow.finishing.is_some_and(|start| now - start >= OPENING) && flow.motion.is_none() {
            crate::views::card_window(&ctx, false);
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(Vec2::from(app::MIN_SIZE)));
            ctx.set_zoom_factor(self.config.scale.clamp(crate::settings::SCALES.0, crate::settings::SCALES.1));
            if flow.first_window && !self.player.playback_ready() {
                self.splash = Some(Default::default());
            }
            ctx.request_repaint();
            return;
        }

        let screen = ctx.content_rect();
        let since_entered = now - flow.entered.unwrap();
        let since_step = now - flow.step_entered;
        let opening = flow.finishing.map_or(0.0, |start| ease_in_out(((now - start) / OPENING).clamp(0.0, 1.0) as f32));

        // The darkening leaves by itself, then the window shrinks to the card.
        if flow.fullscreen && flow.fade_from.is_none() && since_entered >= DIM_HOLD {
            flow.fade_from = Some(now);
        }
        let fade = flow.fade_from.map_or(0.0, |start| ease(((now - start) / DIM_FADE).clamp(0.0, 1.0) as f32));
        if flow.fullscreen && flow.fade_from.is_some_and(|start| now - start >= DIM_FADE) {
            let size = flow.step.window();
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(flow.center - size / 2.0));
            flow.fullscreen = false;
            flow.shrinking = true;
        }
        if flow.shrinking && (screen.size() - flow.step.window()).abs().max_elem() < 3.0 {
            flow.shrinking = false;
        }
        let fixed = flow.fullscreen || flow.shrinking;
        let dim = if fixed { ease((since_entered / 0.9).clamp(0.0, 1.0) as f32) * (1.0 - fade) } else { 0.0 };

        let lead = if flow.first_window { INTRO_DELAY } else { 0.0 };
        let raw = ((since_entered - lead) / 0.85).clamp(0.0, 1.0) as f32;
        let intro = ease(raw);
        // The content leaves at the start of the opening.
        let content = intro * (1.0 - flow.finishing.map_or(0.0, |start| ease(((now - start) / 0.25).clamp(0.0, 1.0) as f32)));

        // The last step breathes; the window opens by letting go of its margin.
        let breathing = flow.step == Step::Ready && flow.finishing.is_none();
        let beat = ((now * std::f64::consts::TAU / 1.6).sin() * 0.5 + 0.5) as f32;
        let base = if fixed {
            Rect::from_center_size(screen.center(), flow.step.card())
        } else {
            screen.shrink(MARGIN * (1.0 - opening))
        };
        // The card jumps out a little too far, then settles.
        let pop = if flow.first_window { 0.5 + 0.5 * back_out(raw) } else { 0.93 + 0.07 * intro };
        let grow = (if breathing { 1.0 + 0.026 * beat } else { 1.0 }) * pop;
        let card = Rect::from_center_size(base.center(), base.size() * grow);
        let radius = 26.0 * (1.0 - opening) + 10.0 * opening;

        let drag = ui.interact(
            Rect::from_min_size(card.min, vec2(card.width(), 40.0)),
            ui.scope_id().with("onboarding-drag"),
            Sense::click_and_drag(),
        );
        crate::views::drag_window(&ctx, &drag);

        if dim > 0.0 {
            let painter = ui.painter();
            painter.rect_filled(screen, 0.0, Color32::from_black_alpha((dim * 150.0) as u8));
            haze(painter, screen, since_entered, dim);
            particles(&painter.with_clip_rect(screen), screen, now, 90, dim);
        }
        let mut skip = false;
        let mut next = false;
        let mut back = false;
        let mut language = None;
        let name_ready = !self.config.name.trim().is_empty();
        let mut enter = false;
        ui.scope(|ui| {
            if flow.first_window {
                ui.multiply_opacity(intro);
            }
            // A ring leaves the window with every beat.
            if breathing {
                let phase = ((now / 1.6) % 1.0) as f32;
                for lag in [0.0, 0.5] {
                    let p = (phase + lag) % 1.0;
                    let k = ease(p) * (MARGIN - 4.0);
                    ui.painter().rect_stroke(
                        card.expand(k),
                        radius + k,
                        Stroke::new(1.5, Color32::from_white_alpha(((1.0 - p) * 70.0) as u8)),
                        StrokeKind::Outside,
                    );
                }
            }
            ui.painter().rect(card, radius, CARD, Stroke::new(1.0, LINE), StrokeKind::Inside);
            let strength = match flow.step {
                Step::Ready => 2.2,
                Step::Welcome => 1.5,
                _ => 0.9,
            } * (0.5 + 0.5 * intro)
                + 2.5 * (opening * std::f32::consts::PI).sin();
            aurora(ui, card, now, strength);
            particles(&ui.painter().with_clip_rect(card.shrink(10.0)), card, now, 34, 0.8);

            ui.scope_builder(egui::UiBuilder::new().max_rect(card), |ui| {
                ui.set_clip_rect(card);
                ui.multiply_opacity(content);
                match flow.step {
                    Step::Welcome => language = welcome(ui, card, since_step),
                    Step::Services => self.onboarding_services(ui, card, since_step),
                    Step::Profile => enter = self.onboarding_profile(ui, card, since_step, &mut flow.emoji_box),
                    Step::Ready => ready(ui, card, since_step, &self.config.name, beat),
                }
                let y = card.bottom() - 42.0;
                let buttons = rise(since_step, if flow.first_window && flow.step == Step::Welcome && since_entered < 4.0 { 1.1 } else { 0.45 });
                ui.scope(|ui| {
                    ui.multiply_opacity(buttons);
                    let y = y + (1.0 - buttons) * 10.0;
                    match flow.step {
                        Step::Welcome => {
                            next = pill(ui, Rect::from_center_size(pos2(card.center().x, y), vec2(170.0, 40.0)), flow.step.action(), true, true) && !fixed;
                        }
                        Step::Ready => {
                            next = pill(ui, Rect::from_center_size(pos2(card.center().x, y - 6.0), vec2(200.0, 48.0)), flow.step.action(), true, true);
                        }
                        _ => {
                            back = pill(ui, Rect::from_center_size(pos2(card.left() + 28.0 + 48.0, y), vec2(96.0, 38.0)), tr("Назад"), false, true);
                            let ok = flow.step != Step::Profile || name_ready;
                            next = pill(ui, Rect::from_center_size(pos2(card.right() - 28.0 - 80.0, y), vec2(160.0, 38.0)), flow.step.action(), true, ok);
                        }
                    }
                    // Only with the streaming services: leave them out and keep YouTube.
                    if flow.step == Step::Services {
                        let link = Rect::from_center_size(pos2(card.center().x, y), vec2(150.0, 28.0));
                        let res = ui.interact(link, ui.scope_id().with("onboarding-skip"), Sense::click());
                        ui.painter().text(
                            link.center(),
                            Align2::CENTER_CENTER,
                            tr("Пропустить"),
                            theme::bold(11.0),
                            if res.hovered() { WHITE } else { DIM },
                        );
                        skip = res.clicked();
                    }
                });
            });
        });

        if let Some(lang) = language {
            self.set_language(lang);
        }
        if flow.finishing.is_none() {
            let advance = next || enter && name_ready;
            if skip {
                self.skip_services();
                flow.navigate(&ctx, Step::Profile, now);
            } else if advance && flow.step.next().is_none() {
                self.config.name = self.config.name.trim().to_string();
                flow.finishing = Some(now);
                self.config.onboarding_complete = true;
                self.save_config();
                let size = if flow.first_window { Vec2::from(app::SIZE) } else { flow.restore };
                flow.motion = Some(WindowMotion::new(&ctx, size, now, OPENING, true));
            } else if advance {
                if let Some(step) = flow.step.next() {
                    flow.navigate(&ctx, step, now);
                }
            } else if back {
                if let Some(step) = flow.step.previous() {
                    flow.navigate(&ctx, step, now);
                }
            }
        }
        // The glow never stops moving.
        ctx.request_repaint_after(Duration::from_millis(16));
        self.onboarding = Some(flow);
    }

    fn onboarding_services(&mut self, ui: &mut Ui, card: Rect, since: f64) {
        let head = rise(since, 0.0);
        title(ui, card, tr("Подключи музыку"), tr("Войди куда хочешь — или пропусти, останется YouTube"), head);
        let (left, right) = (card.left() + 28.0, card.right() - 28.0);
        let mut top = card.top() + 100.0;
        for (index, source) in Source::ALL.into_iter().enumerate() {
            let shown = rise(since, 0.12 + index as f64 * 0.08);
            let row = Rect::from_min_max(pos2(left, top), pos2(right, top + 54.0)).translate(vec2(0.0, (1.0 - shown) * 16.0));
            own_buttons(ui, source, |ui| {
                ui.multiply_opacity(shown);
                self.onboarding_service(ui, row, source);
            });
            top += 62.0;
        }
        let y = top + 32.0;
        if cfg!(target_os = "macos") {
            let mut active = self.config.zapret;
            let checkbox = egui::Checkbox::new(&mut active, egui::RichText::new(tr("Zapret внутри плеера")).color(WHITE).size(12.0));
            let bounds = Rect::from_center_size(pos2(left + 125.0, y), vec2(250.0, 36.0));
            if ui.add_enabled_ui(self.signing_in.is_empty(), |ui| ui.put(bounds, checkbox)).inner.changed() {
                self.set_zapret(active);
            }
        }
        if pill(ui, Rect::from_center_size(pos2(right - 66.0, y), vec2(132.0, 32.0)), tr("Настройки"), false, true) {
            self.settings_open = true;
        }
    }

    fn onboarding_service(&mut self, ui: &mut Ui, row: Rect, source: Source) {
        let signed = sources::signed_in(source, &self.config);
        let signing = self.signing_in.contains(&source);
        ui.painter().rect(row, 14.0, ROW, Stroke::new(1.0, LINE), StrokeKind::Inside);
        crate::brand::mark(ui.painter(), pos2(row.left() + 29.0, row.center().y), source, 28.0, false);
        let note = match source {
            Source::Yandex => tr("Плейлисты и Моя волна"),
            Source::Spotify if self.config.spotify_browser => tr("Скрытый браузер"),
            Source::Spotify => if cfg!(windows) { "WebView2" } else { "WebKit" },
            Source::SoundCloud => tr("Лайки и плейлисты"),
            Source::YouTube => tr("Вход не нужен"),
        };
        let text_x = row.left() + 58.0;
        ui.painter().text(pos2(text_x, row.center().y - 8.0), Align2::LEFT_CENTER, tr(source.name()), theme::bold(12.0), WHITE);
        ui.painter().text(pos2(text_x, row.center().y + 9.0), Align2::LEFT_CENTER, note, theme::bold(9.0), DIM);

        // After the row itself, or its background covers them.
        if source == Source::Spotify {
            let center = row.center().y;
            let free = Rect::from_center_size(pos2(row.right() - 274.0, center), vec2(80.0, 30.0));
            let premium = Rect::from_center_size(pos2(row.right() - 183.0, center), vec2(92.0, 30.0));
            let enabled = !self.signing_in.contains(&Source::Spotify);
            if pill(ui, free, "Free", self.config.spotify_browser, enabled) {
                self.set_spotify_browser(true);
            }
            if pill(ui, premium, "Premium", !self.config.spotify_browser, enabled) {
                self.set_spotify_browser(false);
            }
        }
        let action = Rect::from_center_size(pos2(row.right() - 76.0, row.center().y), vec2(126.0, 32.0));
        if signing {
            status(ui, action, tr("Подключаем…"), DIM);
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        } else if signed || source == Source::YouTube {
            status(ui, action, if source == Source::YouTube { tr("Готов") } else { tr("Подключён") }, WHITE);
        } else if pill(ui, action, tr("Подключить"), false, true) {
            self.sign_in(source);
        }
    }

    /// The name, and a picture, an emoji or a colour to go with it. True on Enter.
    fn onboarding_profile(&mut self, ui: &mut Ui, card: Rect, since: f64, own: &mut String) -> bool {
        let head = rise(since, 0.0);
        title(ui, card, tr("Как тебя зовут?"), tr("Имя нужно, остальное — как захочешь"), head);
        let mut enter = false;
        let cx = card.center().x;

        let pop = rise(since, 0.1);
        let preview = pos2(cx, card.top() + 134.0);
        ui.scope(|ui| {
            ui.multiply_opacity(pop);
            // A ring around the picture shows it is a choice.
            ui.painter().circle_stroke(preview, 42.0 * (0.8 + 0.2 * pop), Stroke::new(1.0, LINE));
            self.avatar_circle(ui, preview, 36.0 * (0.7 + 0.3 * pop));
        });

        let shown = rise(since, 0.18);
        let field = Rect::from_center_size(pos2(cx, card.top() + 218.0 + (1.0 - shown) * 12.0), vec2(320.0, 42.0));
        ui.scope(|ui| {
            ui.multiply_opacity(shown);
            let id = ui.id().with("onboarding-name");
            let focused = ui.memory(|m| m.has_focus(id));
            ui.painter().rect(field, 13.0, ROW, Stroke::new(1.0, if focused { WHITE } else { LINE }), StrokeKind::Inside);
            let edit = egui::TextEdit::singleline(&mut self.config.name)
                .id(id)
                .hint_text(egui::RichText::new(tr("Твоё имя")).font(theme::bold(13.0)).color(DIM))
                .font(theme::bold(13.0))
                .text_color(WHITE)
                .horizontal_align(egui::Align::Center)
                .char_limit(28)
                .frame(egui::Frame::NONE);
            let res = ui.put(field.shrink2(vec2(14.0, 6.0)), edit);
            if since < 0.6 {
                res.request_focus();
            }
            enter = res.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        });

        // Colours behind the picture.
        let shown = rise(since, 0.26);
        ui.scope(|ui| {
            ui.multiply_opacity(shown);
            let y = card.top() + 282.0 + (1.0 - shown) * 12.0;
            let step = 30.0;
            let start = cx - step * (emoji::PALETTE.len() as f32 - 1.0) / 2.0;
            for index in 0..emoji::PALETTE.len() {
                let at = pos2(start + index as f32 * step, y);
                let id = ui.id().with(("swatch", index));
                let res = ui.interact(Rect::from_center_size(at, Vec2::splat(26.0)), id, Sense::click());
                let hot = crate::anim::follow(ui.ctx(), id.with("h"), res.hovered(), 0.12);
                let chosen = self.config.avatar_color == index + 1;
                let colour = emoji::swatch(index + 1).unwrap_or(WHITE);
                ui.painter().circle_filled(at, 10.0 + 1.5 * hot, colour);
                if chosen {
                    ui.painter().circle_stroke(at, 14.5, Stroke::new(1.5, WHITE));
                }
                if res.clicked() {
                    self.config.avatar_color = if chosen { 0 } else { index + 1 };
                }
            }
        });

        // Emoji in place of a photo.
        let shown = rise(since, 0.34);
        ui.scope(|ui| {
            ui.multiply_opacity(shown);
            let y = card.top() + 330.0 + (1.0 - shown) * 12.0;
            let step = 36.0;
            let start = cx - step * (emoji::PRESETS.len() as f32 - 1.0) / 2.0;
            for (index, preset) in emoji::PRESETS.iter().enumerate() {
                let at = pos2(start + index as f32 * step, y);
                let id = ui.id().with(("emoji", index));
                let res = ui.interact(Rect::from_center_size(at, Vec2::splat(34.0)), id, Sense::click());
                let hot = crate::anim::follow(ui.ctx(), id.with("h"), res.hovered(), 0.12);
                let chosen = self.config.avatar_emoji == *preset;
                if chosen || hot > 0.01 {
                    ui.painter().circle_filled(at, 16.0, ROW.lerp_to_gamma(Color32::from_gray(0x2a), hot.max(if chosen { 1.0 } else { 0.0 })));
                }
                if chosen {
                    ui.painter().circle_stroke(at, 16.0, Stroke::new(1.5, WHITE));
                }
                if let Some(texture) = emoji::texture(ui.ctx(), preset) {
                    let side = 22.0 + 4.0 * hot;
                    ui.painter().image(
                        texture.id(),
                        Rect::from_center_size(at, Vec2::splat(side)),
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        WHITE,
                    );
                }
                if res.clicked() {
                    self.config.avatar_emoji = if chosen { String::new() } else { (*preset).to_string() };
                }
            }

            // Any other emoji: type or paste it.
            let box_rect = Rect::from_center_size(pos2(cx, y + 46.0), vec2(220.0, 32.0));
            ui.painter().rect(box_rect, 11.0, ROW, Stroke::new(1.0, LINE), StrokeKind::Inside);
            let edit = egui::TextEdit::singleline(own)
                .hint_text(egui::RichText::new(tr("свой эмодзи — вставь сюда")).font(theme::bold(10.0)).color(DIM))
                .font(theme::bold(12.0))
                .text_color(WHITE)
                .horizontal_align(egui::Align::Center)
                .frame(egui::Frame::NONE);
            if ui.put(box_rect.shrink2(vec2(10.0, 4.0)), edit).changed() {
                let first = emoji::first_emoji(own);
                if !first.is_empty() {
                    self.config.avatar_emoji = first;
                }
                own.clear();
            }
        });

        // A photo, or nothing at all.
        let shown = rise(since, 0.42);
        ui.scope(|ui| {
            ui.multiply_opacity(shown);
            let y = card.top() + 432.0 + (1.0 - shown) * 12.0;
            if pill(ui, Rect::from_center_size(pos2(cx - 82.0, y), vec2(150.0, 32.0)), tr("Выбрать фото"), false, true) {
                self.choose_avatar();
            }
            if pill(ui, Rect::from_center_size(pos2(cx + 82.0, y), vec2(150.0, 32.0)), tr("Без картинки"), false, true) {
                self.remove_avatar();
            }
        });
        enter
    }
}

/// Green light that rises from the lower right corner of the screen towards the middle.
fn haze(painter: &egui::Painter, screen: Rect, time: f64, level: f32) {
    let travel = ease(((time - 0.1) / 1.4).clamp(0.0, 1.0) as f32);
    let from = screen.right_bottom();
    let to = screen.center();
    let at = from + (to - from) * travel;
    let alpha = |a: f32| (a * level).clamp(0.0, 255.0) as u8;
    crate::splash::glow(painter, at, screen.height() * (0.4 + 0.5 * travel), Color32::from_rgba_unmultiplied(110, 211, 76, alpha(125.0)));
    crate::splash::glow(painter, to, screen.height() * 0.6 * travel, Color32::from_rgba_unmultiplied(40, 200, 140, alpha(60.0)));
    // A flash as the card appears.
    let flash = 1.0 - ((time - INTRO_DELAY - 0.25) / 0.6).abs().min(1.0) as f64;
    if flash > 0.0 {
        crate::splash::glow(painter, to, 380.0, Color32::from_rgba_unmultiplied(170, 255, 140, alpha(95.0 * flash as f32)));
    }
}

/// Tiny specks that drift upward and twinkle.
fn particles(painter: &egui::Painter, area: Rect, time: f64, count: u32, level: f32) {
    let t = time as f32;
    for i in 0..count {
        let hash = |k: u32| {
            let mut x = i.wrapping_mul(2654435761).wrapping_add(k.wrapping_mul(40503));
            x ^= x >> 15;
            x = x.wrapping_mul(2246822519);
            x ^= x >> 13;
            (x & 0xffff) as f32 / 65535.0
        };
        let y = 1.0 - (hash(2) + t * (0.012 + 0.03 * hash(1))) % 1.0;
        let x = hash(3) + (t * 0.3 + hash(4) * 6.28).sin() * 0.012;
        let twinkle = 0.5 + 0.5 * (t * (0.8 + hash(6) * 1.5) + hash(7) * 6.28).sin();
        let edge = (y.min(1.0 - y) * 8.0).min(1.0);
        let size = 0.7 + 1.5 * hash(5) * hash(5);
        let colour = if hash(8) < 0.55 { (120, 230, 90) } else { (255, 255, 255) };
        let alpha = (150.0 * twinkle * level * edge).clamp(0.0, 255.0) as u8;
        painter.circle_filled(
            pos2(area.left() + x * area.width(), area.top() + y * area.height()),
            size,
            Color32::from_rgba_unmultiplied(colour.0, colour.1, colour.2, alpha),
        );
    }
}

/// Soft colour that drifts behind everything, in the corners of the card.
fn aurora(ui: &Ui, card: Rect, time: f64, strength: f32) {
    let painter = ui.painter().with_clip_rect(card.shrink(1.0));
    let (w, h) = (card.width(), card.height());
    let blobs: [(f32, f32, f32, (u8, u8, u8), f64); 4] = [
        (0.30, 1.02, 0.30, (110, 211, 76), 0.0),
        (0.72, 1.05, 0.27, (91, 107, 255), 2.1),
        (0.50, -0.05, 0.26, (255, 92, 184), 4.2),
        (0.95, 0.62, 0.20, (255, 138, 61), 1.0),
    ];
    for (x, y, size, (r, g, b), phase) in blobs {
        let dx = (time * 0.55 + phase).sin() as f32 * 0.07 * w;
        let dy = (time * 0.42 + phase).cos() as f32 * 0.05 * h;
        let radius = size * w * (1.0 + 0.1 * (time * 0.9 + phase).sin() as f32);
        let alpha = (42.0 * strength).clamp(0.0, 255.0) as u8;
        crate::splash::glow(&painter, pos2(card.left() + x * w + dx, card.top() + y * h + dy), radius, Color32::from_rgba_unmultiplied(r, g, b, alpha));
    }
}

fn title(ui: &Ui, card: Rect, heading: &str, note: &str, shown: f32) {
    let lift = (1.0 - shown) * 14.0;
    ui.painter().text(
        pos2(card.center().x, card.top() + 46.0 + lift),
        Align2::CENTER_CENTER,
        heading,
        theme::display(18.0),
        WHITE.gamma_multiply(shown),
    );
    ui.painter().text(
        pos2(card.center().x, card.top() + 72.0 + lift),
        Align2::CENTER_CENTER,
        note,
        theme::bold(10.0),
        DIM.gamma_multiply(shown),
    );
}

fn button(ui: &mut Ui, rect: Rect, text: &str, primary: bool) -> bool {
    pill(ui, rect, text, primary, true)
}

/// A rounded button that swells under the pointer. A dimmed one cannot be pressed.
/// A button is known by its text, and every service has a «Connect» of its own:
/// without this, a click on one of them was a click on all.
fn own_buttons(ui: &mut Ui, source: Source, add: impl FnOnce(&mut Ui)) {
    ui.push_id(source.name(), add);
}

fn pill(ui: &mut Ui, rect: Rect, text: &str, primary: bool, enabled: bool) -> bool {
    let id = ui.id().with(("onboarding-button", text));
    let res = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let hot = crate::anim::follow(ui.ctx(), id.with("hot"), res.hovered() && enabled, 0.14);
    let drawn = rect.expand(1.5 * hot);
    let radius = drawn.height() / 2.0;
    let (fill, ink, stroke) = if !enabled {
        (Color32::from_gray(0x24), Color32::from_gray(0x70), Color32::from_gray(0x24))
    } else if primary {
        (WHITE.lerp_to_gamma(Color32::from_gray(0xe6), hot), BLACK, WHITE)
    } else {
        (ROW.lerp_to_gamma(Color32::from_gray(0x26), hot), WHITE, Color32::from_gray(0x44).lerp_to_gamma(WHITE, hot))
    };
    ui.painter().rect(drawn, radius, fill, Stroke::new(1.0, stroke), StrokeKind::Inside);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, theme::bold(11.0), ink);
    enabled && res.clicked()
}

fn status(ui: &Ui, rect: Rect, text: &str, color: Color32) {
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, theme::bold(10.0), color);
}

/// Returns the language that was picked.
fn welcome(ui: &mut Ui, card: Rect, since: f64) -> Option<Lang> {
    for (index, (line, y)) in [(tr("Добро"), 92.0), (tr("пожаловать"), 160.0)].into_iter().enumerate() {
        let shown = rise(since, 0.05 + index as f64 * 0.14);
        ui.painter().text(
            pos2(card.center().x, card.top() + y + (1.0 - shown) * 26.0),
            Align2::CENTER_CENTER,
            line,
            theme::display(56.0),
            WHITE.gamma_multiply(shown),
        );
    }
    let shown = rise(since, 0.38);
    ui.painter().text(
        pos2(card.center().x, card.top() + 228.0 + (1.0 - shown) * 12.0),
        Align2::CENTER_CENTER,
        tr("Вся твоя музыка в одном месте"),
        theme::bold(11.0),
        DIM.gamma_multiply(shown),
    );
    let shown = rise(since, 0.5);
    let mut picked = None;
    ui.scope(|ui| {
        ui.multiply_opacity(shown);
        for (index, lang) in Lang::ALL.into_iter().enumerate() {
            let x = card.center().x + (index as f32 - 1.0) * 112.0;
            let place = Rect::from_center_size(pos2(x, card.top() + 284.0 + (1.0 - shown) * 12.0), vec2(104.0, 30.0));
            let res = ui.interact(place, ui.scope_id().with(("language", index)), Sense::click());
            let chosen = lang == crate::i18n::lang();
            if chosen {
                ui.painter().rect_stroke(place, 15.0, Stroke::new(1.0, WHITE), StrokeKind::Inside);
            }
            let ink = if chosen || res.hovered() { WHITE } else { DIM };
            ui.painter().text(place.center(), Align2::CENTER_CENTER, lang.name(), theme::bold(10.5), ink);
            if res.clicked() && !chosen {
                picked = Some(lang);
            }
        }
    });
    picked
}

/// The last step, with the window breathing around it.
fn ready(ui: &mut Ui, card: Rect, since: f64, name: &str, beat: f32) {
    let name = name.trim();
    let shown = rise(since, 0.0);
    if !name.is_empty() {
        ui.painter().text(
            pos2(card.center().x, card.top() + 52.0 + (1.0 - shown) * 12.0),
            Align2::CENTER_CENTER,
            trf!("Всё готово, {name}"),
            theme::bold(11.0),
            DIM.gamma_multiply(shown),
        );
    }
    for (index, (line, y)) in [(tr("НАЧАТЬ"), 116.0), (tr("СЛУШАТЬ"), 184.0)].into_iter().enumerate() {
        let shown = rise(since, 0.08 + index as f64 * 0.14);
        let size = 52.0 + 2.0 * beat;
        ui.painter().text(
            pos2(card.center().x, card.top() + y + (1.0 - shown) * 26.0),
            Align2::CENTER_CENTER,
            line,
            theme::display(size),
            WHITE.gamma_multiply(shown),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_advances_and_returns_in_order() {
        assert!(Step::Welcome.previous().is_none());
        assert!(Step::Welcome.next() == Some(Step::Services));
        assert!(Step::Services.next() == Some(Step::Profile));
        assert!(Step::Profile.next() == Some(Step::Ready));
        assert!(Step::Ready.previous() == Some(Step::Profile));
        assert!(Step::Ready.next().is_none());
    }

    #[test]
    fn windows_grow_after_the_first() {
        assert!(Step::Services.card().x > Step::Welcome.card().x);
        assert!(Step::Services.card().y > Step::Welcome.card().y);
        assert_eq!(Step::Welcome.window(), Vec2::from(INTRO_SIZE));
    }

    #[test]
    fn setup_buttons_do_not_activate_without_input() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(840.0, 640.0));
        for _ in 0..3 {
            let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
                let area = Rect::from_center_size(screen.center(), vec2(170.0, 40.0));
                assert!(!button(ui, area, "Продолжить", true));
            });
            output.textures_delta.clear();
        }
    }
}

#[cfg(test)]
mod button_tests {
    use super::*;

    #[test]
    fn a_click_connects_one_service() {
        let ctx = egui::Context::default();
        theme::apply_font(&ctx, None);
        let rect = |i: usize| Rect::from_min_size(pos2(20.0, 20.0 + 60.0 * i as f32), vec2(120.0, 32.0));
        for target in 0..Source::ALL.len() {
            let mut pressed = Vec::new();
            let at = rect(target).center();
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![], vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]] {
                let input = egui::RawInput { events, screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0))), ..Default::default() };
                let _ = ctx.run_ui(input, |ui| {
                    for (i, source) in Source::ALL.into_iter().enumerate() {
                        own_buttons(ui, source, |ui| {
                            if pill(ui, rect(i), "Подключить", false, true) { pressed.push(i); }
                        });
                    }
                });
            }
            assert_eq!(pressed, [target]);
        }
    }
}
