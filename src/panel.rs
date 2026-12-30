//! The track panel, synced lyrics, the «now playing» screen and the equaliser.

use crate::{
    app::{App, Load, View},
    eq,
    icons::{self, Icon},
    model::{Source, Track},
    player::State,
    theme::*,
    views::{centred, chip, icon_button, icon_response, line},
};
use crate::i18n::{dynamic, tr};
use eframe::egui::{
    self, scroll_area::ScrollSource, Align2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

impl App {
    /// The whole text. The sung line is highlighted and kept in view; clicking
    /// a line of synced lyrics seeks to it.
    pub fn lyrics_lines(&mut self, ui: &mut Ui, key: &'static str, style: &Lines) {
        let preview = key == "panel-preview";
        let lyrics = match if preview { &self.panel_lyrics } else { &self.lyrics } {
            Load::Loading => {
                ui.add(egui::Spinner::new().size(18.0).color(style.current));
                return;
            }
            Load::Failed(e) => {
                ui.label(RichText::new(dynamic(e)).size(10.0).color(style.past));
                return;
            }
            Load::Ready(lyrics) => lyrics.clone(),
        };
        let active = if preview { None } else { lyrics.active(self.player.snapshot().position) };
        let follow = active.is_some() && self.scrolled.get(key).copied() != active;
        let mut seek = None;
        let track = if preview { self.panel.as_ref().map(|(track, _)| track) } else { self.current.as_ref() };
        let of = track.map(|t| (t.source, t.id.clone()));
        // The small card only follows the song; the wheel scrolls the panel.
        let by_hand = if key == "panel" { ScrollSource::NONE } else { ScrollSource::ALL };
        egui::ScrollArea::vertical()
            .id_salt((key, self.page, of))
            .scroll_source(by_hand)
            .auto_shrink(false)
            .max_height(style.height)
            // Inside the panel's own scroll area there is little height left;
            // without this the lyrics would be squeezed into a sliver.
            .min_scrolled_height(if style.height.is_finite() { style.height } else { 0.0 })
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = style.gap;
                let pad = if style.marker { vec2(18.0, 8.0) } else { vec2(0.0, 2.0) };
                let width = ui.available_width();
                for (i, (start, words)) in lyrics.lines.iter().enumerate() {
                    let current = active == Some(i);
                    let target = match active {
                        _ if current => style.current,
                        Some(a) if i < a => style.past,
                        Some(_) => style.next,
                        // Before the first line everything is still to come.
                        None if lyrics.synced => style.next,
                        // Nothing to follow: everything reads the same.
                        None => style.current,
                    };
                    let words = match words.as_str() {
                        "" if lyrics.synced => "♪",
                        "" => " ",
                        w => w,
                    };
                    let job = egui::text::LayoutJob::simple(words.to_string(), label(style.size), Color32::PLACEHOLDER, width - pad.x * 2.0);
                    let galley = ui.painter().layout_job(job);
                    let sense = if lyrics.synced && !preview { Sense::click() } else { Sense::hover() };
                    let (row, res) = ui.allocate_exact_size(vec2(width, galley.size().y + pad.y * 2.0), sense);
                    let lit = ui.ctx().animate_bool_with_time(ui.scope_id().with((key, i)), current, 0.25);
                    if style.marker && ui.is_rect_visible(row) {
                        let hover = if lyrics.synced && res.hovered() && !current { ink(10) } else { Color32::TRANSPARENT };
                        ui.painter().rect_filled(row, 10.0, hover);
                        if lit > 0.0 {
                            ui.painter().rect_filled(row, 10.0, ink((20.0 * lit) as u8));
                            let bar = Rect::from_center_size(pos2(row.left() + 7.0, row.center().y), vec2(3.0, (row.height() - 14.0) * lit));
                            ui.painter().rect_filled(bar, 1.5, fg());
                        }
                    }
                    let mut color = if preview || (lyrics.synced && res.hovered()) { style.current } else { target };
                    if style.height.is_finite() {
                        // Lines melt away at both edges of the card.
                        let clip = ui.clip_rect();
                        let near = (row.center().y - clip.top()).min(clip.bottom() - row.center().y);
                        color = color.gamma_multiply((near / 40.0).clamp(0.2, 1.0));
                    }
                    ui.painter().galley_with_override_text_color(row.min + pad, galley, color);
                    if res.clicked() {
                        seek = Some(*start);
                    }
                    if current && follow {
                        res.scroll_to_me(Some(egui::Align::Center));
                    }
                }
                ui.add_space(if style.height.is_finite() { 90.0 } else { 160.0 });
            });
        if let Some(a) = active {
            self.scrolled.insert(key, a);
        }
        if let Some(at) = seek {
            self.seek(at);
        }
    }

    /// The 300 px panel on the right, as `#track-panel` of the design.
    pub fn track_panel(&mut self, ui: &mut Ui, _state: &State) {
        let Some((track, info)) = &self.panel else { return };
        let track = track.clone();
        let info = match info {
            Load::Ready(info) => Some(Ok(info.clone())),
            Load::Failed(e) => Some(Err(e.clone())),
            Load::Loading => None,
        };
        egui::Panel::right("track")
            .default_size(self.config.panel_width)
            .size_range(260.0..=520.0)
            .resizable(true)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(s1()))
            .show(ui, |ui| {
                let full = ui.max_rect();
                self.remember_width(ui.ctx(), full.width());
                let side = full.width();
                let inner = side - 32.0;
                ui.painter().vline(full.left() + 0.5, full.y_range(), Stroke::new(1.0, bd()));
                ui.expand_to_include_rect(full);
                egui::ScrollArea::vertical().id_salt(("track", track.source, &track.id)).auto_shrink(false).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    let (art, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
                    let big = track.art.as_ref().map(|u| u.replace("-t300x300", "-t500x500"));
                    self.cover(ui, art, big.as_deref(), CornerRadius::ZERO);
                    fade_into(ui.painter(), art, s1());
                    let close = Rect::from_center_size(pos2(art.right() - 26.0, art.top() + 26.0), vec2(28.0, 28.0));
                    ui.painter().circle(close.center(), 14.0, Color32::from_black_alpha(153), Stroke::new(1.0, bd2()));
                    let res = ui.interact(close, ui.scope_id().with("close"), Sense::click());
                    icons::paint(ui.painter(), close.center(), Icon::Close, 12.0, if res.hovered() { Color32::WHITE } else { Color32::from_gray(0xaa) });
                    if res.clicked() {
                        self.panel = None;
                    }

                    egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 20 }).show(ui, |ui| {
                        ui.set_width(inner);
                        ui.add(egui::Label::new(RichText::new(&track.title).font(label(12.0))).wrap());
                        ui.add_space(5.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            for name in crate::names::split(&track.artist) {
                                let link = egui::Label::new(RichText::new(format!("@{name}")).size(10.0).color(muted())).sense(Sense::click());
                                if ui.add(link).clicked() {
                                    self.open_artist(track.source, name);
                                }
                            }
                        });
                        let playing = self.current.as_ref().is_some_and(|current| current.same(&track));
                        if track.source != Source::SoundCloud {
                            let lyrics = if playing { &self.lyrics } else { &self.panel_lyrics };
                            if matches!(lyrics, Load::Ready(lyrics) if lyrics.lines.iter().any(|(_, words)| !words.trim().is_empty())) {
                                self.lyrics_card(ui, &track, playing);
                            }
                            section(ui, tr("КРЕДИТЫ"));
                            if let Some(Ok(info)) = &info {
                                for (role, names) in &info.credits {
                                    ui.label(RichText::new(dynamic(role)).size(9.0).color(muted()));
                                    ui.add(egui::Label::new(RichText::new(names.join(", ")).size(11.0).color(g8())).wrap());
                                    ui.add_space(9.0);
                                }
                            }
                            match &info {
                                None => { ui.add(egui::Spinner::new().size(14.0).color(fg())); }
                                Some(Ok(info)) if info.credits.is_empty() => {
                                    ui.label(RichText::new(tr("Кредиты не найдены")).size(10.0).color(muted()));
                                }
                                Some(Err(_)) => {
                                    ui.label(RichText::new(tr("Кредиты пока недоступны")).size(10.0).color(muted()));
                                }
                                Some(Ok(_)) => {}
                            }
                            return;
                        }
                        match &info {
                            None => {
                                ui.add_space(14.0);
                                ui.add(egui::Spinner::new().size(14.0).color(fg()));
                            }
                            Some(Err(e)) => {
                                ui.add_space(14.0);
                                ui.label(RichText::new(dynamic(e)).size(9.0).color(g5()));
                            }
                            Some(Ok(info)) => {
                                if !info.stats.is_empty() {
                                    ui.add_space(14.0);
                                    stats_strip(ui, &info.stats);
                                }
                                if !info.description.trim().is_empty() {
                                    section(ui, tr("О ТРЕКЕ"));
                                    let short: String = info.description.trim().chars().take(700).collect();
                                    ui.label(RichText::new(short).size(9.5).line_height(Some(16.0)).color(g8()));
                                }
                                if !info.tags.is_empty() {
                                    section(ui, tr("ТЕГИ"));
                                    let mut tag = None;
                                    ui.horizontal_wrapped(|ui| {
                                        ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                                        for t in &info.tags {
                                            if chip(ui, t, false) {
                                                tag = Some(t.clone());
                                            }
                                        }
                                    });
                                    if let Some(tag) = tag {
                                        self.search_for(track.source, &tag);
                                    }
                                }
                                section(ui, tr("ИНФОРМАЦИЯ"));
                                for (key, value) in &info.meta {
                                    let (row, _) = ui.allocate_exact_size(vec2(inner, 18.0), Sense::hover());
                                    ui.painter().text(row.left_center(), Align2::LEFT_CENTER, dynamic(key).to_uppercase(), FontId::proportional(7.5), g5());
                                    let mut job = egui::text::LayoutJob::simple_singleline(if *key == "Источник" { dynamic(value) } else { value.clone() }, FontId::proportional(9.0), g8());
                                    job.wrap = egui::text::TextWrapping::truncate_at_width(inner - 78.0);
                                    let text = ui.painter().layout_job(job);
                                    ui.painter().galley(row.right_center() - vec2(text.size().x, text.size().y / 2.0), text, g8());
                                }
                            }
                        }
                        // Lyrics follow the playing track.
                        if playing && matches!(self.lyrics, Load::Ready(_)) {
                            self.lyrics_card(ui, &track, true);
                        }
                    });
                });
            });
    }

    /// «Сейчас играет»: blurred-dark backdrop, large cover, controls, lyrics.
    pub fn immersive_view(&mut self, ui: &mut Ui, state: &State) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(bg())).show(ui, |ui| {
            let full = ui.max_rect();
            let track = self.current.clone();
            let art_url = track.as_ref().and_then(|t| t.art.clone());
            self.backdrop(ui, full, art_url.as_deref());
            crate::views::load_dot(ui, pos2(full.right() - 170.0, full.top() + 28.0), state.loading);
            let full_screen = ui.input(|i| i.viewport().fullscreen) != Some(false);
            let toggle = Rect::from_min_size(pos2(full.right() - 150.0, full.top() + 17.0), vec2(90.0, 22.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(toggle), |ui| {
                if chip(ui, tr("Караоке"), self.karaoke) {
                    self.karaoke = !self.karaoke;
                }
            });
            if self.karaoke && full_screen {
                let close = Rect::from_center_size(pos2(full.right() - 32.0, full.top() + 28.0), vec2(30.0, 30.0));
                if icon_button(ui, close, "leave", Icon::Close, 13.0, muted()) {
                    self.set_immersive(false);
                }
                self.karaoke_lines(ui, full, state);
                return;
            }
            centred(ui.painter(), pos2(full.center().x, full.top() + 28.0), tr("СЕЙЧАС ИГРАЕТ"), FontId::proportional(9.0), muted(), 2.2);
            let close = Rect::from_center_size(pos2(full.right() - 32.0, full.top() + 28.0), vec2(30.0, 30.0));
            if icon_button(ui, close, "leave", Icon::Close, 13.0, muted()) {
                self.set_immersive(false);
            }

            let column = (full.width() * 0.42).min(520.0);
            let side = column.min(full.height() - 300.0).max(160.0);
            let center = full.left() + full.width() * 0.27;
            let art = Rect::from_min_size(pos2(center - side / 2.0, full.top() + 64.0), vec2(side, side));
            self.cover(ui, art, art_url.as_deref(), CornerRadius::same(10));
            if let Some(t) = &track {
                line(ui.painter(), pos2(art.left(), art.bottom() + 30.0), &t.title, label(18.0), fg(), side - 40.0);
                line(ui.painter(), pos2(art.left(), art.bottom() + 54.0), &t.artist, FontId::proportional(11.0), muted(), side - 40.0);
                let like = Rect::from_center_size(pos2(art.right() - 14.0, art.bottom() + 40.0), vec2(30.0, 30.0));
                let liked = self.is_favorite(t);
                let heart = if liked { Icon::HeartFilled } else { Icon::Heart };
                let response = icon_response(ui, like, "fs-like", heart, 14.0, if liked { fg() } else { muted() });
                self.like_context(&response, t);
                if response.clicked() {
                    self.like(t.clone());
                }
            }
            // The transport lays itself out relative to the top of its strip.
            let strip = Rect::from_min_size(pos2(center - 320.0, art.bottom() + 64.0), vec2(640.0 + side.min(420.0), 90.0));
            let strip = Rect::from_center_size(pos2(center, strip.center().y), strip.size());
            self.transport(ui, strip, state);

            let words = Rect::from_min_max(
                pos2(full.left() + full.width() * 0.54, full.top() + 64.0),
                pos2(full.right() - 48.0, full.bottom() - 24.0),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(words), |ui| self.lyrics_lines(ui, "now", &Lines::page(20.0)));
        });
    }

    /// The cover, heavily blurred and slowly drifting, under a vignette.
    fn backdrop(&mut self, ui: &mut Ui, full: Rect, art: Option<&str>) {
        if let Some(texture) = art.and_then(|u| self.art.blurred(ui.ctx(), u)) {
            let t = ui.input(|i| i.time) as f32;
            let aspect = (full.height() / full.width()).min(1.0);
            // A window into the square image that wanders around its middle.
            let (w, h) = (0.8, 0.8 * aspect);
            let x = 0.1 + 0.08 * (t * 0.11).sin();
            let y = (1.0 - h) / 2.0 + 0.08 * (t * 0.083).cos();
            let uv = Rect::from_min_size(pos2(x, y), vec2(w, h));
            let tint = if bg() == Color32::from_rgb(0, 0, 0) { 135 } else { 60 };
            ui.painter().image(texture.id(), full, uv, Color32::from_white_alpha(0).blend(Color32::from_rgba_unmultiplied(255, 255, 255, tint)));
        }
        let [r, g, b, _] = bg().to_array();
        let shade = |alpha: u8| Color32::from_rgba_unmultiplied(r, g, b, alpha);
        let h = full.height();
        let band = |from: f32, to: f32| Rect::from_min_max(pos2(full.left(), full.top() + h * from), pos2(full.right(), full.top() + h * to));
        vertical(ui.painter(), band(0.0, 0.25), shade(200), shade(0));
        vertical(ui.painter(), band(0.6, 1.0), shade(0), shade(235));
    }

    /// Karaoke: only the line being sung. A new line rises into place while the
    /// old one drifts away, and the words fill from left to right. Returns false
    /// when there is no synced text to show.
    pub fn one_line(&mut self, ui: &mut Ui, rect: Rect, key: &'static str, size: f32) -> bool {
        let lyrics = match &self.lyrics {
            Load::Ready(l) if l.synced => l.clone(),
            Load::Loading => {
                centred(ui.painter(), rect.center(), tr("Ищем текст…"), label(12.0), muted(), 0.0);
                return true;
            }
            _ => return false,
        };
        let state = self.player.snapshot();
        let active = lyrics.active(state.position);
        let now = ui.input(|i| i.time);
        // Which line is on screen, which one left it, and when.
        let id = ui.scope_id().with((key, "line"));
        let (mut shown, mut previous, mut since) = ui
            .data(|d| d.get_temp::<(Option<usize>, Option<usize>, f64)>(id))
            .unwrap_or((active, None, now - 1.0));
        if shown != active {
            (previous, shown, since) = (shown, active, now);
            ui.data_mut(|d| d.insert_temp(id, (shown, previous, since)));
        } else {
            ui.data_mut(|d| d.insert_temp(id, (shown, previous, since)));
        }
        let t = (((now - since) / 0.45) as f32).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - t).powi(3);
        let rise = size * 1.6;
        let layout = |ui: &Ui, i: usize, scale: f32| {
            let words = &lyrics.lines[i].1;
            let words = if words.is_empty() { "♪" } else { words };
            let mut job = egui::text::LayoutJob::simple(words.to_string(), display(size * scale), Color32::PLACEHOLDER, rect.width());
            job.halign = egui::Align::Center;
            ui.painter().layout_job(job)
        };
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        if t < 1.0 {
            if let Some(i) = previous.filter(|i| *i < lyrics.lines.len()) {
                let galley = layout(ui, i, 1.0 - 0.12 * ease);
                let origin = pos2(rect.center().x, rect.center().y - galley.size().y / 2.0 - rise * ease);
                painter.galley_with_override_text_color(origin, galley, fg().gamma_multiply((1.0 - t * 2.5).max(0.0)));
            }
        }
        match active {
            Some(i) => {
                let galley = layout(ui, i, 0.86 + 0.14 * ease);
                let origin = pos2(rect.center().x, rect.center().y - galley.size().y / 2.0 + rise * (1.0 - ease));
                let appear = ((t - 0.25) / 0.75).clamp(0.0, 1.0);
                painter.galley_with_override_text_color(origin, galley.clone(), fg().gamma_multiply(0.3 * appear));
                sweep(&painter, origin, &galley, lyrics.progress(i, state.position), fg().gamma_multiply(appear));
            }
            // Count the way in before the first line.
            None => {
                let start = lyrics.lines.first().map_or(0.0, |l| l.0);
                let left = (start - state.position).ceil().clamp(0.0, 3.0) as usize;
                for dot in 0..3 {
                    let pulse = (now as f32 * 3.0 - dot as f32 * 0.6).sin().max(0.0);
                    let alpha = if dot < left { 255 } else { 60 };
                    let x = rect.center().x + (dot as f32 - 1.0) * 24.0;
                    painter.circle_filled(pos2(x, rect.center().y), 4.5 + 1.5 * pulse, ink(alpha));
                }
            }
        }
        if ui.interact(rect, ui.scope_id().with((key, "seek")), Sense::click()).clicked() {
            // A click repeats the line.
            if let Some(i) = active {
                self.seek(lyrics.lines[i].0);
            }
        }
        // The slide and the fill need smooth frames.
        if !state.paused || t < 1.0 {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        }
        true
    }

    fn karaoke_lines(&mut self, ui: &mut Ui, full: Rect, state: &State) {
        if let Some(t) = self.current.clone() {
            let cover = Rect::from_min_size(pos2(full.left() + 90.0, full.top() + 16.0), vec2(40.0, 40.0));
            self.cover(ui, cover, t.art.as_deref(), CornerRadius::same(8));
            crate::brand::badge(ui.painter(), cover, t.source);
            line(ui.painter(), pos2(cover.right() + 12.0, cover.top() + 12.0), &t.title, label(11.0), fg(), 320.0);
            line(ui.painter(), pos2(cover.right() + 12.0, cover.top() + 29.0), &t.artist, FontId::proportional(9.5), muted(), 320.0);
        }
        let area = Rect::from_center_size(
            pos2(full.center().x, full.center().y - 20.0),
            vec2((full.width() - 160.0).min(900.0), full.height() * 0.55),
        );
        let size = (full.width() / 28.0).clamp(30.0, 52.0);
        if !self.one_line(ui, area, "full", size) {
            centred(ui.painter(), area.center(), tr("Для этого трека нет синхронного текста"), label(14.0), muted(), 0.0);
        }
        let strip = Rect::from_center_size(pos2(full.center().x, full.bottom() - 52.0), vec2(900.0_f32.min(full.width()), 90.0));
        self.transport(ui, strip, state);
    }

    /// The lyrics page in the window: the whole text, the sung line marked.
    pub fn lyrics_page(&mut self, ui: &mut Ui) {
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, Sense::hover());
        let art = self.current.as_ref().and_then(|t| t.art.clone());
        let clip = ui.clip_rect();
        ui.set_clip_rect(full.intersect(clip));
        self.backdrop(ui, full, art.as_deref());

        let close = Rect::from_center_size(pos2(full.right() - 34.0, full.top() + 34.0), vec2(32.0, 32.0));
        ui.painter().circle(close.center(), 16.0, Color32::from_black_alpha(90), Stroke::new(1.0, bd2()));
        if icon_button(ui, close, "close-lyrics", Icon::Close, 12.0, fg()) {
            self.back();
        }
        if let Some(t) = self.current.clone() {
            let edit = Rect::from_min_size(pos2(full.right() - 176.0, full.top() + 23.0), vec2(114.0, 22.0));
            let mut slot = ui.new_child(egui::UiBuilder::new().max_rect(edit));
            if chip(&mut slot, tr("Редактор LRC"), false) {
                self.open_author(t.clone());
            }
            let cover = Rect::from_min_size(pos2(full.left() + 24.0, full.top() + 14.0), vec2(40.0, 40.0));
            self.cover(ui, cover, t.art.as_deref(), CornerRadius::same(8));
            crate::brand::badge(ui.painter(), cover, t.source);
            let left = cover.right() + 12.0;
            line(ui.painter(), pos2(left, cover.top() + 12.0), &t.title, label(11.0), fg(), full.width() - 270.0);
            line(ui.painter(), pos2(left, cover.top() + 29.0), &t.artist, FontId::proportional(9.5), muted(), full.width() - 270.0);
        }

        let column = (full.width() - 40.0).min(760.0);
        let body = Rect::from_min_max(
            pos2(full.center().x - column / 2.0, full.top() + 68.0),
            pos2(full.center().x + column / 2.0, full.bottom()),
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
        self.lyrics_lines(&mut child, "page", &Lines::page((full.width() / 36.0).clamp(16.0, 24.0)));
        ui.set_clip_rect(clip);
    }

    /// The lyrics card of the track panel, in the colour of the cover.
    fn lyrics_card(&mut self, ui: &mut Ui, track: &Track, playing: bool) {
        let tint = track.art.as_ref().and_then(|u| self.art.tint(ui.ctx(), u))
            .map_or(Color32::from_rgb(112, 108, 130), card_colour);
        let source = match if playing { &self.lyrics } else { &self.panel_lyrics } {
            Load::Ready(l) => Some(l.source),
            _ => None,
        };
        ui.add_space(18.0);
        egui::Frame::new()
            // A little see-through.
            .fill(Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), 205))
            .corner_radius(16)
            .inner_margin(egui::Margin { left: 16, right: 14, top: 12, bottom: 12 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                let end = line(ui.painter(), head.left_center(), tr("Текст"), label(12.0), Color32::WHITE, 90.0);
                if let Some(source) = source {
                    let at = pos2(head.left() + end + 12.0, head.center().y);
                    line(ui.painter(), at, source, FontId::proportional(7.5), Color32::from_white_alpha(150), 90.0);
                }
                if playing && source.is_some() {
                    let open = Rect::from_center_size(pos2(head.right() - 15.0, head.center().y), vec2(30.0, 30.0));
                    let res = ui.interact(open, ui.scope_id().with("open-karaoke"), Sense::click());
                    ui.painter().circle_filled(open.center(), 15.0, Color32::from_black_alpha(if res.hovered() { 130 } else { 75 }));
                    icons::paint(ui.painter(), open.center(), Icon::Full, 12.0, Color32::WHITE);
                    if res.clicked() {
                        self.open(View::Lyrics);
                    }
                }
                ui.add_space(8.0);
                let height = 250.0;
                let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
                child.set_clip_rect(area.intersect(ui.clip_rect()));
                self.lyrics_lines(&mut child, if playing { "panel" } else { "panel-preview" }, &Lines::card(height));
            });
    }

    pub fn equaliser(&mut self, ctx: &egui::Context) {
        if !self.eq_open {
            return;
        }
        let screen = ctx.content_rect();
        let origin = pos2(screen.right() - 452.0, screen.bottom() - 90.0 - 330.0);
        let mut changed = false;
        let mut released = false;
        let window = egui::Area::new(egui::Id::unique("equaliser")).order(egui::Order::Foreground).fixed_pos(origin).show(ctx, |ui| {
            egui::Frame::new()
                .fill(s1())
                .stroke(Stroke::new(1.0, bd2()))
                .corner_radius(10)
                .inner_margin(14)
                .show(ui, |ui| {
                    ui.set_width(412.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(tr("ЭКВАЛАЙЗЕР")).font(label(10.0)));
                        ui.add_space(190.0);
                        if chip(ui, tr("Bypass"), self.config.eq_bypass) {
                            self.config.eq_bypass = !self.config.eq_bypass;
                            changed = true;
                            released = true;
                        }
                        if chip(ui, "×", false) {
                            self.eq_open = false;
                        }
                    });
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
                        for (name, values) in eq::PRESETS {
                            if chip(ui, tr(name), self.config.eq == values) {
                                self.config.eq = values;
                                changed = true;
                                released = true;
                            }
                        }
                    });
                    ui.add_space(10.0);

                    let (area, _) = ui.allocate_exact_size(vec2(412.0, 150.0), Sense::hover());
                    let step = area.width() / 10.0;
                    let y_of = |gain: f32| area.center().y - 8.0 - gain / 12.0 * 56.0;
                    for (i, (_, name)) in eq::BANDS.iter().enumerate() {
                        let x = area.left() + step * (i as f32 + 0.5);
                        let slot = Rect::from_min_max(pos2(x - step / 2.0, y_of(12.0) - 6.0), pos2(x + step / 2.0, y_of(-12.0) + 6.0));
                        let res = ui.interact(slot, ui.scope_id().with(i), Sense::click_and_drag());
                        if let Some(p) = res.interact_pointer_pos() {
                            let gain = ((area.center().y - 8.0 - p.y) / 56.0 * 12.0).clamp(-12.0, 12.0);
                            let gain = (gain * 2.0).round() / 2.0;
                            if self.config.eq[i] != gain {
                                self.config.eq[i] = gain;
                                changed = true;
                            }
                        }
                        released |= res.drag_stopped() || res.clicked();
                        ui.painter().vline(x, y_of(12.0)..=y_of(-12.0), Stroke::new(2.0, s4()));
                        ui.painter().circle_filled(pos2(x, y_of(self.config.eq[i])), 5.0, fg());
                        centred(ui.painter(), pos2(x, area.bottom() - 6.0), name, FontId::proportional(8.0), muted(), 0.0);
                    }
                    let curve = (0..10).map(|i| pos2(area.left() + step * (i as f32 + 0.5), y_of(self.config.eq[i]))).collect();
                    ui.painter().add(egui::Shape::line(curve, Stroke::new(1.0, ink(90))));
                    ui.painter().rect_stroke(area, 6.0, Stroke::new(1.0, bd()), StrokeKind::Outside);

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if chip(ui, tr("↺ Сбросить"), false) {
                            self.config.eq = [0.0; 10];
                            self.config.preamp = 0.0;
                            changed = true;
                            released = true;
                        }
                        ui.add_space(12.0);
                        ui.label(RichText::new(tr("Preamp")).size(9.0).color(muted()));
                        let res = ui.add(egui::Slider::new(&mut self.config.preamp, -12.0..=12.0).step_by(0.5).suffix(" dB"));
                        changed |= res.changed();
                        released |= res.drag_stopped();
                    });
                    ui.label(RichText::new(tr("Эквалайзер для Яндекс Музыки, SoundCloud и YouTube")).size(8.0).color(faint()));
                });
        });
        // A click beside the window or Esc closes it; the player bar keeps its own button.
        let outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer.interact_pos().is_some_and(|p| !window.response.rect.contains(p) && p.y < screen.bottom() - 90.0)
        });
        if outside || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.eq_open = false;
        }
        // The filter chain is rebuilt once the slider is let go, to avoid stutter.
        if released {
            self.apply_eq();
            self.save_config();
        } else if changed {
            ctx.request_repaint();
        }
    }
}

