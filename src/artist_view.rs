//! The artist card: the SoundCloud banner, a round portrait, the monthly
//! audience on three services, the most played tracks, then everything there
//! is, in two shelves.

use crate::{
    app::{App, Load},
    artist::{Catalog, Release, day, listeners},
    brand,
    icons::{self, Icon},
    model::{Source, Track},
    theme::*,
    views::{chip, empty, fade_down, line, loading, txt},
};
use crate::i18n::tr;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Layout, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

const HEADER: f32 = 320.0;
const CARD: f32 = 160.0;

/// One tile of a shelf.
struct Tile<'a> {
    art: Option<&'a str>,
    title: &'a str,
    note: &'a str,
    release: &'a Release,
    source: Source,
}

impl App {
    pub(crate) fn artist_view(&mut self, ui: &mut Ui) {
        self.load_catalog();
        let Some(p) = &self.artist else { return };
        let (name, active, more) = (p.name.clone(), p.active, p.more);
        let side = p.side(active).cloned();
        let failed = p.sides.iter().find(|(s, _)| *s == active).and_then(|(_, l)| match l {
            Load::Failed(e) => Some(e.clone()),
            _ => None,
        });
        let catalog: Option<Result<Catalog, String>> = match p.catalogs.get(&active) {
            Some(Load::Ready(c)) => Some(Ok(c.clone())),
            Some(Load::Failed(e)) => Some(Err(e.clone())),
            _ => None,
        };
        egui::ScrollArea::vertical().id_salt(("artist", self.page)).auto_shrink(false).show(ui, |ui| {
            self.artist_header(ui, &name, active, side.as_ref().map(|s| s.tracks.as_slice()).unwrap_or_default());

            let Some(side) = &side else {
                match &failed {
                    Some(e) => empty(ui, e),
                    None => loading(ui),
                }
                return;
            };

            heading(ui, tr("Популярное"));
            let shown = if more { 10 } else { 5 };
            let top = &side.tracks[..side.tracks.len().min(shown)];
            if top.is_empty() {
                empty(ui, tr("Нет популярных треков"));
            }
            inset(ui, |ui| self.plain_rows(ui, top));
            if side.tracks.len() > 5 {
                inset(ui, |ui| {
                    ui.add_space(6.0);
                    let label = if more { tr("Свернуть") } else { tr("Показать ещё") };
                    if chip(ui, label, false) {
                        if let Some(p) = &mut self.artist {
                            p.more = !more;
                        }
                    }
                });
            }
            ui.add_space(28.0);

            match &catalog {
                None => loading(ui),
                Some(Err(e)) => empty(ui, e),
                Some(Ok(catalog)) => {
                    let tracks: Vec<Track> = catalog.tracks.iter().map(|i| i.track.clone()).collect();
                    let tiles: Vec<Tile> = catalog
                        .tracks
                        .iter()
                        .map(|i| Tile { art: i.track.art.as_deref(), title: &i.track.title, note: &i.track.artist, release: &i.release, source: active })
                        .collect();
                    match self.shelf(ui, tr("Синглы и треки"), &tiles) {
                        Some((i, true)) => self.play_list(tracks, i),
                        Some((i, false)) => self.open_track(tracks, i, catalog.tracks[i].release.clone()),
                        None => {}
                    }
                    let kind = if active == Source::SoundCloud { tr("Альбом") } else { tr("Релиз") };
                    let tiles: Vec<Tile> = catalog
                        .albums
                        .iter()
                        .map(|a| Tile { art: a.collection.art.as_deref(), title: &a.collection.title, note: kind, release: &a.release, source: active })
                        .collect();
                    if let Some((i, _)) = self.shelf(ui, tr("Альбомы"), &tiles) {
                        let record = &catalog.albums[i];
                        self.open_album(record.collection.clone(), record.release.clone());
                    }
                }
            }
            ui.add_space(30.0);
        });
    }

