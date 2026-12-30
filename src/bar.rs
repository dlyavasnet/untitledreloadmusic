//! The 90 px player of the UNTITLED design, and the mini player.

use crate::{
    app::{App, Repeat, View},
    icons::{self, Icon},
    player::State,
    theme::*,
    views::{centred, icon_button, icon_response, line, time, txt, width_of},
};
use crate::i18n::tr;
use eframe::egui::{
    self, Align2, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, Ui,
    pos2, vec2,
};


impl App {
    pub fn player_bar(&mut self, ui: &mut Ui, state: &State) {
        egui::Panel::bottom("player")
            .exact_size(90.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(s1()))
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter().hline(full.x_range(), full.top() + 0.5, Stroke::new(1.0, bd()));
                self.track_info(ui, full);
                self.transport(ui, full, state);
                self.extras(ui, full);
            });
    }

    fn track_info(&mut self, ui: &mut Ui, full: Rect) {
        let art = Rect::from_min_size(full.min + vec2(18.0, 24.0), vec2(44.0, 44.0));
        let track = self.current.clone();
        self.cover(ui, art, track.as_ref().and_then(|t| t.art.as_deref()), CornerRadius::same(5));
        ui.painter().rect_stroke(art, 5.0, Stroke::new(1.0, bd()), StrokeKind::Inside);
        if let Some(t) = &track {
            crate::brand::badge(ui.painter(), art, t.source);
        }

        let open = ui.interact(art, ui.scope_id().with("panel"), Sense::click());
        if let Some(t) = &track {
            self.track_context(&open, t);
        }
        if open.clicked() {
            self.toggle_panel();
        }

        let (title, artist) = match &track {
            Some(t) => (t.title.clone(), t.artist.clone()),
            None => (tr("Nothing playing").into(), crate::APP_NAME.into()),
        };
        let left = art.right() + 9.0;
        let max = ((full.width() - 540.0) / 2.0 - 140.0).max(90.0);
        let a = line(ui.painter(), pos2(left, full.top() + 40.0), &title, label(9.0), soft(), max);
        let credit = track.as_ref();
        let b = match credit {
            Some(t) => width_of(ui.painter(), &t.artist, FontId::proportional(8.5), 0.0).min(max),
            None => line(ui.painter(), pos2(left, full.top() + 52.0), &artist, FontId::proportional(8.5), muted(), max),
        };
        let meta = Rect::from_min_max(pos2(left, full.top() + 30.0), pos2(left + a.max(b), full.top() + 62.0));
        let text_res = ui.interact(meta, ui.scope_id().with("panel-text"), Sense::click());
        if let Some(t) = &track {
            self.track_context(&text_res, t);
        }
        if text_res.clicked() {
            self.toggle_panel();
        }
        // Each name under the title opens that artist's card.
        if let Some(t) = credit {
            let at = pos2(left, full.top() + 52.0);
            let (name, _) = crate::names::links(ui, at, &t.artist, FontId::proportional(8.5), muted(), max, "bar");
            if let Some(name) = name {
                self.open_artist(t.source, &name);
            }
        }
        let like = Rect::from_min_size(pos2(left + a.max(b) + 9.0, full.top() + 32.0), vec2(28.0, 28.0));
        let liked = track.as_ref().is_some_and(|t| self.is_favorite(t));
        let heart = if liked { Icon::HeartFilled } else { Icon::Heart };
        let response = icon_response(ui, like, "bar-like", heart, 12.0, if liked { fg() } else { muted() });
        if let Some(t) = track {
            self.like_context(&response, &t);
            if response.clicked() {
                self.like(t);
            }
        }
    }

    pub fn transport(&mut self, ui: &mut Ui, full: Rect, state: &State) {
        let mid = full.center().x;
        let y = full.top() + 38.0;
        let at = |dx: f32, size: f32| Rect::from_center_size(pos2(mid + dx, y), vec2(size, size));
        let tint = |on: bool| if on { fg() } else { g5() };

        if icon_button(ui, at(-66.0, 26.0), "shuffle", Icon::Shuffle, 12.0, tint(self.shuffled())) {
            self.toggle_shuffle();
        }
        if icon_button(ui, at(-35.0, 28.0), "prev", Icon::Prev, 13.0, muted()) && self.current.is_some() {
            self.previous();
        }
        self.play_button(ui, pos2(mid, y), 17.0, state);
        if icon_button(ui, at(35.0, 28.0), "next", Icon::Next, 13.0, muted()) {
            self.next();
        }
        let icon = if self.repeat == Repeat::One { Icon::RepeatOne } else { Icon::Repeat };
        if icon_button(ui, at(66.0, 26.0), "repeat", icon, 12.0, tint(self.repeat != Repeat::Off)) {
            self.repeat = match self.repeat {
                Repeat::Off => Repeat::All,
                Repeat::All => Repeat::One,
                Repeat::One => Repeat::Off,
            };
        }

        if self.active_mix == Some(crate::store::MixMode::Vibe) && self.current.is_some() {
            let res = icon_response(ui, at(96.0, 26.0), "vibe-dislike", Icon::Dislike, 13.0, muted());
            res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Не нравится — исключить из Вайба")));
            if res.on_hover_text(tr("Не нравится — исключить из Вайба")).clicked() { self.dislike_vibe(); }
        }

        let column = (full.width() - 640.0).clamp(300.0, 540.0);
        self.seek_bar(ui, pos2(mid, full.top() + 65.5), column, state);
    }

    fn play_button(&mut self, ui: &mut Ui, center: egui::Pos2, radius: f32, state: &State) {
        let rect = Rect::from_center_size(center, vec2(radius, radius) * 2.0);
        let res = ui.interact(rect, ui.scope_id().with("play"), Sense::click());
        let (fill, r) = if res.hovered() { (soft(), radius * 1.04) } else { (fg(), radius) };
        ui.painter().circle_filled(center, r, fill);
        if state.paused || self.current.is_none() {
            icons::paint(ui.painter(), center + vec2(1.0, 0.0), Icon::Play, 20.0, bg());
        } else {
            icons::paint(ui.painter(), center, Icon::Pause, 18.0, bg());
        }
        if res.clicked() {
            self.toggle();
        }
    }

    fn seek_bar(&mut self, ui: &mut Ui, center: egui::Pos2, column: f32, state: &State) {
        let font = FontId::proportional(7.5);
        let bar = Rect::from_center_size(center, vec2(column - 60.0, 5.0));
        let res = ui.interact(bar.expand2(vec2(0.0, 6.0)), ui.scope_id().with("seek"), Sense::click_and_drag());
        let pointer = res.interact_pointer_pos().map(|p| ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0));
        if res.dragged() {
            self.seek_drag = pointer;
        }
        if res.clicked() || res.drag_stopped() {
            if let Some(f) = pointer.or(self.seek_drag) {
                self.seek(f as f64 * state.duration);
            }
            self.seek_drag = None;
        }
        let progress = if state.duration > 0.0 { (state.position / state.duration) as f32 } else { 0.0 };
        let progress = self.seek_drag.unwrap_or(progress).clamp(0.0, 1.0);
        ui.painter().rect_filled(bar, 3.0, s4());
        let mut done = bar;
        done.set_width(bar.width() * progress);
        ui.painter().rect_filled(done, 2.0, fg());

        let shown = self.seek_drag.map_or(state.position, |f| f as f64 * state.duration);
        txt(ui.painter(), pos2(center.x - column / 2.0, center.y), &time(shown), font.clone(), muted(), 0.375);
        let total = time(state.duration);
        let width = width_of(ui.painter(), &total, font.clone(), 0.375);
        txt(ui.painter(), pos2(center.x + column / 2.0 - width.max(20.0), center.y), &total, font, muted(), 0.375);
    }

    /// Mini player, queue, output device, lyrics, full screen, volume.
    fn extras(&mut self, ui: &mut Ui, full: Rect) {
        let y = full.top() + 46.0;
        let right = full.right();
        let at = |from_right: f32| Rect::from_center_size(pos2(right - from_right, y), vec2(26.0, 26.0));
        let tint = |on: bool| if on { fg() } else { g5() };

        self.device_menu(ui, at(229.0));
        if icon_button(ui, at(260.0), "mini", Icon::Mini, 12.0, g5()) {
            self.set_mini(true);
        }
        self.queue_menu(ui, at(198.0));
        if icon_button(ui, at(171.0), "eq", Icon::Eq, 12.0, tint(self.eq_open)) {
            self.eq_open = !self.eq_open;
        }
        if !self.has_lyrics() && self.view != View::Lyrics {
            // Nothing to open: drawn grey, and not a button.
            icons::paint(ui.painter(), at(140.0).center(), Icon::Mic, 12.0, faint().gamma_multiply(0.5));
        } else if icon_button(ui, at(140.0), "lyrics", Icon::Mic, 12.0, tint(self.view == View::Lyrics)) {
            self.toggle_view(View::Lyrics);
            if self.view == View::Lyrics {
                self.load_lyrics();
            }
        }
        if icon_button(ui, at(111.0), "full", Icon::Full, 12.0, g5()) {
            self.set_immersive(true);
        }
        let speaker = if self.config.volume < 1.0 { Icon::Muted } else { Icon::Volume };
        if icon_button(ui, at(89.0), "mute", speaker, 12.0, muted()) {
            self.config.volume = if self.config.volume < 1.0 { 80.0 } else { 0.0 };
            self.player.set_volume(self.config.volume);
            self.save_config();
        }

        let vol = Rect::from_min_size(pos2(right - 78.0, y - 1.5), vec2(60.0, 2.0));
        let res = ui.interact(vol.expand2(vec2(4.0, 8.0)), ui.scope_id().with("volume"), Sense::click_and_drag());
        if res.clicked() || res.dragged() {
            if let Some(p) = res.interact_pointer_pos() {
                self.config.volume = ((p.x - vol.left()) / vol.width()).clamp(0.0, 1.0) * 100.0;
                self.player.set_volume(self.config.volume);
            }
        }
        if res.drag_stopped() || res.clicked() {
            self.save_config();
        }
        ui.painter().rect_filled(vol, 1.0, s4());
        let thumb = vol.left() + 4.0 + (vol.width() - 8.0) * (self.config.volume / 100.0).clamp(0.0, 1.0);
        ui.painter().circle_filled(pos2(thumb, vol.center().y), 4.0, fg());
    }

    /// The queue as a small drop-down over the player bar.
    fn queue_menu(&mut self, ui: &mut Ui, rect: Rect) {
        let res = ui.interact(rect, ui.scope_id().with("queue-button"), Sense::click());
        let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&res));
        if res.hovered() {
            ui.painter().circle_filled(rect.center(), 13.0, s3());
        }
        let tint = if open || res.hovered() { fg() } else { g5() };
        icons::paint(ui.painter(), rect.center(), Icon::Queue, 12.0, tint);
        let from = if self.current.is_some() { self.index } else { 0 };
        let rows: Vec<(usize, crate::model::Track)> =
            self.queue.iter().cloned().enumerate().skip(from).take(100).collect();
        let mut play = None;
        let frame = egui::Frame::new()
            .fill(s1())
            .stroke(Stroke::new(1.0, bd2()))
            .corner_radius(16)
            .inner_margin(10)
            .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 28, spread: 0, color: egui::Color32::from_black_alpha(140) });
        egui::Popup::menu(&res).width(320.0).frame(frame).show(|ui| {
            ui.set_width(320.0);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let (head, _) = ui.allocate_exact_size(vec2(320.0, 30.0), Sense::hover());
            txt(ui.painter(), pos2(head.left() + 6.0, head.center().y - 6.0), tr("Очередь"), display(15.0), fg(), 0.0);
            let left = rows.len().saturating_sub(1);
            let note = if rows.is_empty() { String::new() } else { trf!("далее {left}") };
            ui.painter().text(pos2(head.right() - 6.0, head.center().y), Align2::RIGHT_CENTER, note, FontId::proportional(9.0), muted());
            ui.add_space(4.0);
            if rows.is_empty() {
                let (r, _) = ui.allocate_exact_size(vec2(320.0, 90.0), Sense::hover());
                centred(ui.painter(), r.center(), tr("Очередь пуста"), FontId::proportional(10.0), muted(), 0.0);
            }
            egui::ScrollArea::vertical().id_salt("queue-menu").max_height(470.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                for (n, (i, t)) in rows.iter().enumerate() {
                    let now = *i == self.index && self.current.is_some();
                    if n == 1 {
                        let (r, _) = ui.allocate_exact_size(vec2(300.0, 26.0), Sense::hover());
                        txt(ui.painter(), pos2(r.left() + 6.0, r.bottom() - 9.0), tr("ДАЛЕЕ"), label(8.0), muted(), 1.2);
                    }
                    let (row, res) = ui.allocate_exact_size(vec2(300.0, 48.0), Sense::click());
                    if res.hovered() || now {
                        ui.painter().rect_filled(row, 10.0, if now { s3() } else { s2() });
                    }
                    let art = Rect::from_min_size(row.min + vec2(6.0, 6.0), vec2(36.0, 36.0));
                    self.cover(ui, art, t.art.as_deref(), CornerRadius::same(6));
                    crate::brand::badge(ui.painter(), art, t.source);
                    let left = art.right() + 11.0;
                    let room = row.right() - left - 44.0;
                    line(ui.painter(), pos2(left, row.center().y - 8.0), &t.title, bold(10.5), if now { fg() } else { soft() }, room);
                    line(ui.painter(), pos2(left, row.center().y + 8.0), &t.artist, FontId::proportional(9.0), muted(), room);
                    ui.painter().text(pos2(row.right() - 10.0, row.center().y), Align2::RIGHT_CENTER, time(t.duration), FontId::proportional(9.0), muted());
                    if now {
                        ui.painter().rect_filled(Rect::from_min_size(pos2(row.left(), row.center().y - 9.0), vec2(2.5, 18.0)), 2.0, fg());
                    }
                    if res.clicked() {
                        play = Some(*i);
                    }
                }
            });
        });
        if let Some(i) = play {
            self.play_at(i);
        }
    }

    fn device_menu(&mut self, ui: &mut Ui, rect: Rect) {
        let res = ui.interact(rect, ui.scope_id().with("devices"), Sense::click());
        if res.hovered() {
            ui.painter().circle_filled(rect.center(), 13.0, s3());
        }
        icons::paint(ui.painter(), rect.center(), Icon::Devices, 12.0, if res.hovered() { fg() } else { g5() });
        if res.clicked() {
            self.load_devices();
        }
        egui::Popup::menu(&res).show(|ui| {
            ui.label(egui::RichText::new(tr("АУДИОВЫХОД")).size(9.0).color(muted()));
            for (id, name) in self.devices.clone() {
                if ui.selectable_label(self.device == id, egui::RichText::new(name).size(10.0)).clicked() {
                    self.player.set_device(&id);
                    self.device = id;
                }
            }
            ui.label(egui::RichText::new(tr("Spotify играет в системный выход")).size(9.0).color(faint()));
        });
    }

    pub fn mini_player(&mut self, ui: &mut Ui, state: &State) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(s1())).show(ui, |ui| {
            let full = ui.max_rect();
            let drag = ui.interact(full, ui.scope_id().with("drag"), Sense::drag());
            crate::views::drag_window(ui.ctx(), &drag);
            crate::views::load_dot(ui, pos2(if crate::frame::OWN { full.left() + 18.0 } else { full.right() - 18.0 }, full.top() + 18.0), state.loading);
            let side = full.width() - 48.0;
            let cover = Rect::from_min_size(full.min + vec2(24.0, 40.0), vec2(side, side));
            let track = self.current.clone();
            self.cover(ui, cover, track.as_ref().and_then(|t| t.art.as_deref()), CornerRadius::same(8));
            if let Some(t) = &track {
                crate::brand::badge(ui.painter(), cover.shrink(8.0), t.source);
            }
            if let Some(t) = &track {
                line(ui.painter(), pos2(cover.left(), cover.bottom() + 18.0), &t.title, label(10.0), soft(), side - 36.0);
                line(ui.painter(), pos2(cover.left(), cover.bottom() + 36.0), &t.artist, FontId::proportional(9.0), muted(), side - 36.0);
            } else {
                centred(ui.painter(), pos2(full.center().x, cover.bottom() + 26.0), tr("Nothing playing"), label(10.0), soft(), 0.27);
            }
            let expand = Rect::from_center_size(pos2(cover.right() - 12.0, cover.bottom() + 26.0), vec2(26.0, 26.0));
            if icon_button(ui, expand, "expand", Icon::Full, 12.0, muted()) {
                self.set_mini(false);
            }
            let y = full.bottom() - 36.0;
            let at = |dx: f32| Rect::from_center_size(pos2(full.center().x + dx, y), vec2(28.0, 28.0));
            if icon_button(ui, at(-40.0), "prev", Icon::Prev, 13.0, muted()) && track.is_some() {
                self.previous();
            }
            self.play_button(ui, pos2(full.center().x, y), 17.0, state);
            if icon_button(ui, at(40.0), "next", Icon::Next, 13.0, muted()) {
                self.next();
            }
            ui.painter().text(pos2(full.center().x, full.top() + 18.0), Align2::CENTER_CENTER, crate::APP_NAME, label(8.0), faint());
        });
    }

}