/// How a list of lyric lines looks.
pub struct Lines {
    size: f32,
    gap: f32,
    height: f32,
    current: Color32,
    past: Color32,
    next: Color32,
    /// A soft plate and a bar behind the sung line.
    marker: bool,
}

impl Lines {
    fn page(size: f32) -> Self {
        Lines { size, gap: 2.0, height: f32::INFINITY, current: fg(), past: ink(80), next: ink(150), marker: true }
    }

    /// White for what has sounded, dark for what is still to come.
    fn card(height: f32) -> Self {
        Lines {
            size: 15.0,
            gap: 11.0,
            height,
            current: Color32::WHITE,
            past: Color32::from_white_alpha(215),
            next: Color32::from_black_alpha(215),
            marker: false,
        }
    }
}

/// A middle tone of the cover, so both white and black text read on it.
fn card_colour(c: Color32) -> Color32 {
    let [r, g, b] = [c.r() as f32, c.g() as f32, c.b() as f32];
    let light = (0.3 * r + 0.59 * g + 0.11 * b).max(12.0);
    let scale = |v: f32| ((v * 0.85 + light * 0.15) * 112.0 / light).clamp(30.0, 215.0) as u8;
    Color32::from_rgb(scale(r), scale(g), scale(b))
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(16.0);
    ui.label(RichText::new(title).size(7.5).color(g5()));
    ui.add_space(8.0);
}

