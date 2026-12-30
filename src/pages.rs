//! The page of a single track and of an album: the cover, the actions, and at
//! the bottom when it came out, on which label, or what its author wrote.

use crate::{
    app::{App, Load, View},
    artist::{Release, day},
    brand,
    icons::{self, Icon},
    model::{Collection, Source, Track},
    theme::*,
    views::{line, time, txt},
};
use crate::i18n::tr;
use eframe::egui::{self, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

pub struct TrackPage {
    pub track: Track,
    release: Load<Release>,
    /// What it was opened from, so that playing goes on from there.
    list: Vec<Track>,
    index: usize,
}

pub struct AlbumPage {
    key: String,
    release: Release,
    /// The label was already asked for.
    asked: bool,
}

/// Whether there is still something to look up.
fn thin(release: &Release) -> bool {
    release.date.is_empty() || (release.label.is_empty() && release.about.is_empty())
}

fn fill(into: &mut Release, from: Release) {
    for (old, new) in [(&mut into.date, from.date), (&mut into.label, from.label), (&mut into.about, from.about)] {
        if old.len() < new.len() {
            *old = new;
        }
    }
}

impl App {
    pub fn open_track(&mut self, list: Vec<Track>, index: usize, release: Release) {
        let Some(track) = list.get(index).cloned() else { return };
        let ask = thin(&release);
        self.track_page = Some(TrackPage {
            track: track.clone(),
            release: if ask && release.date.is_empty() { Load::Loading } else { Load::Ready(release.clone()) },
            list,
            index,
        });
        self.page += 1;
        self.open(View::Track);
        if !ask {
            return;
        }
        let config = self.config.clone();
        self.task(move || {
            let found = crate::details::release(&track, &config);
            Box::new(move |app| {
                if let Some(page) = app.track_page.as_mut().filter(|p| p.track.same(&track)) {
                    let mut known = release;
                    match found {
                        Ok(found) => {
                            fill(&mut known, found);
                            page.release = Load::Ready(known);
                        }
                        Err(e) if known.date.is_empty() => page.release = Load::Failed(e),
                        Err(_) => page.release = Load::Ready(known),
                    }
                }
            })
        });
    }

    pub fn open_album(&mut self, album: Collection, release: Release) {
        self.album_page = Some(AlbumPage { key: crate::cache::key(&album), release, asked: false });
        self.open_collection(album);
    }

    /// The release of the shown collection, if it is an album. A label the
    /// service did not name with the album is looked up on its first track.
    pub(crate) fn album_release(&mut self, album: &Collection, tracks: &[Track]) -> Option<Release> {
        let key = crate::cache::key(album);
        // Albums opened from the home page or a search get the same footer.
        let named = album.id.starts_with("album:") || album.id.starts_with("spotify:album:");
        if named && self.album_page.as_ref().is_none_or(|p| p.key != key) {
            self.album_page = Some(AlbumPage { key: key.clone(), release: Release::default(), asked: false });
        }
        let page = self.album_page.as_mut().filter(|p| p.key == key)?;
        if !page.asked && page.release.label.is_empty() && album.source != Source::SoundCloud {
            if let Some(first) = tracks.first().cloned() {
                page.asked = true;
                let config = self.config.clone();
                self.task(move || {
                    let found = crate::details::release(&first, &config);
                    Box::new(move |app| {
                        if let (Some(page), Ok(found)) = (app.album_page.as_mut().filter(|p| p.key == key), found) {
                            fill(&mut page.release, Release { about: String::new(), ..found });
                        }
                    })
                });
            }
        }
        self.album_page.as_ref().map(|p| p.release.clone())
    }

    pub(crate) fn track_view(&mut self, ui: &mut Ui) {
        let Some(page) = &self.track_page else { return };
        let (track, list, index) = (page.track.clone(), page.list.clone(), page.index);
        let release = match &page.release {
            Load::Loading => None,
            Load::Ready(r) => Some(Ok(r.clone())),
            Load::Failed(e) => Some(Err(e.clone())),
        };
        egui::ScrollArea::vertical().id_salt(("track-page", self.page)).auto_shrink(false).show(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 270.0), Sense::hover());
            ui.painter().rect_filled(rect, 0.0, s3());
            let soft_art = track.art.as_deref().and_then(|u| self.art.blurred(ui.ctx(), u));
            let shown = crate::anim::follow(ui.ctx(), egui::Id::unique(("backdrop", &track.art)), soft_art.is_some(), 0.5);
            if let Some(texture) = soft_art {
                let h = rect.height() / rect.width() / 2.0;
                let uv = Rect::from_min_max(pos2(0.0, 0.5 - h), pos2(1.0, 0.5 + h));
                ui.painter().image(texture.id(), rect, uv, Color32::from_gray(110).gamma_multiply(shown));
            }
            crate::views::fade_down(ui.painter(), rect, 0, 235);
            let cover = Rect::from_min_size(pos2(rect.left() + 22.0, rect.bottom() - 212.0), vec2(190.0, 190.0));
            self.cover(ui, cover, track.art.as_deref(), CornerRadius::same(12));

            let left = cover.right() + 22.0;
            let width = rect.right() - left - 20.0;
            brand::mark(ui.painter(), pos2(left + 8.0, cover.top() + 40.0), track.source, 16.0, false);
            let kind = trf!("ТРЕК  ·  {}", time(track.duration));
            txt(ui.painter(), pos2(left + 24.0, cover.top() + 40.0), &kind, FontId::proportional(9.0), Color32::from_gray(190), 1.2);
            line(ui.painter(), pos2(left, cover.top() + 74.0), &track.title, display(22.0), Color32::WHITE, width);
            let at = pos2(left, cover.top() + 106.0);
            let (name, _) = crate::names::links(ui, at, &track.artist, FontId::proportional(11.0), Color32::from_gray(200), width, "track-page");
            if let Some(name) = name {
                self.open_artist(track.source, &name);
            }

            let row = cover.bottom() - 18.0;
            let playing = self.current.as_ref().is_some_and(|c| c.same(&track));
            let paused = self.player.snapshot().paused;
            let play = Rect::from_center_size(pos2(left + 19.0, row), vec2(38.0, 38.0));
            let res = ui.interact(play, ui.scope_id().with("track-play"), Sense::click());
            ui.painter().circle_filled(play.center(), 19.0, Color32::from_gray(if res.hovered() { 210 } else { 255 }));
            let icon = if playing && !paused { Icon::Pause } else { Icon::Play };
            icons::paint(ui.painter(), play.center(), icon, 15.0, Color32::BLACK);
            if res.clicked() {
                if playing { self.toggle() } else { self.play_list(list.clone(), index) }
            }
            let like = Rect::from_center_size(pos2(left + 66.0, row), vec2(32.0, 32.0));
            let liked = self.is_favorite(&track);
            let heart = if liked { Icon::HeartFilled } else { Icon::Heart };
            let response = crate::views::icon_response(ui, like, "track-like", heart, 15.0, Color32::WHITE);
            self.like_context(&response, &track);
            if response.clicked() {
                self.like(track.clone());
            }
            let dots = Rect::from_center_size(pos2(left + 106.0, row), vec2(32.0, 32.0));
            let res = ui.interact(dots, ui.scope_id().with("track-dots"), Sense::click());
            if res.hovered() {
                ui.painter().circle_filled(dots.center(), 16.0, Color32::from_white_alpha(30));
            }
            for dx in [-6.0, 0.0, 6.0] {
                ui.painter().circle_filled(dots.center() + vec2(dx, 0.0), 2.0, Color32::WHITE);
            }
            self.track_button_menu(&res, &track);

            crate::views::page(ui, |ui| self.plain_rows(ui, std::slice::from_ref(&track)));
            footer(ui, release.as_ref());
        });
    }
}

