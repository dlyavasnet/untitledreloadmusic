//! The right click menu of a track.

use crate::{
    app::{App, View},
    download::{self, Format},
    icons::{self, Icon},
    model::{Source, Track},
    theme::{bd, bd2, bold, faint, fg, label, muted, s1, s2, s3, soft},
    views::line,
};
use crate::i18n::tr;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

const WIDTH: f32 = 248.0;

fn item(ui: &mut Ui, icon: Icon, name: &str) -> bool {
    item_with(ui, name, true, |ui, at| {
        icons::paint(ui.painter(), at, icon, 12.0, muted());
    })
}

fn item_with(ui: &mut Ui, name: &str, enabled: bool, icon: impl FnOnce(&Ui, egui::Pos2)) -> bool {
    let (row, res) = ui.allocate_exact_size(vec2(WIDTH, 30.0), Sense::click());
    if enabled && res.hovered() {
        ui.painter().rect_filled(row, 8.0, s3());
    }
    let tint = if !enabled { muted() } else if res.hovered() { fg() } else { soft() };
    icon(ui, pos2(row.left() + 17.0, row.center().y));
    ui.painter().text(pos2(row.left() + 36.0, row.center().y), Align2::LEFT_CENTER, name, FontId::proportional(10.5), tint);
    let clicked = enabled && res.clicked();
    if clicked {
        ui.close();
    }
    clicked
}

fn divider(ui: &mut Ui) {
    let (row, _) = ui.allocate_exact_size(vec2(WIDTH, 9.0), Sense::hover());
    ui.painter().hline(row.left() + 8.0..=row.right() - 8.0, row.center().y, Stroke::new(1.0, bd()));
}

fn menu_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(s1())
        .stroke(Stroke::new(1.0, bd2()))
        .corner_radius(14)
        .inner_margin(6)
        .shadow(egui::epaint::Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(150) })
}

