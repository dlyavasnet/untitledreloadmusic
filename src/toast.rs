use crate::{icons::{self, Icon}, theme::{bd2, fg, s1}, views::icon_button};
use eframe::egui::{self, Align2, Color32, RichText, Sense, Stroke, vec2};
use std::{collections::VecDeque, time::{Duration, Instant}};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Info,
    Success,
    Error,
}

struct Toast {
    kind: Kind,
    text: String,
}

#[derive(Default)]
pub struct Toasts {
    pending: VecDeque<Toast>,
    visible: Option<(Toast, Instant)>,
}

impl Toasts {
    pub fn push(&mut self, kind: Kind, text: String) {
        let text = crate::i18n::dynamic(&text);
        let matches = |toast: &Toast| toast.kind == kind && toast.text == text;
        if self.visible.as_ref().is_some_and(|(toast, _)| matches(toast))
            || self.pending.iter().any(matches)
        {
            return;
        }
        if self.pending.len() >= 5 {
            self.pending.pop_front();
        }
        self.pending.push_back(Toast { kind, text });
    }

    pub fn show(&mut self, ctx: &egui::Context, mini: bool) {
        if self.visible.is_none() {
            self.visible = self.pending.pop_front().map(|toast| (toast, Instant::now()));
        }
        let Some((toast, started)) = &self.visible else { return };
        let age = started.elapsed().as_secs_f32();
        let life = if toast.kind == Kind::Error { 6.5 } else { 4.0 };
        if age >= life {
            self.visible = None;
            ctx.request_repaint();
            return;
        }
        let slide = (age / 0.22).min((life - age) / 0.22).clamp(0.0, 1.0);
        let opacity = slide * slide * (3.0 - 2.0 * slide);
        let top = if mini { 10.0 } else { 20.0 };
        let text_width = (ctx.content_rect().width() - 112.0).clamp(140.0, 360.0);
        let (icon, tint) = match toast.kind {
            Kind::Success => (Icon::HeartFilled, Color32::from_rgb(113, 211, 165)),
            Kind::Error => (Icon::Info, Color32::from_rgb(241, 130, 123)),
            Kind::Info => (Icon::Info, Color32::from_rgb(138, 173, 246)),
        };
        let closed = egui::Area::new(egui::Id::unique("toast"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_TOP, vec2(0.0, top - 8.0 * (1.0 - opacity)))
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                egui::Frame::new()
                    .fill(s1())
                    .stroke(Stroke::new(1.0, bd2()))
                    .corner_radius(12)
                    .inner_margin(10)
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(110),
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 9.0;
                            let (mark, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
                            ui.painter().circle_filled(mark.center(), 12.0, tint.gamma_multiply(0.18));
                            icons::paint(ui.painter(), mark.center(), icon, 13.0, tint);
                            ui.scope(|ui| {
                                ui.set_max_width(text_width);
                                ui.add(egui::Label::new(RichText::new(&toast.text).size(12.0).color(fg())).wrap());
                            });
                            let (close, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                            icon_button(ui, close, "close-toast", Icon::Close, 10.0, fg())
                        }).inner
                    }).inner
            }).inner;
        if closed {
            self.visible = None;
            ctx.request_repaint();
        } else if slide < 1.0 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_secs_f32((life - 0.22 - age).max(0.0)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_stays_at_the_top_center_of_the_mini_window() {
        let ctx = egui::Context::default();
        let mut toasts = Toasts::default();
        toasts.push(Kind::Error, "Spotify: встроенный плеер временно недоступен. Переподключаем…".into());
        toasts.push(Kind::Error, "Spotify: встроенный плеер временно недоступен. Переподключаем…".into());
        assert_eq!(toasts.pending.len(), 1);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 440.0));
        for _ in 0..3 {
            let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() },
                |ui| toasts.show(ui.ctx(), true));
            output.textures_delta.clear();
        }
        let rect = ctx.memory(|memory| memory.area_rect(egui::Id::unique("toast"))).unwrap();
        assert!((rect.center().x - screen.center().x).abs() < 2.0, "{rect:?}");
        assert!(rect.top() >= 0.0 && rect.top() < 25.0 && rect.height() < 105.0, "{rect:?}");
    }
}