/// «Дата выхода», «Лейбл» and «Описание» under a track or an album.
pub(crate) fn footer(ui: &mut Ui, release: Option<&Result<Release, String>>) {
    ui.add_space(22.0);
    egui::Frame::new().inner_margin(egui::Margin::symmetric(22, 0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        match release {
            None => {
                ui.add(egui::Spinner::new().size(14.0).color(fg()));
            }
            Some(Err(e)) => {
                ui.label(RichText::new(crate::i18n::dynamic(e)).size(10.0).color(muted()));
            }
            Some(Ok(release)) => {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if !release.date.is_empty() {
                        fact(ui, tr("ДАТА ВЫХОДА"), &day(&release.date));
                    }
                    if !release.label.is_empty() {
                        fact(ui, tr("ЛЕЙБЛ"), &release.label);
                    }
                });
                if !release.about.is_empty() {
                    ui.add_space(18.0);
                    ui.label(RichText::new(tr("ОПИСАНИЕ")).font(label(8.5)).color(muted()));
                    ui.add_space(6.0);
                    egui::Frame::new().fill(s1()).stroke(Stroke::new(1.0, bd())).corner_radius(12).inner_margin(14).show(ui, |ui| {
                        ui.set_width(ui.available_width().min(720.0));
                        ui.add(egui::Label::new(RichText::new(&release.about).size(10.5).color(soft())).wrap().selectable(true));
                    });
                }
                if release.date.is_empty() && release.label.is_empty() && release.about.is_empty() {
                    ui.label(RichText::new(tr("Сервис не сообщает о выходе")).size(10.0).color(muted()));
                }
            }
        }
    });
    ui.add_space(30.0);
}

fn fact(ui: &mut Ui, name: &str, value: &str) {
    let wide = crate::views::width_of(ui.painter(), value, bold(11.0), 0.0);
    let (rect, _) = ui.allocate_exact_size(vec2(wide.clamp(120.0, 420.0) + 28.0, 52.0), Sense::hover());
    ui.painter().rect(rect, 12.0, s1(), Stroke::new(1.0, bd()), StrokeKind::Inside);
    txt(ui.painter(), pos2(rect.left() + 14.0, rect.top() + 16.0), name, label(8.0), muted(), 1.0);
    line(ui.painter(), pos2(rect.left() + 14.0, rect.top() + 35.0), value, bold(11.0), fg(), rect.width() - 28.0);
}

