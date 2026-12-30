//! «Режим автора», the LRCGET part of the design: paste a text, tap the lines
//! in time with the music, check the result and publish it to lrclib.net.

use crate::{
    app::{App, Load},
    download,
    http::{self, list, text},
    icons::{self, Icon},
    model::Track,
    theme::{bd, bd2, bg, bold, faint, fg, label, muted, s1, s2, s3, soft},
    views::{chip, line},
};
use crate::i18n::{dynamic, tr};
use eframe::egui::{self, Align2, Color32, FontId, Key, Modifiers, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const AGENT: &str = "UntitledReload/1.0";
const TABS: [&str; 4] = ["1 · Текст", "2 · Синхронизация", "3 · Превью", "4 · Публикация"];
const WIDTH: f32 = 640.0;
const BODY: f32 = 380.0;

/// A result of the LRCLIB search.
#[derive(Clone)]
pub struct Hit {
    title: String,
    artist: String,
    duration: f64,
    synced: String,
    plain: String,
}

pub struct Author {
    track: Track,
    tab: usize,
    text: String,
    /// (line, start in seconds once tapped).
    lines: Vec<(String, Option<f64>)>,
    cur: usize,
    undo: Vec<(usize, Option<f64>)>,
    /// Scroll the current line into view.
    follow: bool,
    search: bool,
    query: String,
    results: Option<Load<Vec<Hit>>>,
    title: String,
    artist: String,
    album: String,
    duration: String,
    status: String,
    publishing: bool,
}

impl Author {
    fn new(track: Track) -> Self {
        Author {
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: String::new(),
            duration: if track.duration > 0.0 { (track.duration.round() as u32).to_string() } else { String::new() },
            query: format!("{} {}", track.artist, track.title),
            track,
            tab: 0,
            text: String::new(),
            lines: Vec::new(),
            cur: 0,
            undo: Vec::new(),
            follow: false,
            search: false,
            results: None,
            status: String::new(),
            publishing: false,
        }
    }

    /// Fills the editor from an existing text, keeping its timing if it has one.
    fn fill(&mut self, synced: &str, plain: &str) {
        let timed = parse(synced);
        self.undo.clear();
        if timed.is_empty() {
            self.text = plain.trim().to_string();
            self.lines.clear();
            self.cur = 0;
            self.tab = 0;
        } else {
            self.text = timed.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>().join("\n");
            self.cur = timed.len();
            self.lines = timed;
            self.tab = 1;
        }
    }

    /// Splits the text into lines, keeping the times of unchanged ones.
    fn split(&mut self) {
        let old = std::mem::take(&mut self.lines);
        self.lines = self
            .text
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.is_empty())
            .enumerate()
            .map(|(i, l)| (l.to_string(), old.get(i).filter(|o| o.0 == l).and_then(|o| o.1)))
            .collect();
        self.cur = self.lines.iter().position(|l| l.1.is_none()).unwrap_or(self.lines.len());
        self.undo.clear();
        self.follow = true;
    }

    fn tap(&mut self, at: f64) {
        let Some(line) = self.lines.get_mut(self.cur) else { return };
        self.undo.push((self.cur, line.1));
        line.1 = Some(at);
        self.cur += 1;
        self.follow = true;
    }

    fn step_back(&mut self) {
        let Some((i, before)) = self.undo.pop() else { return };
        if let Some(line) = self.lines.get_mut(i) {
            line.1 = before;
            self.cur = i;
            self.follow = true;
        }
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(|l| l.1 = None);
        self.cur = 0;
        self.undo.clear();
        self.follow = true;
    }

    fn done(&self) -> usize {
        self.lines.iter().filter(|l| l.1.is_some()).count()
    }

    fn lrc(&self) -> String {
        self.lines
            .iter()
            .filter_map(|(text, at)| at.map(|at| format!("{}{text}", stamp(at))))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn stamp(seconds: f64) -> String {
    let all = (seconds.max(0.0) * 100.0).round() as u64;
    format!("[{:02}:{:02}.{:02}]", all / 6000, all / 100 % 60, all % 100)
}

fn parse(lrc: &str) -> Vec<(String, Option<f64>)> {
    lrc.lines()
        .filter_map(|l| {
            let (stamp, words) = l.strip_prefix('[')?.split_once(']')?;
            let (minutes, seconds) = stamp.split_once(':')?;
            let at = minutes.parse::<f64>().ok()? * 60.0 + seconds.parse::<f64>().ok()?;
            Some((words.trim().to_string(), Some(at)))
        })
        .filter(|l| !l.0.is_empty())
        .collect()
}

fn search(query: &str) -> http::Result<Vec<Hit>> {
    let req = http::agent().get("https://lrclib.net/api/search").header("User-Agent", AGENT).query("q", query);
    let answer = http::json(req.call(), "LRCLIB")?;
    Ok(list(&answer)
        .iter()
        .take(30)
        .map(|e| Hit {
            title: text(&e["trackName"]),
            artist: text(&e["artistName"]),
            duration: e["duration"].as_f64().unwrap_or(0.0),
            synced: text(&e["syncedLyrics"]),
            plain: text(&e["plainLyrics"]),
        })
        .collect())
}

/// LRCLIB asks for a proof of work: a number whose hash with the prefix is below the target.
fn solve(prefix: &str, target: &str) -> Option<u64> {
    let target: Vec<u8> = (0..target.len() / 2)
        .map(|i| u8::from_str_radix(target.get(i * 2..i * 2 + 2)?, 16).ok())
        .collect::<Option<_>>()?;
    if target.len() != 32 {
        return None;
    }
    let base = Sha256::new().chain_update(prefix.as_bytes());
    (0..2_000_000_000u64).find(|n| base.clone().chain_update(n.to_string().as_bytes()).finalize().as_slice() < target.as_slice())
}

fn publish(body: Value) -> http::Result<()> {
    let ask = http::agent().post("https://lrclib.net/api/request-challenge").header("User-Agent", AGENT);
    let challenge = http::json(ask.send_empty(), "LRCLIB")?;
    let prefix = text(&challenge["prefix"]);
    let nonce = solve(&prefix, &text(&challenge["target"])).ok_or("LRCLIB: не удалось решить задачу сервера")?;
    let mut answer = http::agent()
        .post("https://lrclib.net/api/publish")
        .header("User-Agent", AGENT)
        .header("X-Publish-Token", format!("{prefix}:{nonce}"))
        .send_json(body)
        .map_err(|e| format!("LRCLIB: нет связи ({e})"))?;
    match answer.status().as_u16() {
        201 => Ok(()),
        code => {
            let why = answer.body_mut().read_json::<Value>().map(|v| text(&v["message"])).unwrap_or_default();
            Err(format!("LRCLIB: ошибка {code} {why}"))
        }
    }
}

/// A text button of the editor; the primary one is filled.
fn button(ui: &mut Ui, name: &str, primary: bool) -> bool {
    let width = crate::views::width_of(ui.painter(), name, bold(10.0), 0.0) + 30.0;
    let (rect, res) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
    let hover = res.hovered() && ui.is_enabled();
    let fill = match (primary, hover) {
        (true, false) => fg(),
        (true, true) => soft(),
        (false, true) => s3(),
        (false, false) => s2(),
    };
    let color = if primary { bg() } else { fg() };
    let dim = if ui.is_enabled() { 1.0 } else { 0.4 };
    ui.painter().rect(rect, 15.0, fill.gamma_multiply(dim), Stroke::new(1.0, bd()), StrokeKind::Inside);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, name, bold(10.0), color.gamma_multiply(dim));
    res.clicked()
}

fn field(ui: &mut Ui, name: &str, value: &mut String) {
    ui.label(RichText::new(name).size(9.0).color(muted()));
    ui.add(egui::TextEdit::singleline(value).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 7)));
    ui.add_space(2.0);
}