fn stats_strip(ui: &mut Ui, stats: &[(String, &'static str)]) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
    let p = ui.painter();
    p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, bd()));
    p.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, bd()));
    let width = rect.width() / stats.len() as f32;
    for (i, (value, name)) in stats.iter().enumerate() {
        let x = rect.left() + width * (i as f32 + 0.5);
        centred(p, pos2(x, rect.center().y - 7.0), value, label(11.0), soft(), 0.0);
        centred(p, pos2(x, rect.center().y + 10.0), &tr(name).to_uppercase(), FontId::proportional(7.0), g5(), 0.7);
        if i > 0 {
            p.vline(rect.left() + width * i as f32, (rect.top() + 10.0)..=(rect.bottom() - 10.0), Stroke::new(1.0, bd()));
        }
    }
}

/// The bright copy of a line, revealed row by row up to `progress`.
fn sweep(p: &egui::Painter, origin: egui::Pos2, galley: &std::sync::Arc<egui::Galley>, progress: f32, color: Color32) {
    let total: f32 = galley.rows.iter().map(|r| r.rect().width()).sum();
    let mut left = total * progress;
    for row in &galley.rows {
        let rect = row.rect().translate(origin.to_vec2());
        let shown = left.clamp(0.0, rect.width());
        if shown <= 0.0 {
            break;
        }
        let clip = Rect::from_min_max(rect.min - vec2(2.0, 4.0), pos2(rect.left() + shown, rect.bottom() + 4.0));
        p.with_clip_rect(clip.intersect(p.clip_rect())).galley_with_override_text_color(origin, galley.clone(), color);
        left -= rect.width();
    }
}

fn vertical(p: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(mesh);
}

/// The lower part of the cover melts into the panel.
fn fade_into(p: &egui::Painter, art: Rect, to: Color32) {
    let top = art.top() + art.height() * 0.55;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(pos2(art.left(), top), Color32::TRANSPARENT);
    mesh.colored_vertex(pos2(art.right(), top), Color32::TRANSPARENT);
    // One point past the picture, so that no bright edge is left under the fade.
    mesh.colored_vertex(art.right_bottom() + vec2(0.0, 1.0), to);
    mesh.colored_vertex(art.left_bottom() + vec2(0.0, 1.0), to);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(mesh);
}