    fn artist_header(&mut self, ui: &mut Ui, name: &str, active: Source, top: &[Track]) {
        let Some(p) = &self.artist else { return };
        let banner = p.side(Source::SoundCloud).and_then(|s| s.banner.clone());
        let portrait = p.portraits().into_iter().find(|url| {
            let _ = self.art.get(ui.ctx(), url);
            !self.art.is_failed(url)
        }).map(str::to_owned);
        let title = p.side(active).map_or_else(|| name.to_string(), |s| s.name.clone());
        let stats: Vec<(Source, Option<String>)> = [Source::Yandex, Source::Spotify, Source::YouTube]
            .into_iter()
            .map(|source| {
                let text = match p.sides.iter().find(|(s, _)| *s == source) {
                    Some((_, Load::Loading)) => None,
                    Some((_, Load::Ready(side))) => {
                        Some(side.stat.map_or(tr("нет данных").into(), |(n, _)| listeners(n)))
                    }
                    _ => Some(tr("артиста нет").into()),
                };
                (source, text)
            })
            .collect();

        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER), Sense::hover());
        ui.painter().rect_filled(rect, 0.0, s3());
        let sharp = banner.as_deref().and_then(|u| self.art.get(ui.ctx(), u));
        let soft_one = sharp.is_none().then(|| portrait.as_deref().and_then(|u| self.art.blurred(ui.ctx(), u))).flatten();
        let picture = sharp.or(soft_one);
        let shown = crate::anim::follow(ui.ctx(), egui::Id::unique(("header", &banner, &portrait)), picture.is_some(), 0.5);
        if let Some(texture) = picture {
            // Fill the header with the middle of the picture.
            let size = texture.resolution_vec2();
            let scale = (rect.width() / size.x).max(rect.height() / size.y);
            let part = rect.size() / (size * scale);
            let uv = Rect::from_center_size(pos2(0.5, 0.5), part);
            ui.painter().image(texture.id(), rect, uv, Color32::from_gray(150).gamma_multiply(shown));
        }
        let shade = Rect::from_min_max(pos2(rect.left(), rect.top() + 60.0), rect.max);
        fade_down(ui.painter(), shade, 0, 240);

        let face = Rect::from_min_size(pos2(rect.left() + 22.0, rect.bottom() - 176.0), vec2(130.0, 130.0));
        self.cover(ui, face, portrait.as_deref(), CornerRadius::same(65));
        ui.painter().circle_stroke(face.center(), 65.0, Stroke::new(2.0, Color32::from_white_alpha(60)));

        let left = face.right() + 20.0;
        let white = Color32::WHITE;
        line(ui.painter(), pos2(left, face.top() + 6.0), &title.to_uppercase(), display(24.0), white, rect.right() - left - 20.0);

        // The monthly audience, one pill per service.
        for (i, (source, text)) in stats.iter().enumerate() {
            let y = face.top() + 34.0 + i as f32 * 27.0;
            let text = text.as_deref().unwrap_or("…");
            let wide = crate::views::width_of(ui.painter(), text, bold(10.0), 0.0);
            let pill = Rect::from_min_size(pos2(left, y), vec2(wide + 62.0, 23.0));
            ui.painter().rect_filled(pill, 11.5, Color32::from_black_alpha(130));
            brand::mark(ui.painter(), pos2(pill.left() + 13.0, pill.center().y), *source, 15.0, false);
            icons::paint(ui.painter(), pos2(pill.left() + 34.0, pill.center().y), Icon::User, 11.0, Color32::from_gray(200));
            txt(ui.painter(), pos2(pill.left() + 46.0, pill.center().y), text, bold(10.0), Color32::from_gray(225), 0.0);
        }

        // Play, shuffle and the choice of where the tracks come from.
        // Under the last pill, with room to spare.
        let row = face.top() + 138.0;
        let mut x = left;
        for (icon, shuffle) in [(Icon::Play, false), (Icon::Shuffle, true)] {
            let center = pos2(x + 15.0, row);
            let res = ui.interact(Rect::from_center_size(center, vec2(30.0, 30.0)), ui.scope_id().with(("go", shuffle)), Sense::click());
            let (fill, color) = if shuffle {
                (Color32::from_white_alpha(if res.hovered() { 70 } else { 35 }), white)
            } else {
                (Color32::from_gray(if res.hovered() { 210 } else { 255 }), Color32::BLACK)
            };
            ui.painter().circle_filled(center, 15.0, fill);
            icons::paint(ui.painter(), center, icon, 12.0, color);
            if res.clicked() && !top.is_empty() {
                if shuffle {
                    self.play_shuffled(top.to_vec());
                } else {
                    self.play_list(top.to_vec(), 0);
                }
            }
            x += 38.0;
        }
        x += 12.0;
        for source in Source::ALL {
            let center = pos2(x + 14.0, row);
            let res = ui.interact(Rect::from_center_size(center, vec2(28.0, 28.0)), ui.scope_id().with(("from", source)), Sense::click());
            let on = source == active;
            if on || res.hovered() {
                ui.painter().circle_filled(center, 14.0, Color32::from_white_alpha(if on { 55 } else { 25 }));
            }
            if on {
                ui.painter().circle_stroke(center, 14.0, Stroke::new(1.5, white));
            }
            brand::mark(ui.painter(), center, source, 18.0, !on && !res.hovered());
            if res.clicked() {
                if let Some(p) = &mut self.artist {
                    p.active = source;
                    p.more = false;
                }
            }
            x += 32.0;
        }
    }

    /// A row of tiles that scrolls sideways; returns the clicked one.
    fn shelf(&mut self, ui: &mut Ui, title: &str, tiles: &[Tile]) -> Option<(usize, bool)> {
        if tiles.is_empty() {
            return None;
        }
        let height = 222.0;
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        txt(ui.painter(), pos2(head.left() + 18.0, head.top() + 8.0), &title.to_uppercase(), label(9.5), g8(), 1.71);
        ui.painter().text(pos2(head.right() - 18.0, head.top() + 8.0), Align2::RIGHT_CENTER, tiles.len(), FontId::proportional(9.0), muted());
        let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let inner = strip.shrink2(vec2(18.0, 0.0));
        let offset = self.glide(ui, title);
        let mut picked = None;
        let output = ui
            .scope_builder(egui::UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Min)), |ui| {
                let mut area = egui::ScrollArea::horizontal()
                    .id_salt((title, self.page))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
                if let Some(x) = offset {
                    area = area.horizontal_scroll_offset(x);
                }
                area.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let shelf = format!("{title}-{:?}-{}", tiles[0].source, tiles[0].title);
                        for (i, tile) in tiles.iter().enumerate() {
                            self.entrance = crate::anim::arrive(ui.ctx(), &shelf, i);
                            if let Some(play) = self.tile(ui, tile, height) {
                                picked = Some((i, play));
                            }
                        }
                    });
                })
            })
            .inner;
        self.shelf_arrows(ui, title, inner, output.state.clamped_offset().x, output.content_size.x);
        ui.add_space(26.0);
        picked
    }

    /// `Some(true)` when the play button on the cover was clicked.
    fn tile(&mut self, ui: &mut Ui, tile: &Tile, height: f32) -> Option<bool> {
        let (rect, res) = ui.allocate_exact_size(vec2(CARD, height - 4.0), Sense::click());
        let entrance = std::mem::replace(&mut self.entrance, 1.0);
        if !ui.is_rect_visible(rect) {
            return None;
        }
        let hovered = res.hovered();
        let lift = crate::anim::follow(ui.ctx(), res.id, hovered, 0.18);
        let rect = rect.translate(vec2(46.0 * (1.0 - entrance), -5.0 * lift));
        let before = ui.opacity();
        ui.multiply_opacity(entrance);
        ui.painter().rect(rect, 10.0, if hovered { s3() } else { s2() }, Stroke::new(1.0, if hovered { bd2() } else { bd() }), StrokeKind::Inside);
        let cover = Rect::from_min_size(rect.min + vec2(1.0, 1.0), vec2(CARD - 2.0, CARD - 2.0));
        {
            let clip = ui.clip_rect();
            ui.set_clip_rect(cover.intersect(clip));
            self.cover(ui, cover.expand(7.0 * lift), tile.art, CornerRadius { nw: 9, ne: 9, sw: 0, se: 0 });
            ui.set_clip_rect(clip);
        }
        brand::badge(ui.painter(), cover.shrink(5.0), tile.source);
        if lift > 0.0 {
            let pop = 0.6 + 0.4 * lift;
            ui.painter().circle_filled(cover.center(), 21.0 * pop, Color32::from_black_alpha((150.0 * lift) as u8));
            icons::paint(ui.painter(), cover.center(), Icon::Play, 20.0 * pop, Color32::from_white_alpha((255.0 * lift) as u8));
        }
        let (left, width) = (rect.left() + 10.0, CARD - 20.0);
        let mut y = cover.bottom() + 14.0;
        line(ui.painter(), pos2(left, y), tile.title, bold(10.0), soft(), width);
        y += 15.0;
        line(ui.painter(), pos2(left, y), tile.note, FontId::proportional(8.5), muted(), width);
        y += 17.0;
        ui.painter().hline(left..=left + width, y - 7.0, Stroke::new(1.0, bd()));
        line(ui.painter(), pos2(left, y + 2.0), &day(&tile.release.date), bold(8.5), fg(), width);
        ui.set_opacity(before);
        res.clicked().then(|| res.interact_pointer_pos().is_some_and(|p| p.distance(cover.center()) <= 24.0))
    }
}

fn heading(ui: &mut Ui, title: &str) {
    ui.add_space(18.0);
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    txt(ui.painter(), pos2(head.left() + 18.0, head.top() + 8.0), &title.to_uppercase(), label(9.5), g8(), 1.71);
}

fn inset(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    egui::Frame::new().inner_margin(egui::Margin::symmetric(18, 0)).show(ui, contents);
}