impl App {
    pub fn open_author(&mut self, track: Track) {
        self.author = Some(Box::new(Author::new(track.clone())));
        // Start from the text that exists, unless the user has typed already.
        self.task(move || {
            let found = crate::lrclib::find(&track);
            Box::new(move |app: &mut App| {
                if let Some(a) = app.author.as_mut().filter(|a| a.track.same(&track) && a.text.is_empty()) {
                    let (synced, plain) = (found.synced.unwrap_or_default(), found.plain.unwrap_or_default());
                    if !synced.is_empty() || !plain.is_empty() {
                        a.fill(&synced, &plain);
                        a.status = "Подставлен текст из LRCLIB, можно поправить".into();
                    }
                }
            })
        });
    }

    fn author_playing(&self) -> bool {
        self.author.as_ref().is_some_and(|a| self.current.as_ref().is_some_and(|c| c.same(&a.track)))
    }

    /// Keys of the editor. `typing` means a text field has them.
    pub fn author_keys(&mut self, ctx: &egui::Context, typing: bool) {
        let position = self.player.snapshot().position;
        let playing = self.author_playing();
        let Some(a) = self.author.as_mut() else { return };
        if typing {
            return;
        }
        let key = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::Escape) {
            self.author = None;
            return;
        }
        if a.tab != 1 {
            return;
        }
        if key(Key::Space) | key(Key::Enter) {
            if playing {
                a.tap(position);
            } else {
                a.status = "Сначала нажми «Старт»".into();
            }
        }
        if key(Key::ArrowLeft) | key(Key::Backspace) {
            a.step_back();
        }
        if key(Key::R) {
            a.reset();
            if playing {
                self.seek(0.0);
            }
        }
    }

    fn author_start(&mut self) {
        if self.author_playing() {
            self.toggle();
        } else if let Some(track) = self.author.as_ref().map(|a| a.track.clone()) {
            self.play_list(vec![track], 0);
        }
    }

    pub fn author_window(&mut self, ctx: &egui::Context) {
        if self.author.is_none() {
            return;
        }
        let frame = egui::Frame::new().fill(s1()).stroke(Stroke::new(1.0, bd2())).corner_radius(18).inner_margin(20);
        let modal = egui::Modal::new(egui::Id::unique("author-window"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(170))
            .show(ctx, |ui| {
                ui.set_width(WIDTH);
                self.author_head(ui);
                ui.add_space(12.0);
                let Some(a) = self.author.as_mut() else { return };
                ui.horizontal(|ui| {
                    for (i, name) in TABS.iter().enumerate() {
                        if chip(ui, tr(name), !a.search && a.tab == i) {
                            if i > 0 && a.tab == 0 {
                                a.split();
                            }
                            if i == 3 && a.status.starts_with("Подставлен") {
                                a.status.clear();
                            }
                            a.tab = i;
                            a.search = false;
                            a.follow = true;
                        }
                    }
                });
                ui.add_space(12.0);
                ui.allocate_ui(vec2(WIDTH, BODY), |ui| {
                    ui.set_min_size(vec2(WIDTH, BODY));
                    match () {
                        _ if self.author.as_ref().is_some_and(|a| a.search) => self.author_search(ui),
                        _ => match self.author.as_ref().map_or(0, |a| a.tab) {
                            0 => self.author_text(ui),
                            1 => self.author_sync(ui),
                            2 => self.author_preview(ui),
                            _ => self.author_publish(ui),
                        },
                    }
                });
                if let Some(a) = self.author.as_ref() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(dynamic(&a.status)).size(9.0).color(muted()));
                }
            });
        // A stray click must not throw the work away: with a text typed in, only × and Esc close.
        let empty = self.author.as_ref().is_some_and(|a| a.text.is_empty());
        if modal.backdrop_response.clicked() && empty {
            self.author = None;
        }
    }

    fn author_head(&mut self, ui: &mut Ui) {
        let Some(track) = self.author.as_ref().map(|a| a.track.clone()) else { return };
        let (head, _) = ui.allocate_exact_size(vec2(WIDTH, 46.0), Sense::hover());
        let art = egui::Rect::from_min_size(head.min, vec2(46.0, 46.0));
        self.cover(ui, art, track.art.as_deref(), egui::CornerRadius::same(8));
        let left = art.right() + 12.0;
        line(ui.painter(), pos2(left, head.top() + 14.0), &track.title, label(12.0), fg(), WIDTH - 260.0);
        line(ui.painter(), pos2(left, head.top() + 33.0), &track.artist, FontId::proportional(9.5), muted(), WIDTH - 260.0);
        let close = egui::Rect::from_center_size(pos2(head.right() - 14.0, head.center().y), vec2(28.0, 28.0));
        let res = ui.interact(close, ui.scope_id().with("author-close"), Sense::click());
        if res.hovered() {
            ui.painter().circle_filled(close.center(), 14.0, s3());
        }
        icons::paint(ui.painter(), close.center(), Icon::Close, 11.0, fg());
        if res.clicked() {
            self.author = None;
            return;
        }
        let find = egui::Rect::from_center_size(pos2(head.right() - 94.0, head.center().y), vec2(110.0, 28.0));
        let mut right = ui.new_child(egui::UiBuilder::new().max_rect(find));
        if let Some(a) = self.author.as_mut() {
            if chip(&mut right, tr("Найти в LRCLIB"), a.search) {
                a.search = !a.search;
                if a.search && a.results.is_none() {
                    self.author_find();
                }
            }
        }
    }

    fn author_find(&mut self) {
        let Some(a) = self.author.as_mut() else { return };
        let query = a.query.trim().to_string();
        if query.is_empty() {
            return;
        }
        a.results = Some(Load::Loading);
        self.task(move || {
            let found = search(&query);
            Box::new(move |app: &mut App| {
                if let Some(a) = app.author.as_mut().filter(|a| a.query.trim() == query) {
                    a.results = Some(found.into());
                }
            })
        });
    }

    fn author_search(&mut self, ui: &mut Ui) {
        let mut go = false;
        let Some(a) = self.author.as_mut() else { return };
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut a.query).desired_width(WIDTH - 110.0).margin(egui::Margin::symmetric(10, 7));
            let res = ui.add(edit);
            go = res.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            go |= button(ui, tr("Искать"), true);
        });
        let mut picked = None;
        match &a.results {
            Some(Load::Loading) => {
                ui.label(RichText::new(tr("Ищем…")).size(10.0).color(muted()));
            }
            Some(Load::Failed(e)) => {
                ui.label(RichText::new(dynamic(e)).size(10.0).color(muted()));
            }
            Some(Load::Ready(hits)) if hits.is_empty() => {
                ui.label(RichText::new(tr("Ничего не найдено")).size(10.0).color(muted()));
            }
            Some(Load::Ready(hits)) => {
                egui::ScrollArea::vertical().id_salt("author-hits").auto_shrink([false, false]).show(ui, |ui| {
                    for hit in hits {
                        let (row, res) = ui.allocate_exact_size(vec2(WIDTH - 14.0, 40.0), Sense::click());
                        if res.hovered() {
                            ui.painter().rect_filled(row, 9.0, s2());
                        }
                        line(ui.painter(), pos2(row.left() + 10.0, row.top() + 13.0), &hit.title, bold(10.5), soft(), WIDTH - 190.0);
                        line(ui.painter(), pos2(row.left() + 10.0, row.top() + 29.0), &hit.artist, FontId::proportional(9.0), muted(), WIDTH - 190.0);
                        let kind = if !hit.synced.is_empty() { tr("с таймкодами") } else if !hit.plain.is_empty() { tr("текст") } else { tr("пусто") };
                        let note = format!("{kind}  ·  {}", crate::views::time(hit.duration));
                        ui.painter().text(pos2(row.right() - 10.0, row.center().y), Align2::RIGHT_CENTER, note, FontId::proportional(9.0), muted());
                        if res.clicked() {
                            picked = Some(hit.clone());
                        }
                    }
                });
            }
            None => {}
        }
        if let Some(hit) = picked {
            a.fill(&hit.synced, &hit.plain);
            a.search = false;
            a.follow = true;
            a.status = "Текст загружен".into();
        }
        if go {
            self.author_find();
        }
    }

    fn author_text(&mut self, ui: &mut Ui) {
        let Some(a) = self.author.as_mut() else { return };
        ui.label(RichText::new(tr("Вставь текст песни: каждая строка отдельно")).size(9.0).color(muted()));
        egui::ScrollArea::vertical().id_salt("author-text").max_height(BODY - 66.0).auto_shrink([false, false]).show(ui, |ui| {
            let edit = egui::TextEdit::multiline(&mut a.text).desired_width(f32::INFINITY).desired_rows(20).margin(10);
            ui.add(edit);
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let empty = a.text.trim().is_empty();
            ui.add_enabled_ui(!empty, |ui| {
                if button(ui, tr("Перейти к синхронизации →"), true) {
                    a.split();
                    a.tab = 1;
                }
            });
            if button(ui, tr("Очистить"), false) {
                a.text.clear();
                a.lines.clear();
                a.cur = 0;
                a.undo.clear();
            }
        });
    }

    fn author_sync(&mut self, ui: &mut Ui) {
        let state = self.player.snapshot();
        let playing = self.author_playing();
        let mut start = false;
        let mut restart = false;
        let Some(a) = self.author.as_mut() else { return };
        ui.horizontal(|ui| {
            let name = if !playing { tr("▶ Старт") } else if state.paused { tr("▶ Продолжить") } else { tr("⏸ Пауза") };
            start = button(ui, name, true);
            ui.add_enabled_ui(playing, |ui| {
                if button(ui, tr("Отметить строку"), false) {
                    a.tap(state.position);
                }
            });
            if button(ui, tr("← Отменить"), false) {
                a.step_back();
            }
            if button(ui, tr("↺ Сбросить"), false) {
                a.reset();
                restart = playing;
            }
            let clock = if playing { crate::views::time(state.position) } else { String::new() };
            ui.label(RichText::new(format!("{}/{}  {clock}", a.done(), a.lines.len())).size(10.0).color(muted()));
        });
        ui.add_space(6.0);
        let (bar, _) = ui.allocate_exact_size(vec2(WIDTH, 3.0), Sense::hover());
        ui.painter().rect_filled(bar, 2.0, s3());
        let part = a.done() as f32 / a.lines.len().max(1) as f32;
        ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, vec2(WIDTH * part, 3.0)), 2.0, fg());
        ui.add_space(4.0);
        ui.label(RichText::new(tr("Space или Enter — отметить  ·  ← — назад  ·  R — заново")).size(8.5).color(faint()));
        ui.add_space(4.0);
        egui::ScrollArea::vertical().id_salt("author-sync").max_height(BODY - 74.0).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let mut clear = None;
            for (i, (words, at)) in a.lines.iter().enumerate() {
                let (row, res) = ui.allocate_exact_size(vec2(WIDTH - 14.0, 30.0), Sense::click());
                let now = i == a.cur;
                if now || res.hovered() {
                    ui.painter().rect_filled(row, 8.0, if now { s3() } else { s2() });
                }
                if now && a.follow {
                    res.scroll_to_me(Some(egui::Align::Center));
                }
                let mid = row.center().y;
                ui.painter().text(pos2(row.left() + 10.0, mid), Align2::LEFT_CENTER, i + 1, FontId::proportional(8.5), faint());
                let time = at.map_or("—".to_string(), stamp);
                let tint = if at.is_some() { fg() } else { faint() };
                ui.painter().text(pos2(row.left() + 40.0, mid), Align2::LEFT_CENTER, time, FontId::proportional(9.0), tint);
                line(ui.painter(), pos2(row.left() + 122.0, mid), words, bold(10.5), if now { fg() } else { soft() }, WIDTH - 180.0);
                let cross = egui::Rect::from_center_size(pos2(row.right() - 16.0, mid), vec2(22.0, 22.0));
                if at.is_some() && ui.rect_contains_pointer(row) {
                    let x = ui.interact(cross, ui.scope_id().with(("untime", i)), Sense::click());
                    icons::paint(ui.painter(), cross.center(), Icon::Close, 8.0, if x.hovered() { fg() } else { muted() });
                    if x.clicked() {
                        clear = Some(i);
                    }
                }
                if res.clicked() {
                    a.cur = i;
                }
            }
            a.follow = false;
            if let Some(i) = clear {
                a.undo.push((i, a.lines[i].1));
                a.lines[i].1 = None;
                a.cur = i;
            }
        });
        if restart {
            self.seek(0.0);
        }
        if start {
            self.author_start();
        }
        if playing && !state.paused {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn author_preview(&mut self, ui: &mut Ui) {
        let state = self.player.snapshot();
        let playing = self.author_playing();
        let mut start = false;
        let mut restart = false;
        let Some(a) = self.author.as_mut() else { return };
        ui.horizontal(|ui| {
            let name = if playing && !state.paused { tr("⏸ Пауза") } else { tr("▶ Слушать") };
            start = button(ui, name, true);
            ui.add_enabled_ui(playing, |ui| restart = button(ui, tr("С начала"), false));
        });
        ui.add_space(8.0);
        let timed: Vec<(&str, f64)> = a.lines.iter().filter_map(|(t, at)| at.map(|at| (t.as_str(), at))).collect();
        let active = playing.then(|| timed.iter().rposition(|l| l.1 <= state.position + 0.2)).flatten();
        egui::ScrollArea::vertical().id_salt("author-preview").max_height(BODY - 40.0).auto_shrink([false, false]).show(ui, |ui| {
            if timed.is_empty() {
                ui.label(RichText::new(tr("Сначала отметь строки на вкладке «Синхронизация»")).size(10.0).color(muted()));
            }
            for (i, (words, _)) in timed.iter().enumerate() {
                let now = active == Some(i);
                let color = if now { fg() } else { faint() };
                let res = ui.add(egui::Label::new(RichText::new(*words).font(label(if now { 15.0 } else { 13.0 })).color(color)).wrap());
                if now {
                    res.scroll_to_me(Some(egui::Align::Center));
                }
            }
        });
        if restart {
            self.seek(0.0);
        }
        if start {
            self.author_start();
        }
        if playing && !state.paused {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn author_publish(&mut self, ui: &mut Ui) {
        let mut send = None;
        let Some(a) = self.author.as_mut() else { return };
        field(ui, tr("Название трека"), &mut a.title);
        field(ui, tr("Артист"), &mut a.artist);
        field(ui, tr("Альбом (необязательно)"), &mut a.album);
        field(ui, tr("Длительность, секунд"), &mut a.duration);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!a.publishing, |ui| {
                if button(ui, tr("Опубликовать в LRCLIB"), true) {
                    let seconds = a.duration.trim().parse::<f64>().unwrap_or(0.0);
                    if a.done() < 2 {
                        a.status = "Сначала отметь хотя бы 2 строки".into();
                    } else if a.title.trim().is_empty() || a.artist.trim().is_empty() || seconds <= 0.0 {
                        a.status = "Заполни название, артиста и длительность".into();
                    } else {
                        send = Some(json!({
                            "trackName": a.title.trim(),
                            "artistName": a.artist.trim(),
                            "albumName": a.album.trim(),
                            "duration": seconds,
                            "plainLyrics": a.lines.iter().map(|l| l.0.as_str()).collect::<Vec<_>>().join("\n"),
                            "syncedLyrics": a.lrc(),
                        }));
                        a.publishing = true;
                        a.status = "Отправляем в LRCLIB, это занимает до минуты…".into();
                    }
                }
            });
            let lrc = a.lrc();
            ui.add_enabled_ui(!lrc.is_empty(), |ui| {
                if button(ui, tr("Скопировать LRC"), false) {
                    ui.ctx().copy_text(lrc.clone());
                    a.status = "LRC скопирован".into();
                }
                if button(ui, tr("Сохранить .lrc"), false) {
                    let path = download::free_path(&a.track, "lrc");
                    a.status = match std::fs::write(&path, &lrc) {
                        Ok(()) => format!("Сохранено: {}", path.display()),
                        Err(e) => format!("Не удалось сохранить: {e}"),
                    };
                }
            });
        });
        if let Some(body) = send {
            let track = a.track.clone();
            self.task(move || {
                let result = publish(body);
                Box::new(move |app: &mut App| {
                    let kind = if result.is_ok() { crate::toast::Kind::Success } else { crate::toast::Kind::Error };
                    let message = match result {
                        Ok(()) => "✓ Опубликовано в LRCLIB".to_string(),
                        Err(e) => e,
                    };
                    match app.author.as_mut().filter(|a| a.track.same(&track)) {
                        Some(a) => {
                            a.publishing = false;
                            a.status = message;
                        }
                        None => app.notify(kind, message),
                    }
                })
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_round_trips() {
        assert_eq!(stamp(62.5), "[01:02.50]");
        assert_eq!(stamp(59.999), "[01:00.00]");
        let lines = parse("[00:01.50] one\n[ar:x]\n[01:02.00]two\n[01:05.00]");
        assert_eq!(lines, [("one".to_string(), Some(1.5)), ("two".to_string(), Some(62.0))]);
    }

    #[test]
    fn tapping_and_undo() {
        let track = Track {
            source: crate::model::Source::Yandex,
            id: "1".into(),
            title: "t".into(),
            artist: "a".into(),
            duration: 10.0,
            art: None,
            url: String::new(),
        };
        let mut a = Author::new(track);
        a.text = "one\n\ntwo".into();
        a.split();
        a.tap(1.0);
        a.tap(2.0);
        a.tap(3.0);
        assert_eq!((a.done(), a.cur), (2, 2));
        a.step_back();
        assert_eq!((a.done(), a.cur), (1, 1));
        a.text = "one\nchanged".into();
        a.split();
        assert_eq!(a.lrc(), "[00:01.00]one");
    }

    #[test]
    fn work_is_proven() {
        let target = format!("00ff{}", "f".repeat(60));
        let n = solve("abc", &target).unwrap();
        assert!(Sha256::digest(format!("abc{n}").as_bytes())[0] == 0);
        assert_eq!(solve("abc", "zz"), None);
    }
}