impl App {
    pub fn like_context(&mut self, res: &Response, track: &Track) {
        egui::Popup::context_menu(res).width(WIDTH).frame(menu_frame()).show(|ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            self.local_like_item(ui, track);
            divider(ui);
            self.service_like_items(ui, track);
        });
    }

    fn local_like_item(&mut self, ui: &mut Ui, track: &Track) {
        let (heart, label) = if self.is_favorite(track) {
            (Icon::HeartFilled, tr("Убрать лайк в Untitled"))
        } else {
            (Icon::Heart, tr("Поставить лайк в Untitled"))
        };
        if item(ui, heart, label) {
            self.like(track.clone());
        }
    }

    fn service_like_items(&mut self, ui: &mut Ui, track: &Track) {
        for source in [Source::Spotify, Source::Yandex, Source::SoundCloud] {
            if !self.enabled(source) {
                continue;
            }
            let connected = match source {
                Source::Spotify => crate::spotify_web_auth::library_connected(),
                _ => crate::sources::signed_in(source, &self.config),
            };
            let busy = self.pending_likes.contains(&source) || self.signing_in.contains(&source);
            let prefix = if busy {
                tr("Ждём ответ от")
            } else if source == Source::Spotify && !connected && crate::spotify_web_auth::signed_in() {
                tr("Разрешить лайки в")
            } else if !connected {
                tr("Войти в")
            } else if self.remote_like(track, source).is_some() {
                tr("Снять лайк в")
            } else {
                tr("Поставить лайк в")
            };
            if item_with(ui, &format!("{prefix} {}", tr(source.name())), !busy, |ui, at| {
                crate::brand::mark(ui.painter(), at, source, 15.0, busy);
            }) {
                if connected {
                    self.set_remote_like(track.clone(), source);
                } else {
                    self.sign_in(source);
                }
            }
        }
    }

    /// Opens the menu of `track` on a right click on `res`.
    pub fn track_context(&mut self, res: &Response, track: &Track) {
        let popup = egui::Popup::context_menu(res);
        self.track_popup(popup, track);
    }

    /// The same menu under a button.
    pub fn track_button_menu(&mut self, res: &Response, track: &Track) {
        let popup = egui::Popup::menu(res);
        self.track_popup(popup, track);
    }

    fn track_popup(&mut self, popup: egui::Popup<'_>, track: &Track) {
        popup.width(WIDTH).frame(menu_frame()).show(|ui| self.track_menu(ui, track));
    }

    fn track_menu(&mut self, ui: &mut Ui, track: &Track) {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

        let (head, _) = ui.allocate_exact_size(vec2(WIDTH, 48.0), Sense::hover());
        let art = Rect::from_min_size(head.min + vec2(6.0, 5.0), vec2(38.0, 38.0));
        self.cover(ui, art, track.art.as_deref(), CornerRadius::same(7));
        let left = art.right() + 10.0;
        line(ui.painter(), pos2(left, head.top() + 17.0), &track.title, bold(10.5), fg(), head.right() - left - 6.0);
        line(ui.painter(), pos2(left, head.top() + 33.0), &track.artist, FontId::proportional(9.0), muted(), head.right() - left - 6.0);
        divider(ui);

        if item(ui, Icon::Next, tr("Играть следующим")) {
            self.play_next(track.clone());
        }
        if item(ui, Icon::Queue, tr("Добавить в очередь")) {
            self.enqueue(track.clone());
        }
        self.local_like_item(ui, track);
        if self.vibe_disliked(track) && item(ui, Icon::Dislike, tr("Снова предлагать в Вайбе")) {
            self.allow_in_vibe(track);
        }
        ui.menu_button(tr("Лайки на площадках"), |ui| self.service_like_items(ui, track));
        let queued = self.queue.iter().position(|t| t.same(track));
        if self.view == View::Queue && queued.is_some_and(|i| i != self.index) && item(ui, Icon::Close, tr("Убрать из очереди")) {
            let i = queued.unwrap_or_default();
            self.queue.remove(i);
            if i < self.index {
                self.index -= 1;
            }
        }
        divider(ui);

        if item(ui, Icon::Full, tr("Страница трека")) {
            self.open_track(vec![track.clone()], 0, Default::default());
        }
        if item(ui, Icon::Info, tr("О треке")) {
            self.show_info(track.clone());
        }
        let artists = crate::names::split(&track.artist);
        for name in &artists {
            let text = if artists.len() == 1 { tr("Перейти к артисту").to_string() } else { name.to_string() };
            if item(ui, Icon::User, &text) {
                self.open_artist(track.source, name);
            }
        }
        if item(ui, Icon::Mic, tr("Редактор текста (LRC)")) {
            self.open_author(track.clone());
        }
        if item(ui, Icon::Link, tr("Копировать ссылку")) {
            ui.ctx().copy_text(crate::details::link(track));
        }
        divider(ui);

        let (title, _) = ui.allocate_exact_size(vec2(WIDTH, 22.0), Sense::hover());
        icons::paint(ui.painter(), pos2(title.left() + 17.0, title.center().y), Icon::Download, 12.0, muted());
        ui.painter().text(pos2(title.left() + 36.0, title.center().y), Align2::LEFT_CENTER, tr("СКАЧАТЬ"), label(8.0), muted());
        let (row, _) = ui.allocate_exact_size(vec2(WIDTH, 36.0), Sense::hover());
        if !download::allowed(track.source) {
            ui.painter().text(pos2(row.left() + 36.0, row.center().y), Align2::LEFT_CENTER, tr("Spotify защищает треки"), FontId::proportional(9.0), faint());
            return;
        }
        let gap = 5.0;
        let width = (WIDTH - 12.0 - gap * 3.0) / 4.0;
        for (i, format) in Format::ALL.into_iter().enumerate() {
            let chip = Rect::from_min_size(pos2(row.left() + 6.0 + i as f32 * (width + gap), row.top() + 4.0), vec2(width, 26.0));
            let res = ui.interact(chip, ui.scope_id().with(("format", i)), Sense::click());
            let hover = res.hovered();
            ui.painter().rect(chip, 8.0, if hover { fg() } else { s2() }, Stroke::new(1.0, bd()), StrokeKind::Inside);
            let color = if hover { crate::theme::bg() } else { soft() };
            ui.painter().text(chip.center(), Align2::CENTER_CENTER, format.ext().to_uppercase(), bold(9.5), color);
            if res.clicked() {
                self.download(track.clone(), format);
                ui.close();
            }
        }
    }
}
