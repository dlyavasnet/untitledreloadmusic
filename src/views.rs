//! The title bar, sidebar and pages. Sizes and colours are the computed values
//! of the UNTITLED stylesheet (egui points equal CSS pixels).

use crate::{
    app::{App, Load, Shelf, View},
    icons::{self, Icon},
    model::{Collection, Source, Track},
    sources,
    store::MixMode,
    theme::*,
};
use crate::i18n::{dynamic, selections, tr, tracks as tracks_of};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, Layout, Rect, Sense, Stroke, StrokeKind, Ui,
    ViewportCommand, pos2, vec2,
};

const VIBE_TITLE: &str = "Вайб без названия";

/// One tile of the sidebar.
#[derive(Clone)]
enum Shortcut {
    Likes,
    History,
    List(Collection),
}

impl Shortcut {
    fn key(&self) -> String {
        match self {
            Shortcut::Likes => "likes".into(),
            Shortcut::History => "history".into(),
            Shortcut::List(c) => crate::cache::key(c),
        }
    }
}

/// Moves `key` into gap number `gap` of the rows on screen; `keys` is the whole
/// list, including what a filter hides.
fn reorder(keys: Vec<String>, shown: &[&str], key: String, gap: usize) -> Vec<String> {
    let before = shown[gap.min(shown.len())..].iter().find(|k| **k != key);
    let mut order: Vec<String> = keys.into_iter().filter(|k| *k != key).collect();
    let at = before.and_then(|b| order.iter().position(|k| k == b)).unwrap_or(order.len());
    order.insert(at, key);
    order
}

/// Starts the system's own window drag (smooth, unlike moving it by hand) when
/// `res` begins to be dragged. The drag zone macOS keeps under the hidden title
/// bar is shut the rest of the time (see `lock_native_drag`), so only the
/// places that call this move the window, and the search field does not.
pub fn drag_window(ctx: &egui::Context, res: &egui::Response) {
    if res.drag_started() {
        set_movable(true);
        UNLOCKED.store(true, std::sync::atomic::Ordering::SeqCst);
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

static UNLOCKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Shuts the zone again once the button is up.
pub fn relock_native_drag(ctx: &egui::Context) {
    if UNLOCKED.load(std::sync::atomic::Ordering::SeqCst) {
        // The system's own count: after a window drag the app may never see the release.
        if !mouse_down() {
            UNLOCKED.store(false, std::sync::atomic::Ordering::SeqCst);
            set_movable(false);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn mouse_down() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn mouse_down() -> bool {
    use objc2::{msg_send, runtime::AnyClass};
    let Some(class) = AnyClass::get(c"NSEvent") else { return false };
    // SAFETY: a class method without arguments.
    let buttons: usize = unsafe { msg_send![class, pressedMouseButtons] };
    buttons & 1 != 0
}

/// Turns the window into a bare, shadowed card: no title bar, no buttons, and
/// nothing painted behind what the app draws. `false` brings the frame back.
#[cfg(not(target_os = "macos"))]
pub fn card_window(_: &egui::Context, on: bool) {
    #[cfg(windows)]
    crate::frame::card(on);
    #[cfg(not(windows))]
    let _ = on;
}

#[cfg(target_os = "macos")]
pub fn card_window(_: &egui::Context, on: bool) {
    use objc2::{
        msg_send,
        runtime::{AnyClass, AnyObject, Bool},
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SAVED: AtomicUsize = AtomicUsize::new(usize::MAX);
    let (Some(app_class), Some(color_class)) = (AnyClass::get(c"NSApplication"), AnyClass::get(c"NSColor")) else { return };
    // SAFETY: plain Objective-C calls on the shared application and its windows.
    unsafe {
        let app: *mut AnyObject = msg_send![app_class, sharedApplication];
        let windows: *mut AnyObject = msg_send![app, windows];
        let count: usize = msg_send![windows, count];
        for i in 0..count {
            let window: *mut AnyObject = msg_send![windows, objectAtIndex: i];
            if on {
                let mask: usize = msg_send![window, styleMask];
                let _ = SAVED.compare_exchange(usize::MAX, mask, Ordering::SeqCst, Ordering::SeqCst);
                let clear: *mut AnyObject = msg_send![color_class, clearColor];
                let _: () = msg_send![window, setStyleMask: 0usize];
                let _: () = msg_send![window, setOpaque: Bool::NO];
                let _: () = msg_send![window, setBackgroundColor: clear];
                let _: () = msg_send![window, setHasShadow: Bool::YES];
                let _: () = msg_send![window, invalidateShadow];
            } else {
                let mask = SAVED.swap(usize::MAX, Ordering::SeqCst);
                if mask != usize::MAX {
                    let _: () = msg_send![window, setStyleMask: mask];
                }
            }
        }
    }
}

/// The shadow follows the card's shape, so it must be redrawn as the card changes.
#[cfg(not(target_os = "macos"))]
pub fn card_shadow() {}

#[cfg(target_os = "macos")]
pub fn card_shadow() {
    use objc2::{msg_send, runtime::{AnyClass, AnyObject}};
    let Some(class) = AnyClass::get(c"NSApplication") else { return };
    // SAFETY: plain Objective-C calls on the shared application and its windows.
    unsafe {
        let app: *mut AnyObject = msg_send![class, sharedApplication];
        let windows: *mut AnyObject = msg_send![app, windows];
        let count: usize = msg_send![windows, count];
        for i in 0..count {
            let window: *mut AnyObject = msg_send![windows, objectAtIndex: i];
            let _: () = msg_send![window, invalidateShadow];
        }
    }
}

/// macOS drags a window by the strip under its (hidden) title bar, whatever is
/// drawn there, search field included. Returns whether the window was found.
pub fn lock_native_drag() -> bool {
    set_movable(false)
}

/// Elsewhere only `drag_window` moves the window, so there is nothing to shut.
#[cfg(not(target_os = "macos"))]
fn set_movable(_: bool) -> bool {
    true
}

#[cfg(target_os = "macos")]
fn set_movable(movable: bool) -> bool {
    use objc2::{
        msg_send,
        runtime::{AnyClass, AnyObject, Bool},
    };
    let Some(class) = AnyClass::get(c"NSApplication") else { return false };
    // SAFETY: plain Objective-C calls on the shared application and its windows.
    unsafe {
        let app: *mut AnyObject = msg_send![class, sharedApplication];
        let windows: *mut AnyObject = msg_send![app, windows];
        let count: usize = msg_send![windows, count];
        for i in 0..count {
            let window: *mut AnyObject = msg_send![windows, objectAtIndex: i];
            let _: () = msg_send![window, setMovable: Bool::new(movable)];
        }
        count > 0
    }
}

enum RowAction {
    Play(usize),
    PlayVersion(usize, Source),
    Like(usize),
    Enqueue(usize),
    Artist(usize, String),
}


impl App {
    pub fn top_bar(&mut self, ui: &mut Ui, loading: bool) {
        egui::Panel::top("top")
            .exact_size(36.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(s1()))
            .show(ui, |ui| {
                let bar = ui.max_rect();
                let drag = ui.interact(bar, ui.scope_id().with("drag"), Sense::click_and_drag());
                drag_window(ui.ctx(), &drag);
                if drag.double_clicked() {
                    let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
                    ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
                }
                ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, bd()));

                // The macOS window buttons take the first 70 px.
                let first = if cfg!(target_os = "macos") { 94.0 } else { 26.0 };
                let back = Rect::from_center_size(pos2(bar.left() + first, bar.center().y), vec2(28.0, 28.0));
                if icon_button(ui, back, "back", Icon::Back, 14.0, muted()) {
                    self.back();
                }
                let collapse = back.translate(vec2(32.0, 0.0));
                if icon_button(ui, collapse, "collapse", Icon::Sidebar, 14.0, muted()) {
                    self.config.compact_sidebar = !self.config.compact_sidebar;
                    self.save_config();
                }

                let home = collapse.translate(vec2(32.0, 0.0));
                let tint = if self.view == View::Home { fg() } else { muted() };
                if icon_button(ui, home, "home", Icon::Home, 14.0, tint) {
                    self.open(View::Home);
                }

                // Our own window buttons stand on the right, see `frame`.
                let right = bar.right() - crate::frame::reserved();
                load_dot(ui, pos2(right - 56.0, bar.center().y), loading || (self.syncing > 0 && self.sync_started.elapsed() < std::time::Duration::from_secs(15)));
                let account = Rect::from_center_size(pos2(right - 24.0, bar.center().y), vec2(26.0, 26.0));
                let res = ui.interact(account, ui.scope_id().with("account"), Sense::click());
                self.avatar_circle(ui, account.center(), 12.0);
                if res.hovered() || self.settings_open {
                    ui.painter().circle_stroke(account.center(), 13.0, Stroke::new(1.0, fg()));
                }
                if res.clicked() {
                    self.settings_open = true;
                }

                // In the middle of the window while there is room, else between the buttons.
                let free = (home.right() + 14.0)..=(right - 72.0);
                let width = (free.end() - free.start()).clamp(120.0, 400.0);
                let middle = bar.center().x.min(free.end() - width / 2.0).max(free.start() + width / 2.0);
                let field = Rect::from_center_size(pos2(middle, bar.center().y), vec2(width, 26.0));
                ui.painter().rect(field, 4.0, s2(), Stroke::new(1.0, bd()), StrokeKind::Inside);
                let edit = egui::TextEdit::singleline(&mut self.query)
                    .hint_text(egui::RichText::new(tr("Поиск треков и артистов…")).size(10.0).color(faint()))
                    .font(FontId::proportional(10.0))
                    .frame(egui::Frame::NONE)
                    .align(Align2::LEFT_CENTER);
                // The padding around the text belongs to the field, not to the window drag.
                let search_id = ui.scope_id().with("search-field");
                let pad = ui.interact(field, ui.scope_id().with("search-pad"), Sense::click_and_drag());
                if pad.clicked() || pad.drag_started() {
                    ui.ctx().memory_mut(|m| m.request_focus(search_id));
                }
                let res = ui.put(field.shrink2(vec2(12.0, 4.0)), edit.id(search_id));
                if std::mem::take(&mut self.focus_search) {
                    res.request_focus();
                }
                if res.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    self.quick_open = false;
                    self.search();
                }
                self.quick_search(ui, field, &res);
            });
    }

    pub fn sidebar(&mut self, ui: &mut Ui) {
        let target = if self.config.compact_sidebar { 64.0 } else { self.config.sidebar_width.clamp(190.0, 360.0) };
        let handle = ui.scope_id().with("sidebar-handle");
        // Follow the pointer exactly; glide only when snapping or toggling.
        let dragging = ui.ctx().is_being_dragged(handle);
        let snapping = dragging && (self.sidebar_now - target).abs() > 40.0;
        let time = if dragging && !snapping { 0.0 } else { 0.18 };
        self.sidebar_now = ui.ctx().animate_value_with_time(egui::Id::unique("sidebar-width"), target, time);
        let compact = self.sidebar_now < 130.0;

        egui::Panel::left("sidebar")
            .exact_size(self.sidebar_now)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(s1()))
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                let list = Rect::from_min_max(full.min + vec2(0.0, 10.0), pos2(full.right() - 1.0, full.bottom()));
                ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
                    ui.set_clip_rect(list.intersect(ui.clip_rect()));
                    let mut area = egui::ScrollArea::vertical().id_salt("sidebar").auto_shrink(false);
                    if compact {
                        area = area.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
                    }
                    area.show(ui, |ui| self.sidebar_items(ui));
                });
                ui.expand_to_include_rect(full);

                // The right edge is the resize handle.
                let edge = Rect::from_min_max(pos2(full.right() - 7.0, full.top()), full.max);
                let res = ui.interact(edge, handle, Sense::click_and_drag());
                if res.dragged() {
                    if let Some(p) = res.interact_pointer_pos() {
                        let width = p.x - full.left();
                        self.config.compact_sidebar = width < 140.0;
                        if width >= 140.0 {
                            self.config.sidebar_width = width.clamp(190.0, 360.0);
                        }
                    }
                }
                if res.double_clicked() {
                    self.config.compact_sidebar = !self.config.compact_sidebar;
                }
                if res.drag_stopped() || res.double_clicked() {
                    self.save_config();
                }
                let lit = res.hovered() || res.dragged();
                if lit {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                let stroke = if lit { Stroke::new(2.0, g5()) } else { Stroke::new(1.0, bd()) };
                ui.painter().vline(full.right() - 1.0, full.y_range(), stroke);
            });
    }

    fn sidebar_items(&mut self, ui: &mut Ui) {
        let compact = self.sidebar_now < 130.0;
        if !compact {
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            txt(ui.painter(), pos2(head.left() + 12.0, head.top() + 10.0), tr("Моя медиатека"), label(11.0), fg(), 0.0);
            let filters = [(None, tr("Все")), (Some(Source::Yandex), tr("Яндекс")), (Some(Source::Spotify), "Spotify"), (Some(Source::SoundCloud), "SC")];
            let (chips, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
            let mut x = chips.left() + 8.0;
            for (filter, name) in filters {
                if filter.is_some_and(|s| !self.enabled(s)) {
                    continue;
                }
                let width = match filter {
                    Some(_) => 30.0,
                    None => width_of(ui.painter(), name, FontId::proportional(10.0), 0.4) + 14.0,
                };
                let chip = Rect::from_min_size(pos2(x, chips.top()), vec2(width, 21.0));
                let res = ui.interact(chip, ui.scope_id().with(name), Sense::click());
                let active = self.filter == filter;
                if active {
                    ui.painter().rect_filled(chip, 11.0, fg());
                } else {
                    let alpha = if res.hovered() { 46 } else { 26 };
                    ui.painter().rect(chip, 11.0, ink(alpha), Stroke::new(1.0, ink(38)), StrokeKind::Inside);
                }
                match filter {
                    Some(source) => crate::brand::mark(ui.painter(), chip.center(), source, 15.0, !active && !res.hovered()),
                    None => centred(ui.painter(), chip.center(), name, FontId::proportional(10.0), if active { bg() } else { g8() }, 0.4),
                }
                if res.clicked() {
                    self.filter = filter;
                }
                x += width + 3.0;
            }
        }

        // Everything in the user's order; what is new goes to the end.
        let mut items = vec![Shortcut::Likes, Shortcut::History];
        for source in Source::ACCOUNTS.into_iter().filter(|s| self.enabled(*s)) {
            if let Some(Load::Ready(found)) = self.libraries.get(&source) {
                items.extend(found.iter().filter(|c| c.id != "likes").cloned().map(Shortcut::List));
            }
        }
        let order = &self.config.sidebar_order;
        items.sort_by_key(|item| order.iter().position(|k| *k == item.key()).unwrap_or(usize::MAX));
        let keys: Vec<String> = items.iter().map(Shortcut::key).collect();
        let filter = self.filter.filter(|_| !compact);
        items.retain(|item| match item {
            Shortcut::List(c) => filter.is_none_or(|f| f == c.source),
            _ => true,
        });

        // (key, row) of what is on screen, for dropping.
        let mut rows: Vec<(String, Rect)> = Vec::new();
        let mut dragged = None;
        let mut dropped = None;
        for item in items {
            let key = item.key();
            let id = ui.scope_id().with(("shortcut", &key));
            let (slot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
            let res = ui.interact(slot, id, Sense::click_and_drag());
            rows.push((key.clone(), slot));
            let row = slot.shrink2(vec2(8.0, 1.0));
            let (title, note, active) = self.describe(&item);
            let lit = ui.ctx().animate_bool_with_time(id.with("hover"), res.hovered() || res.dragged(), 0.15);
            if !compact && (active || lit > 0.0) {
                ui.painter().rect_filled(row, 9.0, if active { s4() } else { s3().gamma_multiply(lit) });
            }
            let left = if compact { slot.center().x - 20.0 } else { row.left() + 6.0 };
            let art = Rect::from_min_size(pos2(left, slot.center().y - 20.0), vec2(40.0, 40.0));
            self.shortcut_art(ui, art, &item);
            if compact {
                if active || res.hovered() {
                    ui.painter().rect_stroke(art.expand(2.0), 10.0, Stroke::new(1.5, fg()), StrokeKind::Outside);
                }
            } else {
                let text = art.right() + 10.0;
                line(ui.painter(), pos2(text, row.center().y - 7.0), &title, bold(10.0), soft(), row.right() - text - 4.0);
                line(ui.painter(), pos2(text, row.center().y + 8.0), &note, FontId::proportional(8.5), muted(), row.right() - text - 4.0);
            }
            if res.dragged() {
                dragged = Some((key.clone(), item.clone()));
            }
            if res.drag_stopped() {
                dropped = Some(key.clone());
            }
            let clicked = res.clicked();
            if clicked {
                match item {
                    Shortcut::Likes => {
                        self.likes_filter = None;
                        self.open(View::Favorites);
                        self.load_likes();
                    }
                    Shortcut::History => self.open(View::History),
                    Shortcut::List(c) => self.open_collection(c),
                }
            }
        }

        // Where the pointer is between the rows.
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let gap = pointer.map(|p| rows.iter().filter(|(_, r)| r.center().y < p.y).count());
        if let (Some((_, item)), Some(p), Some(gap)) = (&dragged, pointer, gap) {
            let y = rows.get(gap).map_or_else(|| rows.last().map_or(p.y, |(_, r)| r.bottom()), |(_, r)| r.top());
            let width = ui.max_rect().x_range().shrink(10.0);
            ui.painter().hline(width, y, Stroke::new(2.0, fg()));
            // The cover travels with the pointer, above everything.
            let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("shortcut-ghost"));
            let ghost = Rect::from_center_size(p, vec2(40.0, 40.0));
            let ctx = ui.ctx().clone();
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            let mut above = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(ghost));
            above.set_clip_rect(ctx.content_rect());
            above.set_opacity(0.85);
            let item = item.clone();
            self.shortcut_art(&mut above, ghost, &item);
        }
        if let (Some(key), Some(gap)) = (dropped, gap) {
            let shown: Vec<&str> = rows.iter().map(|(k, _)| k.as_str()).collect();
            self.config.sidebar_order = reorder(keys, &shown, key, gap);
            self.save_config();
        }
    }

    /// Title, second line and whether it is the page on screen.
    fn describe(&self, item: &Shortcut) -> (String, String, bool) {
        match item {
            Shortcut::Likes => (tr("Liked").into(), tr("Любимые треки").into(),
                self.view == View::Favorites && !matches!(self.likes_filter, Some(Some(_)))),
            Shortcut::History => (tr("История").into(), tr("Недавно слушали").into(), self.view == View::History),
            Shortcut::List(c) if c.id == "likes" => {
                let open = self.view == View::Favorites && self.likes_filter == Some(Some(c.source));
                (c.shown_title(), tr(c.source.name()).into(), open)
            }
            Shortcut::List(c) => {
                let open = self.view == View::Collection
                    && self.collection.as_ref().is_some_and(|(o, _)| o.id == c.id && o.source == c.source);
                (c.shown_title(), tr("Плейлист").into(), open)
            }
        }
    }

    fn shortcut_art(&mut self, ui: &mut Ui, rect: Rect, item: &Shortcut) {
        match item {
            Shortcut::Likes => {
                let art = self.liked_art();
                self.badge_cover(ui, rect, art.as_deref(), Icon::HeartFilled);
            }
            Shortcut::History => {
                let art = self.recent.iter().find_map(|t| t.art.clone());
                self.badge_cover(ui, rect, art.as_deref(), Icon::Clock);
            }
            Shortcut::List(c) => self.cover(ui, rect, c.art.as_deref(), CornerRadius::same(8)),
        }
    }

    /// The cover of the latest like, SoundCloud first as on the likes page.
    fn liked_art(&self) -> Option<String> {
        let service = |source| match self.liked.get(&source).filter(|_| self.enabled(source)) {
            Some(Load::Ready(tracks)) => tracks.iter().find_map(|t| t.art.clone()),
            _ => None,
        };
        service(Source::SoundCloud)
            .or_else(|| self.favorites.iter().find_map(|t| t.art.clone()))
            .or_else(|| service(Source::Yandex))
            .or_else(|| service(Source::Spotify))
    }

    /// Up to five matches under the search field while typing.
    fn quick_search(&mut self, ui: &mut Ui, field: Rect, edit: &egui::Response) {

        if edit.has_focus() {
            self.quick_open = true;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.quick_open = false;
        }
        let text = self.query.trim().to_string();
        if !self.quick_open || text.chars().count() < 2 {
            return;
        }
        // Ask once the typing pauses.
        let wanted = (text, self.source);
        let now = ui.input(|i| i.time);
        if self.quick_typed.0 != wanted {
            self.quick_typed = (wanted.clone(), now);
        }
        if self.quick_asked != wanted {
            if now - self.quick_typed.1 > 0.3 {
                self.quick_asked = wanted.clone();
                self.quick = None;
                let config = self.config.clone();
                self.task(move || {
                    let found = sources::search(wanted.1, &wanted.0, &config);
                    Box::new(move |app| {
                        // Later keystrokes may have asked again.
                        if app.quick_asked == wanted {
                            let found = found.map(|mut list| {
                                list.truncate(5);
                                list
                            });
                            if let Some(first) = found.as_ref().ok().and_then(|l| l.first()) {
                                crate::ytmusic::prepare(first);
                            }
                            app.quick = Some(found);
                        }
                    })
                });
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
        }

        let found = self.quick.clone();
        let mut chosen = None;
        let area = egui::Area::new(egui::Id::unique("quick-search"))
            .order(egui::Order::Foreground)
            .fixed_pos(field.left_bottom() + vec2(0.0, 6.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::new().fill(s1()).stroke(Stroke::new(1.0, bd2())).corner_radius(12).inner_margin(6).show(ui, |ui| {
                    let width = field.width() - 12.0;
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(5.0, 0.0);
                    let note = |ui: &mut Ui, text: &str| {
                        let (rect, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
                        centred(ui.painter(), rect.center(), text, FontId::proportional(10.0), muted(), 0.0);
                    };
                    match &found {
                        None => note(ui, tr("Ищу…")),
                        Some(Err(e)) => note(ui, &dynamic(e)),
                        Some(Ok(list)) if list.is_empty() => note(ui, tr("Ничего не найдено")),
                        Some(Ok(list)) => {
                            for (i, t) in list.iter().enumerate() {
                                let (row, res) = ui.allocate_exact_size(vec2(width, 44.0), Sense::click());
                                if res.hovered() {
                                    ui.painter().rect_filled(row, 8.0, s3());
                                    crate::ytmusic::prepare(t);
                                }
                                let art = Rect::from_min_size(row.min + vec2(5.0, 5.0), vec2(34.0, 34.0));
                                self.cover(ui, art, t.art.as_deref(), CornerRadius::same(5));
                                crate::brand::badge(ui.painter(), art, t.source);
                                let left = art.right() + 10.0;
                                let room = row.right() - left - 52.0;
                                line(ui.painter(), pos2(left, row.center().y - 7.0), &t.title, bold(10.0), soft(), room);
                                line(ui.painter(), pos2(left, row.center().y + 8.0), &t.artist, FontId::proportional(8.5), muted(), room);
                                ui.painter().text(pos2(row.right() - 8.0, row.center().y), Align2::RIGHT_CENTER, time(t.duration), FontId::proportional(9.0), muted());
                                if res.clicked() {
                                    chosen = Some((list.clone(), i));
                                }
                            }
                        }
                    }
                    // Which service is searched.
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        for source in Source::ALL.into_iter().filter(|s| self.enabled(*s)).collect::<Vec<_>>() {
                            if crate::brand::chip(ui, source, "", self.source == source) {
                                self.source = source;
                            }
                        }
                    });
                });
            });
        let outside = ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer.interact_pos().is_some_and(|p| !field.contains(p) && !area.response.rect.contains(p))
        });
        if let Some((list, i)) = chosen {
            self.play_list(list, i);
            self.quick_open = false;
            edit.surrender_focus();
        } else if outside {
            self.quick_open = false;
        }
    }

    pub fn content(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(bg())).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let page_key = (
                self.view as u8,
                match self.view {
                    View::Artist => self.artist.as_ref().map(|p| p.name.clone()),
                    View::Track => self.track_page.as_ref().map(|p| p.track.id.clone()),
                    _ => self.collection.as_ref().map(|(c, _)| c.id.clone()),
                },
            );
            // A newly shown page starts at its top, without any fading: a page
            // that blinks looks like it is being loaded again.
            let id = egui::Id::unique("page-change");
            if ui.data(|d| d.get_temp::<(u8, Option<String>)>(id)).as_ref() != Some(&page_key) {
                ui.data_mut(|d| d.insert_temp(id, page_key));
                self.page += 1;
                self.scrolled.clear();
            }
            match self.view {
                View::Home => self.home_view(ui),
                View::Search => page(ui, |ui| self.search_view(ui)),
                View::Collection => self.collection_view(ui),
                View::Favorites => self.likes_view(ui),
                View::History => self.history_view(ui),
                View::Queue => page(ui, |ui| {
                    let title = match self.active_mix {
                        Some(MixMode::Dj) => tr("Очередь · Spotify"),
                        Some(MixMode::Wave) => tr("Очередь · Моя волна"),
                        Some(MixMode::Vibe) => tr(VIBE_TITLE),
                        _ => tr("Очередь"),
                    };
                    sec_title(ui, title);
                    let list = self.queue.clone();
                    self.track_list(ui, &list, tr("Очередь пуста"));
                }),
                View::Lyrics => self.lyrics_page(ui),
                View::Artist => self.artist_view(ui),
                View::Track => self.track_view(ui),

            }
        });
    }

    fn home_view(&mut self, ui: &mut Ui) {
        let top = ui.available_rect_before_wrap();
        let scrolled = egui::ScrollArea::vertical().id_salt(("home", self.page)).auto_shrink(false).show(ui, |ui| {
            self.wave_hero(ui);
            // Rows are moved out while drawing so cards can act on the app.
            let rows = std::mem::take(&mut self.home);
            let mut refresh_recommendations = false;
            if !rows.iter().any(|row| row.title == crate::recs::TITLE) {
                ui.add_space(12.0);
                sec_title(ui, crate::recs::TITLE);
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    if self.recommend_loading {
                        ui.spinner();
                        ui.label(egui::RichText::new(tr("Подбираем музыку")).color(muted()).size(10.0));
                    } else {
                        ui.label(egui::RichText::new(if self.recent.is_empty() && self.favorites.is_empty() {
                            tr("Начните слушать музыку")
                        } else {
                            tr("Пока нет новых рекомендаций")
                        }).color(muted()).size(10.0));
                        refresh_recommendations = chip(ui, tr("Обновить"), false);
                    }
                });
                ui.add_space(20.0);
            }
            let mut play = None;
            let mut open = None;
            let mut page_of = None;
            for row in &rows {
                let limit = if row.title == crate::recs::TITLE { 30 } else { 20 };
                let count = match &row.shelf {
                    Shelf::Tracks(t) => tracks_of(t.len().min(limit)),
                    Shelf::Collections(c) => selections(c.len().min(20)),
                };
                let width = ui.available_width() - 36.0;
                let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                let (mark, name) = row_mark(&row.title);
                let mut at = head.left() + 18.0;
                if let Some(source) = mark {
                    crate::brand::mark(ui.painter(), pos2(at + 8.0, head.top() + 6.0), source, 16.0, false);
                    at += 24.0;
                }
                txt(ui.painter(), pos2(at, head.top() + 6.0), &dynamic(name).to_uppercase(), label(9.5), g8(), 1.71);
                let count_width = width_of(ui.painter(), &count, FontId::proportional(8.5), 0.51);
                txt(ui.painter(), pos2(head.right() - 18.0 - count_width, head.top() + 6.0), &count, FontId::proportional(8.5), fg(), 0.51);

                let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), 223.0), Sense::hover());
                let inner = Rect::from_min_size(strip.min + vec2(18.0, 0.0), vec2(width, 223.0));
                let offset = self.glide(ui, &row.title);
                let output = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Min)), |ui| {
                        let mut area = egui::ScrollArea::horizontal()
                            .id_salt(&row.title)
                            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
                        if let Some(x) = offset {
                            area = area.horizontal_scroll_offset(x);
                        }
                        area.show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                match &row.shelf {
                                    Shelf::Tracks(tracks) => {
                                        for (i, t) in tracks.iter().take(limit).enumerate() {
                                            self.entrance = crate::anim::arrive(ui.ctx(), &row.title, i);
                                            match self.card(ui, t.source, t.art.as_deref(), &t.title, &t.artist, &time(t.duration)) {
                                                Some(true) => play = Some((tracks.clone(), i)),
                                                Some(false) => page_of = Some((tracks.clone(), i)),
                                                None => {}
                                            }
                                        }
                                    }
                                    Shelf::Collections(items) => {
                                        for (i, c) in items.iter().take(20).enumerate() {
                                            self.entrance = crate::anim::arrive(ui.ctx(), &row.title, i);
                                            if self.card(ui, c.source, c.art.as_deref(), &c.shown_title(), &c.shown_subtitle(), "").is_some() {
                                                open = Some(c.clone());
                                            }
                                        }
                                    }
                                }
                            });
                        })
                    })
                    .inner;
                self.shelf_arrows(ui, &row.title, inner, output.state.clamped_offset().x, output.content_size.x);
                ui.add_space(32.0);
            }
            // A click may have added rows meanwhile; keep the newer ones.
            let added = std::mem::replace(&mut self.home, rows);
            for r in added {
                if !self.home.iter().any(|x| x.title == r.title) {
                    self.home.push(r);
                }
            }
            if refresh_recommendations {
                self.recommend();
            }
            if let Some((list, i)) = play {
                self.play_list(list, i);
            }
            if let Some(c) = open {
                self.open_collection(c);
            }
            if let Some((list, i)) = page_of {
                self.open_track(list, i, Default::default());
            }
        }).state.clamped_offset().y;

        // Once the page moves under the greeting, a soft shade keeps it readable.
        let shade = (255.0 * (scrolled / 60.0).clamp(0.0, 1.0)) as u8;
        if shade > 0 {
            let edge = top.top() + 100.0;
            fade_down(ui.painter(), Rect::from_min_max(top.min, pos2(top.right(), edge)), shade, shade);
            fade_down(ui.painter(), Rect::from_min_max(pos2(top.left(), edge), pos2(top.right(), edge + 36.0)), shade, 0);
        }
        txt(ui.painter(), pos2(top.left() + 18.0, top.top() + 51.0), &dynamic(&self.greeting), FontId::proportional(9.0), g8(), 1.98);
        txt(ui.painter(), pos2(top.left() + 18.0, top.top() + 78.0), &self.display_name(), display(26.0), fg(), -0.26);
    }

    /// The offset a gliding carousel should have in this frame.
    pub(crate) fn glide(&mut self, ui: &Ui, title: &str) -> Option<f32> {
        let glide = *self.shelves.get(title)?;
        let (at, done) = glide.at(ui.input(|i| i.time));
        // The wheel takes over from a carousel that is still moving.
        if done || ui.input(|i| i.smooth_scroll_delta().x != 0.0) {
            self.shelves.remove(title);
        }
        ui.ctx().request_repaint();
        Some(at)
    }

    pub(crate) fn shelf_arrows(&mut self, ui: &mut Ui, title: &str, area: Rect, offset: f32, content: f32) {
        let over = ui.rect_contains_pointer(area.expand(16.0));
        let seen = crate::anim::follow(ui.ctx(), egui::Id::unique(("arrows", title)), over, 0.18);
        if seen == 0.0 {
            return;
        }
        let max = (content - area.width()).max(0.0);
        let step = area.width() * 0.75;
        // A second click during a glide goes on from where the first was headed.
        let heading = self.shelves.get(title).map_or(offset, |g| g.to);
        for (show, x, icon, target) in [
            (offset > 1.0, area.left() + 3.0, Icon::Back, heading - step),
            (offset < max - 1.0, area.right() - 3.0, Icon::Forward, heading + step),
        ] {
            if !show {
                continue;
            }
            let rect = Rect::from_center_size(pos2(x, area.center().y), vec2(30.0, 30.0));
            let res = ui.interact(rect, ui.scope_id().with((title, x > area.center().x)), Sense::click());
            let lit = crate::anim::follow(ui.ctx(), res.id, res.hovered(), 0.15);
            let radius = 15.0 * (0.7 + 0.3 * seen) + 2.0 * lit;
            let border = if res.hovered() { fg() } else { bd2() };
            ui.painter().circle(rect.center(), radius, Color32::from_black_alpha((191.0 * seen) as u8), Stroke::new(1.0, border.gamma_multiply(seen)));
            icons::paint(ui.painter(), rect.center(), icon, 14.0 + lit, if res.hovered() { fg() } else { g8().gamma_multiply(seen) });
            if res.clicked() {
                let since = ui.input(|i| i.time);
                self.shelves.insert(title.to_string(), crate::anim::Glide { from: offset, to: target.clamp(0.0, max), since });
                ui.ctx().request_repaint();
            }
        }
    }

    fn display_name(&self) -> String {
        let name = self.config.name.trim();
        if name.is_empty() { crate::APP_NAME.into() } else { format!("@{name}") }
    }

    /// Greeting and «Моя волна»: a 900 px canvas of coloured waves pulled up
    /// under the greeting, faded into the background on all four sides.
    fn wave_hero(&mut self, ui: &mut Ui) {
        let (slot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 846.0), Sense::hover());
        let hero = Rect::from_min_size(pos2(slot.left(), slot.top() - 78.0), vec2(slot.width(), 900.0));

        let painter = ui.painter().with_clip_rect(hero.intersect(ui.clip_rect()));
        let t = ui.input(|i| i.time) as f32;
        // phase, amplitude, speed, frequency, alpha, baseline, colour
        let waves: [(f32, f32, f32, f32, f32, f32, [u8; 3]); 6] = [
            (0.0, 48.0, 0.00024, 1.8, 0.14, 0.45, [255, 100, 150]),
            (1.2, 38.0, 0.00034, 2.8, 0.11, 0.55, [100, 150, 255]),
            (2.5, 28.0, 0.00029, 3.8, 0.09, 0.65, [150, 255, 150]),
            (0.6, 58.0, 0.00018, 1.3, 0.08, 0.38, [255, 200, 100]),
            (3.2, 22.0, 0.00043, 4.8, 0.09, 0.72, [200, 100, 255]),
            (1.8, 34.0, 0.00025, 2.3, 0.07, 0.30, [255, 255, 100]),
        ];
        // The waves swell under the pointer and while the wave is playing.
        let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|p| hero.contains(*p));
        let near = ui.ctx().animate_bool_with_time(ui.scope_id().with("swell"), pointer.is_some(), 0.6);
        let mouse = pointer.map_or(hero.center().x, |p| p.x);
        let mode = self.selected_mix();
        let mine = self.active_mix == Some(mode);
        let playing = mine && !self.player.snapshot().paused;
        let energy = 1.0 + 0.45 * ui.ctx().animate_bool_with_time(ui.scope_id().with("energy"), playing, 1.2);
        for (phase, amp, speed, freq, alpha, base, [r, g, b]) in waves {
            let color = Color32::from_rgba_unmultiplied(r, g, b, (alpha * 255.0) as u8);
            let mut mesh = egui::Mesh::default();
            let columns = (hero.width() / 4.0).ceil() as u32;
            for i in 0..=columns {
                let f = i as f32 / columns as f32;
                let x = hero.left() + f * hero.width();
                let angle = f * std::f32::consts::PI * freq;
                let bump = near * (-((x - mouse) / 130.0).powi(2)).exp();
                let y = hero.height() * base
                    + (angle + t * speed * 6000.0 + phase).sin() * amp * energy
                    + (angle * 0.5 + t * speed * 4000.0 + phase * 1.3).sin() * amp * 0.4
                    - bump * (amp * 0.9 + 10.0 * (t * 4.0 + phase).sin());
                mesh.colored_vertex(pos2(x, hero.top() + y), color);
                mesh.colored_vertex(pos2(x, hero.bottom()), Color32::from_rgba_unmultiplied(r, g, b, (alpha * 90.0) as u8));
                if i > 0 {
                    let n = i * 2;
                    mesh.add_triangle(n - 2, n - 1, n);
                    mesh.add_triangle(n - 1, n + 1, n);
                }
            }
            painter.add(mesh);
        }
        // Dust drifting upwards.
        for i in 0..46u32 {
            let seed = |k: f32| ((i as f32 * 12.9898 + k).sin() * 43758.547).rem_euclid(1.0);
            let rise = (seed(1.0) + t * (0.012 + 0.025 * seed(2.0)) * energy).fract();
            let x = hero.left() + hero.width() * seed(3.0) + (t * 0.6 + i as f32).sin() * 14.0;
            let y = hero.top() + hero.height() * (0.85 - 0.75 * rise);
            let twinkle = 0.5 + 0.5 * (t * (1.0 + seed(4.0)) + i as f32).sin();
            let alpha = (130.0 * twinkle * (rise * std::f32::consts::PI).sin()) as u8;
            painter.circle_filled(pos2(x, y), 0.8 + 1.6 * seed(5.0), ink(alpha));
        }
        // Only the bottom melts into the shelves below; the sides stay open.
        let h = hero.height();
        let band = Rect::from_min_max(pos2(hero.left(), hero.top() + h * 0.72), hero.max);
        fade_down(&painter, band, 0, 255);
        if ui.is_rect_visible(slot) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        }

        // Centred content, positions relative to the middle of the hero.
        let mid = pos2(hero.center().x, hero.center().y);
        let p = ui.painter();
        let breath = (t * 1.4).sin();
        let title = match mode {
            MixMode::Vibe => tr(VIBE_TITLE),
            MixMode::Wave => tr("Моя волна"),
            MixMode::Dj => "AI DJ",
        };
        let size = 48.0 + breath * 0.8;
        let width = width_of(p, title, display(size), -0.48);
        let fitted = size * ((hero.width() - 24.0).max(1.0) / width).min(1.0);
        centred(p, pos2(mid.x, mid.y - 35.0 + breath * 2.5), title, display(fitted), fg(), -0.48);
        let hint = match mode {
            MixMode::Wave if self.config.yandex_token.is_empty() => tr("войдите в Яндекс, чтобы включить"),
            MixMode::Dj if !crate::spotify_web_auth::signed_in() => tr("войдите в Spotify, чтобы включить"),
            _ if self.wave_loading => tr("секунду…"),
            MixMode::Dj => tr("треки Spotify, без голоса ведущего"),
            MixMode::Wave => tr("обновляется каждый раз"),
            MixMode::Vibe => "",
        };
        centred(p, pos2(mid.x, mid.y + 7.0), hint, FontId::proportional(9.0), ink(102), 0.54);

        let button = Rect::from_center_size(pos2(mid.x, mid.y + 60.0), vec2(52.0, 52.0));
        let res = ui.interact(button, ui.scope_id().with("wave"), Sense::click());
        let grow = ui.ctx().animate_bool_with_time(res.id, res.hovered(), 0.15);
        let radius = 26.0 + 3.0 * grow + 0.8 * (t * 2.2).sin();
        // Rings ripple out from the button.
        for ring in 0..3 {
            let phase = (t * 0.45 + ring as f32 / 3.0).fract();
            let alpha = ((1.0 - phase) * 70.0) as u8;
            ui.painter().circle_stroke(button.center(), radius + phase * 42.0, Stroke::new(1.0, ink(alpha)));
        }
        if playing {
            // A little equaliser on both sides.
            for side in [-1.0, 1.0] {
                for bar in 0..9 {
                    let x = button.center().x + side * (50.0 + bar as f32 * 8.0);
                    let level = ((t * (3.0 + (bar % 4) as f32) + bar as f32 * 1.7 + side).sin().abs() * 22.0 + 4.0)
                        * (1.0 - bar as f32 / 11.0);
                    let rect = Rect::from_center_size(pos2(x, button.center().y), vec2(3.0, level));
                    ui.painter().rect_filled(rect, 1.5, ink(190));
                }
            }
        }
        ui.painter().circle_filled(button.center(), radius, ink(if res.hovered() { 255 } else { 242 }));
        let icon = if playing { Icon::Pause } else { Icon::Play };
        icons::paint(ui.painter(), button.center() + vec2(1.0, 0.0), icon, 22.0, bg());
        if res.clicked() {
            if mine {
                self.toggle()
            } else {
                match mode {
                    MixMode::Vibe => self.start_vibe(),
                    MixMode::Wave => self.start_wave(),
                    MixMode::Dj => self.start_dj(),
                }
            }
        }

        if mine && mode == MixMode::Vibe && self.current.is_some() {
            let at = pos2(mid.x, button.center().y + 68.0);
            let area = Rect::from_center_size(at, vec2(108.0, 30.0));
            let res = ui.interact(area, ui.scope_id().with("vibe-dislike"), Sense::click());
            res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Не нравится")));
            ui.painter().rect(area, 15.0, if res.hovered() { s3() } else { ink(12) },
                Stroke::new(1.0, if res.hovered() { bd2() } else { bd() }), StrokeKind::Inside);
            icons::paint(ui.painter(), pos2(area.left() + 17.0, at.y), Icon::Dislike, 13.0, fg());
            centred(ui.painter(), pos2(area.center().x + 8.0, at.y), tr("Не нравится"), bold(8.5), fg(), 0.0);
            if res.clicked() { self.dislike_vibe(); }
        }

        let choices = [(MixMode::Wave, Source::Yandex, tr("Моя волна")), (MixMode::Dj, Source::Spotify, "AI DJ")];
        let native_width: f32 = choices.iter()
            .map(|(_, _, title)| 38.0 + width_of(ui.painter(), title, bold(9.0), 0.54) + 8.0).sum();
        let choice = Rect::from_center_size(pos2(mid.x, mid.y - 112.0), vec2(native_width + 32.0, 22.0));
        let mut slot = ui.new_child(egui::UiBuilder::new().max_rect(choice).layout(Layout::left_to_right(Align::Center)));
        slot.spacing_mut().item_spacing.x = 8.0;
        for (choice, source, name) in choices {
            if crate::brand::chip(&mut slot, source, name, mode == choice) {
                if !self.enabled(source) {
                    self.set_enabled(source, true);
                }
                if mode == choice {
                    self.select_mix(MixMode::Vibe);
                    if self.active_mix == Some(choice) {
                        self.start_vibe();
                    }
                } else {
                    self.select_mix(choice);
                }
            }
        }
        let (rect, res) = slot.allocate_exact_size(vec2(32.0, 22.0), Sense::click());
        res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr(VIBE_TITLE)));
        let active = mode == MixMode::Vibe;
        let border = if active { fg() } else if res.hovered() { bd2() } else { bd() };
        slot.painter().rect(rect, 11.0, if active { s3() } else { Color32::TRANSPARENT },
            Stroke::new(if active { 1.5 } else { 1.0 }, border), StrokeKind::Inside);
        centred(slot.painter(), rect.center(), "U", bold(12.0), if active { fg() } else { muted() }, 0.0);
        if res.on_hover_text(tr(VIBE_TITLE)).clicked() {
            self.select_mix(MixMode::Vibe);
            if self.active_mix == Some(MixMode::Vibe) {
                self.toggle();
            } else {
                self.start_vibe();
            }
        }
    }

    /// `Some(true)` when the play button on the cover was clicked.
    fn card(&mut self, ui: &mut Ui, source: Source, art: Option<&str>, title: &str, subtitle: &str, duration: &str) -> Option<bool> {
        let (rect, res) = ui.allocate_exact_size(vec2(155.0, 215.0), Sense::click());
        let hovered = res.hovered();
        let current = self.current.as_ref().is_some_and(|c| c.title == title && c.artist == subtitle);
        let lift = ui.ctx().animate_bool_with_time(res.id, hovered, 0.18);
        let entrance = std::mem::replace(&mut self.entrance, 1.0);
        let rect = rect.translate(vec2(46.0 * (1.0 - entrance), -5.0 * lift));
        let before = ui.opacity();
        ui.multiply_opacity(entrance);
        ui.painter().rect_filled(rect, 8.0, if hovered { s3() } else { s2() });
        let cover = Rect::from_min_size(rect.min + vec2(1.0, 1.0), vec2(153.0, 153.0));
        {
            // Draw larger than the frame and clip, so the picture leans in.
            let clip = ui.clip_rect();
            ui.set_clip_rect(cover.intersect(clip));
            self.cover(ui, cover.expand(7.0 * lift), art, CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 });
            ui.set_clip_rect(clip);
        }
        crate::brand::badge(ui.painter(), cover.shrink(5.0), source);
        let play = lift.max(if current { 1.0 } else { 0.0 });
        if play > 0.0 {
            let pop = 0.6 + 0.4 * play;
            ui.painter().circle_filled(cover.center(), (18.0 + 3.0 * lift) * pop, Color32::from_black_alpha((140.0 * play) as u8));
            icons::paint(ui.painter(), cover.center(), Icon::Play, 20.0 * pop, Color32::from_white_alpha((255.0 * play) as u8));
        }
        let border = if current { fg() } else if hovered { bd2() } else { bd() };
        ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.0, border), StrokeKind::Inside);
        let left = rect.left() + 11.0;
        line(ui.painter(), pos2(left, rect.top() + 170.0), title, bold(10.0), soft(), 133.0);
        line(ui.painter(), pos2(left, rect.top() + 186.0), subtitle, bold(8.5), muted(), 133.0);
        txt(ui.painter(), pos2(left, rect.top() + 200.0), duration, FontId::proportional(8.0), fg(), 0.32);
        ui.set_opacity(before);
        res.clicked().then(|| res.interact_pointer_pos().is_some_and(|p| p.distance(cover.center()) <= 24.0))
    }

    /// The service chips take the place of the design's search filters.
    fn search_view(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for source in Source::ALL.into_iter().filter(|s| self.enabled(*s)).collect::<Vec<_>>() {
                let active = self.source == source;
                if crate::brand::chip(ui, source, "", active) && !active {
                    self.source = source;
                    self.search();
                }
            }
        });
        ui.add_space(12.0);
        egui::ScrollArea::vertical().id_salt(("search", self.page)).auto_shrink(false).show(ui, |ui| {
            if self.search_collection_section(ui, true) {
                return;
            }
            if self.results.is_some() {
                sec_title(ui, tr("Треки"));
            }
            match &self.results {
                None => empty(ui, tr("Введите запрос и нажмите Enter")),
                Some(Load::Loading) => loading(ui),
                Some(Load::Failed(e)) => empty(ui, e),
                Some(Load::Ready(list)) if list.is_empty() => empty(ui, tr("Треки не найдены")),
                Some(Load::Ready(list)) => {
                    let list = list.clone();
                    let shown = if self.search_show_all { list.len() } else { 10 };
                    self.plain_rows_shown(ui, &list, shown);
                    if list.len() > 10 {
                        ui.add_space(6.0);
                        let label = if self.search_show_all { tr("Свернуть") } else { tr("Показать все") };
                        if chip(ui, label, false) {
                            self.search_show_all = !self.search_show_all;
                        }
                    }
                }
            }
            if self.view != View::Search {
                return;
            }
            ui.add_space(16.0);
            self.search_collection_section(ui, false);
        });
    }

    /// Returns true when a result opens another page.
    fn search_collection_section(&mut self, ui: &mut Ui, artists: bool) -> bool {
        let state = if artists { &self.search_artists } else { &self.search_albums };
        let title = if artists { tr("Артисты") } else { tr("Альбомы") };
        match state {
            Some(Load::Ready(list)) if !list.is_empty() => {
                let list = list.clone();
                sec_title(ui, title);
                if let Some(i) = self.search_shelf(ui, &list, artists) {
                    let item = &list[i];
                    if artists {
                        self.open_artist(item.source, &item.title);
                    } else {
                        self.open_album(item.clone(), Default::default());
                    }
                    return true;
                }
                ui.add_space(16.0);
            }
            Some(Load::Loading) => {
                sec_title(ui, title);
                loading(ui);
            }
            Some(Load::Failed(e)) => {
                sec_title(ui, title);
                ui.label(egui::RichText::new(dynamic(e)).size(9.0).color(muted()));
            }
            _ => {}
        }
        false
    }

    fn search_shelf(&mut self, ui: &mut Ui, list: &[Collection], artists: bool) -> Option<usize> {
        let key = if artists { "Артисты" } else { "Альбомы поиска" };
        let offset = self.glide(ui, key);
        let mut area = egui::ScrollArea::horizontal()
            .id_salt((key, self.page))
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
        if let Some(x) = offset {
            area = area.horizontal_scroll_offset(x);
        }
        let output = area.show(ui, |ui| {
            let mut picked = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for (i, item) in list.iter().enumerate() {
                    let (rect, res) = ui.allocate_exact_size(vec2(150.0, 192.0), Sense::click());
                    if ui.is_rect_visible(rect) {
                        ui.painter().rect_filled(rect, 9.0, if res.hovered() { s3() } else { s2() });
                        let cover = Rect::from_min_size(rect.min + vec2(5.0, 5.0), vec2(140.0, 140.0));
                        self.cover(ui, cover, item.art.as_deref(), CornerRadius::same(if artists { 70 } else { 6 }));
                        crate::brand::badge(ui.painter(), cover.shrink(5.0), item.source);
                        let subtitle = if artists { tr("Артист") } else if item.subtitle.is_empty() { tr("Альбом") } else { &item.subtitle };
                        line(ui.painter(), pos2(rect.left() + 10.0, cover.bottom() + 13.0), &item.title, bold(10.0), soft(), 130.0);
                        line(ui.painter(), pos2(rect.left() + 10.0, cover.bottom() + 29.0), subtitle, FontId::proportional(9.0), muted(), 130.0);
                    }
                    if res.on_hover_text(&item.title).clicked() {
                        picked = Some(i);
                    }
                }
            });
            picked
        });
        self.shelf_arrows(ui, key, output.inner_rect, output.state.clamped_offset().x, output.content_size.x);
        output.inner
    }

    fn collection_view(&mut self, ui: &mut Ui) {
        let Some((c, state)) = &self.collection else { return };
        let (c, state) = (c.clone(), match state {
            Load::Loading => None,
            Load::Failed(e) => Some(Err(e.clone())),
            Load::Ready(list) => Some(Ok(list.clone())),
        });
        let tracks = state.as_ref().and_then(|s| s.as_ref().ok()).cloned().unwrap_or_default();
        let art = c.art.clone().or_else(|| tracks.iter().find_map(|t| t.art.clone()));
        if let Some(release) = self.album_release(&c, &tracks) {
            egui::ScrollArea::vertical().id_salt(("album", self.page)).auto_shrink(false).show(ui, |ui| {
                self.hero(ui, &c.title, Some(c.source), tr("Альбом"), art.as_deref(), &tracks, None);
                page(ui, |ui| match &state {
                    None => loading(ui),
                    Some(Err(e)) => empty(ui, e),
                    Some(Ok(list)) => self.plain_rows(ui, list),
                });
                crate::pages::footer(ui, Some(&Ok(release.clone())));
            });
            return;
        }
        let kind = if c.id.starts_with("artist:") {
            tr("Артист")
        } else if c.id.starts_with("album:") || c.id.starts_with("spotify:album:") {
            tr("Альбом")
        } else {
            tr("Подборка")
        };
        self.hero(ui, &c.shown_title(), Some(c.source), kind, art.as_deref(), &tracks, (c.id == "likes").then_some(Icon::HeartFilled));
        page(ui, |ui| match &state {
            None => loading(ui),
            Some(Err(e)) => empty(ui, e),
            Some(Ok(list)) => self.track_list(ui, list, tr("Здесь пусто")),
        });
    }

    /// The banner of the design's likes page: blurred cover, title, actions.
    fn hero(&mut self, ui: &mut Ui, title: &str, mark: Option<Source>, subtitle: &str, art: Option<&str>, tracks: &[Track], badge: Option<Icon>) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 200.0), Sense::hover());
        ui.painter().rect_filled(rect, 0.0, s3());
        let soft_art = art.and_then(|u| self.art.blurred(ui.ctx(), u));
        let shown = crate::anim::follow(ui.ctx(), egui::Id::unique(("backdrop", art)), soft_art.is_some(), 0.5);
        if let Some(texture) = soft_art {
            // Cover the wide banner with the middle of the square image.
            let h = rect.height() / rect.width() / 2.0;
            let uv = Rect::from_min_max(pos2(0.0, 0.5 - h), pos2(1.0, 0.5 + h));
            ui.painter().image(texture.id(), rect, uv, Color32::from_gray(110).gamma_multiply(shown));
        }
        gradient(ui.painter(), rect, [0, 0, 200, 200]);

        let cover = Rect::from_min_size(pos2(rect.left() + 20.0, rect.bottom() - 110.0), vec2(90.0, 90.0));
        if let Some(icon) = badge {
            self.badge_cover(ui, cover, art, icon);
        } else {
            self.cover(ui, cover, art, CornerRadius::same(8));
        }
        let left = cover.right() + 16.0;
        // The banner is always dark, so its text is white in every theme.
        line(ui.painter(), pos2(left, cover.top() + 14.0), &title.to_uppercase(), display(20.0), Color32::WHITE, rect.right() - left - 20.0);
        let count = if tracks.is_empty() { subtitle.to_string() } else { format!("{subtitle} · {}", tracks_of(tracks.len())) };
        let shift = if let Some(source) = mark {
            crate::brand::mark(ui.painter(), pos2(left + 7.0, cover.top() + 40.0), source, 14.0, false);
            21.0
        } else {
            0.0
        };
        txt(ui.painter(), pos2(left + shift, cover.top() + 40.0), &count, FontId::proportional(9.5), Color32::from_gray(190), 0.4);

        let mut x = left;
        for (name, icon, shuffle) in [(tr("PLAY"), Icon::Play, false), (tr("SHUFFLE"), Icon::Shuffle, true)] {
            let width = width_of(ui.painter(), name, bold(9.0), 0.9) + 44.0;
            let button = Rect::from_min_size(pos2(x, cover.bottom() - 30.0), vec2(width, 30.0));
            let res = ui.interact(button, ui.scope_id().with(name), Sense::click());
            let (fill, color) = if shuffle {
                (Color32::from_white_alpha(if res.hovered() { 60 } else { 30 }), Color32::WHITE)
            } else {
                (Color32::from_gray(if res.hovered() { 210 } else { 255 }), Color32::BLACK)
            };
            ui.painter().rect_filled(button, 15.0, fill);
            icons::paint(ui.painter(), pos2(x + 18.0, button.center().y), icon, 11.0, color);
            txt(ui.painter(), pos2(x + 29.0, button.center().y), name, bold(9.0), color, 0.9);
            if res.clicked() && !tracks.is_empty() {
                if shuffle {
                    self.play_shuffled(tracks.to_vec());
                } else {
                    self.play_list(tracks.to_vec(), 0);
                }
            }
            x += width + 8.0;
        }
    }

    fn history_view(&mut self, ui: &mut Ui) {
        let list = self.recent.clone();
        let art = list.iter().find_map(|t| t.art.clone());
        self.hero(ui, tr("История"), None, tr("Недавно слушали"), art.as_deref(), &list, Some(Icon::Clock));
        page(ui, |ui| {
            if !list.is_empty() && chip(ui, tr("Очистить"), false) {
                self.recent.clear();
                let _ = crate::store::save_tracks("recent.json", &self.recent);
            }
            self.track_list(ui, &list, tr("Вы ещё ничего не слушали"));
        });
    }

    /// A sign on a blurred cover: likes and history.
    fn badge_cover(&mut self, ui: &mut Ui, rect: Rect, art: Option<&str>, icon: Icon) {
        match art.and_then(|u| self.art.blurred(ui.ctx(), u)) {
            Some(texture) => {
                egui::Image::new(&texture).corner_radius(8).tint(Color32::from_gray(190)).paint_at(ui, rect);
            }
            None => {
                ui.painter().rect_filled(rect, 8.0, s3());
            }
        }
        icons::paint(ui.painter(), rect.center(), icon, rect.width() * 0.42, Color32::WHITE);
    }

    fn likes_view(&mut self, ui: &mut Ui) {
        let all = self.likes(None);
        let shown = self.likes(self.likes_filter);
        let local = self.likes(Some(None));
        let mut filters = vec![(None, tr("Все"), all.tracks.len()), (Some(None), "Untitled", local.tracks.len())];
        for source in [Source::Spotify, Source::SoundCloud, Source::Yandex] {
            if self.liked.contains_key(&source) && self.enabled(source) {
                let filter = Some(Some(source));
                filters.push((filter, short(source), self.likes(filter).tracks.len()));
            }
        }
        let waiting = self.liked.values().any(|l| matches!(l, Load::Loading));
        let failed: Vec<String> = self.liked.values().filter_map(|l| match l {
            Load::Failed(e) => Some(e.clone()),
            _ => None,
        }).collect();

        let art = all.tracks.iter().find_map(|t| t.art.clone());
        self.hero(ui, tr("Понравившиеся треки"), None, tr("Все сервисы"), art.as_deref(), &shown.tracks, Some(Icon::HeartFilled));
        page(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (filter, name, count) in filters {
                    let active = self.likes_filter == filter;
                    let clicked = match filter {
                        Some(Some(source)) => crate::brand::chip(ui, source, &count.to_string(), active),
                        _ => chip(ui, &format!("{name}  {count}"), active),
                    };
                    if clicked {
                        self.likes_filter = filter;
                    }
                }
                if waiting {
                    ui.add(egui::Spinner::new().size(14.0).color(fg()));
                }
            });
            ui.add_space(8.0);
            for e in &failed {
                ui.label(egui::RichText::new(dynamic(e)).size(9.0).color(muted()));
            }
            self.track_rows(ui, &shown.tracks, Some(&shown.services), if waiting { tr("Загружаем лайки…") } else { tr("Пока пусто") });
        });
    }

    fn track_list(&mut self, ui: &mut Ui, list: &[Track], nothing: &str) {
        self.track_rows(ui, list, None, nothing);
    }

    fn track_rows(&mut self, ui: &mut Ui, list: &[Track], services: Option<&[Vec<Source>]>, nothing: &str) {
        if list.is_empty() {
            empty(ui, nothing);
            return;
        }
        let mut action = None;
        let queue_view = self.view == View::Queue;
        egui::ScrollArea::vertical().id_salt(("tracks", self.page, self.likes_filter)).auto_shrink(false).show_rows(ui, 52.0, list.len(), |ui, range| {
            for i in range {
                let track = &list[i];
                let playing = self.current.as_ref().is_some_and(|c| c.same(track)
                    || services.is_some() && crate::likes::same_recording(c, track)) && (!queue_view || i == self.index);
                let badges = services.map_or(&[] as &[Source], |all| &all[i]);
                if let Some(a) = self.row(ui, i, track, playing, badges) {
                    action = Some(a);
                }
            }
        });
        if let Some(a) = action {
            self.act(list, a, queue_view);
        }
    }

    /// Rows inside a page that scrolls as a whole.
    pub(crate) fn plain_rows(&mut self, ui: &mut Ui, list: &[Track]) {
        self.plain_rows_shown(ui, list, list.len());
    }

    fn plain_rows_shown(&mut self, ui: &mut Ui, list: &[Track], shown: usize) {
        let mut action = None;
        for (i, track) in list.iter().take(shown).enumerate() {
            let playing = self.current.as_ref().is_some_and(|c| c.same(track));
            if let Some(a) = self.row(ui, i, track, playing, &[]) {
                action = Some(a);
            }
        }
        if let Some(a) = action {
            self.act(list, a, false);
        }
    }

    fn act(&mut self, list: &[Track], action: RowAction, queue_view: bool) {
        match action {
            RowAction::Play(i) if queue_view => self.play_at(i),
            RowAction::Play(i) => self.play_list(list.to_vec(), i),
            RowAction::PlayVersion(i, source) => {
                if let Some(track) = self.remote_like(&list[i], source).cloned() {
                    let mut queue = list.to_vec();
                    queue[i] = track;
                    self.play_list(queue, i);
                }
            }
            RowAction::Like(i) => self.like(list[i].clone()),
            RowAction::Artist(i, name) => self.open_artist(list[i].source, &name),
            RowAction::Enqueue(i) => {
                self.pin_vibe_track(&list[i]);
                self.queue.push(list[i].clone());
                if self.current.is_none() {
                    self.play_at(self.queue.len() - 1);
                }
            }
        }
    }

    fn row(&mut self, ui: &mut Ui, i: usize, track: &Track, playing: bool, badges: &[Source]) -> Option<RowAction> {
        let (slot, res) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
        // A pointer resting on a row is a likely click: get the address now.
        if res.hovered() && ui.input(|i| i.pointer.is_still()) {
            crate::ytmusic::prepare(track);
        }
        let rect = Rect::from_min_size(slot.min, vec2(slot.width(), 50.0));
        let hovered = ui.rect_contains_pointer(rect);
        let lit = crate::anim::follow(ui.ctx(), ui.scope_id().with(("row", i)), hovered || playing, 0.16);
        if lit > 0.0 {
            ui.painter().rect_filled(rect, 8.0, s2().gamma_multiply(lit));
        }
        let mid = rect.center().y;
        centred(ui.painter(), pos2(rect.left() + 17.0, mid), &(i + 1).to_string(), FontId::proportional(9.0), fg(), 0.0);
        let art = Rect::from_min_size(rect.min + vec2(36.0, 6.0), vec2(38.0, 38.0));
        self.cover(ui, art, track.art.as_deref(), CornerRadius::same(5));
        crate::brand::badge(ui.painter(), art, track.source);

        let left = rect.left() + 84.0;
        let width = rect.right() - 230.0 - left;
        let title_color = if playing { fg() } else { soft() };
        line(ui.painter(), pos2(left, rect.top() + 16.0), &track.title, bold(11.0), title_color, width);
        let mut action = None;
        // Each artist's name opens that artist's card.
        let at = pos2(left, rect.top() + 33.0);
        let (name, _) = crate::names::links(ui, at, &track.artist, FontId::proportional(9.5), muted(), width, ("row", i));
        if let Some(name) = name {
            action = Some(RowAction::Artist(i, name));
        }

        let duration = time(track.duration);
        let duration_width = width_of(ui.painter(), &duration, FontId::proportional(9.0), 0.0);
        txt(ui.painter(), pos2(rect.right() - 46.0 - duration_width, mid), &duration, FontId::proportional(9.0), fg(), 0.0);

        let liked = self.is_favorite(track);
        let like = Rect::from_center_size(pos2(rect.right() - 106.0, mid), vec2(28.0, 28.0));
        let heart = if liked { Icon::HeartFilled } else { Icon::Heart };
        // The heart swells for a moment when a like is made.
        let beat = crate::anim::follow(ui.ctx(), egui::Id::unique(("beat", track.source, &track.id)), liked, 0.35);
        let size = 12.0 + if liked { 7.0 * (beat * std::f32::consts::PI).sin() } else { 0.0 };
        let like_res = ui.interact(like, ui.scope_id().with(("like", i)), Sense::click());
        if hovered || liked || !badges.is_empty() {
            paint_icon_button(ui, &like_res, heart, size, if liked { fg() } else { muted() });
        }
        self.like_context(&like_res, track);
        if like_res.clicked() {
            action = Some(RowAction::Like(i));
        }
        for (j, &source) in badges.iter().enumerate() {
            let center = like.center() - vec2(27.0 + j as f32 * 19.0, 0.0);
            let badge = ui.interact(Rect::from_center_size(center, vec2(18.0, 28.0)),
                ui.scope_id().with(("liked-on", i, source)), Sense::click())
                .on_hover_text(trf!("Лайк в {} · включить эту версию", source.name()));
            crate::brand::mark(ui.painter(), center, source, if badge.hovered() { 15.0 } else { 13.0 }, false);
            if badge.clicked() {
                action = Some(RowAction::PlayVersion(i, source));
            }
        }
        let add = like.translate(vec2(-30.0 - badges.len() as f32 * 19.0, 0.0));
        if hovered && self.view != View::Queue && icon_button(ui, add, ("add", i), Icon::Plus, 12.0, muted()) {
            action = Some(RowAction::Enqueue(i));
        }
        // Three dots open the same menu as a right click.
        let dots = Rect::from_center_size(pos2(rect.right() - 22.0, mid), vec2(26.0, 26.0));
        let dots_id = ui.scope_id().with(("dots", i));
        let dots_res = ui.interact(dots, dots_id, Sense::click());
        let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&dots_res));
        if hovered || open {
            if dots_res.hovered() || open {
                ui.painter().circle_filled(dots.center(), 13.0, s4());
            }
            for dx in [-5.0, 0.0, 5.0] {
                ui.painter().circle_filled(dots.center() + vec2(dx, 0.0), 1.6, if dots_res.hovered() || open { fg() } else { g8() });
            }
            self.track_button_menu(&dots_res, track);
        }
        if res.clicked() && action.is_none() && !dots_res.clicked() {
            action = Some(RowAction::Play(i));
        }
        self.track_context(&res, track);
        action
    }

    pub fn cover(&mut self, ui: &mut Ui, rect: Rect, url: Option<&str>, radius: CornerRadius) {
        if !ui.is_rect_visible(rect) {
            return;
        }
        let texture = url.and_then(|u| self.art.get(ui.ctx(), u));
        let id = egui::Id::unique(("art", url));
        let shown = crate::anim::follow(ui.ctx(), id, texture.is_some(), 0.35);
        if texture.is_none() || shown < 1.0 {
            ui.painter().rect_filled(rect, radius, s3());
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "U", display(rect.width() * 0.35), s4());
        }
        if let Some(texture) = texture {
            let tint = Color32::WHITE.gamma_multiply(shown);
            egui::Image::new(&texture).corner_radius(radius).tint(tint).paint_at(ui, rect);
        }
    }
}

/// The service a home row belongs to, and its title without that name.
fn row_mark(title: &str) -> (Option<Source>, &str) {
    for (prefix, source) in [("SoundCloud · ", Source::SoundCloud), ("Spotify · ", Source::Spotify), ("YouTube · ", Source::YouTube)] {
        if let Some(rest) = title.strip_prefix(prefix) {
            return (Some(source), rest);
        }
    }
    match title {
        "Чарт Яндекс Музыки" => (Some(Source::Yandex), "Чарт"),
        other => (None, other),
    }
}

/// A pill button in the style of the design's filters.
pub fn chip(ui: &mut Ui, name: &str, active: bool) -> bool {
    let width = width_of(ui.painter(), name, bold(9.0), 0.54) + 24.0;
    let (rect, res) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click());
    let border = if active { fg() } else if res.hovered() { bd2() } else { bd() };
    let on = crate::anim::follow(ui.ctx(), res.id, active, 0.2);
    ui.painter().rect(rect, 11.0, fg().gamma_multiply(on), Stroke::new(1.0, border), StrokeKind::Inside);
    let color = if active { bg() } else if res.hovered() { soft() } else { muted() };
    centred(ui.painter(), rect.center(), name, bold(9.0), color, 0.54);
    res.clicked()
}

pub fn short(source: Source) -> &'static str {
    match source {
        Source::Yandex => tr("Яндекс"),
        other => tr(other.name()),
    }
}

/// The 18 px padding of the design's content area.
pub(crate) fn page(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .inner_margin(egui::Margin { left: 18, right: 18, top: 18, bottom: 0 })
        .show(ui, contents);
}

fn sec_title(ui: &mut Ui, title: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    txt(ui.painter(), pos2(rect.left(), rect.top() + 9.0), &title.to_uppercase(), FontId::proportional(9.0), muted(), 1.62);
}

fn galley(p: &egui::Painter, s: &str, font: FontId, color: Color32, spacing: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), font, color);
    job.sections[0].format.extra_letter_spacing = spacing;
    p.layout_job(job)
}

pub fn width_of(p: &egui::Painter, s: &str, font: FontId, spacing: f32) -> f32 {
    galley(p, s, font, fg(), spacing).size().x
}

/// Letter spaced text, anchored at its left middle.
pub fn txt(p: &egui::Painter, left_center: egui::Pos2, s: &str, font: FontId, color: Color32, spacing: f32) {
    let g = galley(p, s, font, color, spacing);
    p.galley(left_center - vec2(0.0, g.size().y / 2.0), g, color);
}

pub fn centred(p: &egui::Painter, center: egui::Pos2, s: &str, font: FontId, color: Color32, spacing: f32) {
    let g = galley(p, s, font, color, spacing);
    p.galley(center - g.size() / 2.0, g, color);
}

/// One line of text, cut with an ellipsis at `width`. Returns the width used.
pub fn line(p: &egui::Painter, left_center: egui::Pos2, s: &str, font: FontId, color: Color32, width: f32) -> f32 {
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let galley = p.layout_job(job);
    let used = galley.size().x;
    p.galley(left_center - vec2(0.0, galley.size().y / 2.0), galley, color);
    used
}

/// A round transparent button that lights up on hover.
pub fn icon_button(
    ui: &mut Ui,
    rect: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    icon: Icon,
    size: f32,
    color: Color32,
) -> bool {
    icon_response(ui, rect, id, icon, size, color).clicked()
}

pub fn icon_response(
    ui: &mut Ui,
    rect: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    icon: Icon,
    size: f32,
    color: Color32,
) -> egui::Response {
    let res = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    paint_icon_button(ui, &res, icon, size, color);
    res
}

fn paint_icon_button(ui: &Ui, res: &egui::Response, icon: Icon, size: f32, color: Color32) {
    let rect = res.rect;
    let lit = crate::anim::follow(ui.ctx(), res.id, res.hovered(), 0.15);
    if lit > 0.0 {
        ui.painter().circle_filled(rect.center(), rect.width() / 2.0 * (0.7 + 0.3 * lit), s3().gamma_multiply(lit));
    }
    let press = if res.is_pointer_button_down_on() { 0.86 } else { 1.0 };
    icons::paint(ui.painter(), rect.center(), icon, size * (1.0 + 0.1 * lit) * press, if res.hovered() { fg() } else { color });
}

fn gradient(p: &egui::Painter, rect: Rect, corners: [u8; 4]) {
    let mut mesh = egui::Mesh::default();
    for (pos, alpha) in [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()].into_iter().zip(corners) {
        let [r, g, b, _] = bg().to_array();
        mesh.colored_vertex(pos, Color32::from_rgba_unmultiplied(r, g, b, alpha));
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(mesh);
}

pub(crate) fn fade_down(p: &egui::Painter, rect: Rect, top: u8, bottom: u8) {
    gradient(p, rect, [top, top, bottom, bottom]);
}

/// The small circle in the window frame that turns while something loads.
pub(crate) fn load_dot(ui: &mut Ui, center: egui::Pos2, on: bool) {
    let shown = ui.ctx().animate_bool_with_time(ui.scope_id().with("load-dot"), on, 0.2);
    if shown > 0.0 {
        // A faint ring with a bright three-quarter arc running round it.
        let turn = ui.input(|i| i.time) as f32 * 6.0;
        let arc = (0..=24).map(|i| center + 5.5 * egui::Vec2::angled(turn + i as f32 / 24.0 * 4.7)).collect();
        ui.painter().circle_stroke(center, 5.5, Stroke::new(1.6, fg().gamma_multiply(0.18 * shown)));
        ui.painter().add(egui::Shape::line(arc, Stroke::new(1.6, fg().gamma_multiply(shown))));
        ui.ctx().request_repaint();
    }
}

pub(crate) fn loading(ui: &mut Ui) {
    ui.vertical_centered(|ui| {
        ui.add_space(80.0);
        ui.add(egui::Spinner::new().size(18.0).color(fg()));
    });
}

/// The «U» tile with a spaced caption.
pub(crate) fn empty(ui: &mut Ui, message: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(80.0);
        let (tile, _) = ui.allocate_exact_size(vec2(52.0, 52.0), Sense::hover());
        ui.painter().rect_filled(tile, 10.0, s2());
        ui.painter().text(tile.center(), Align2::CENTER_CENTER, "U", display(22.0), s4());
        ui.add_space(14.0);
        ui.label(egui::RichText::new(dynamic(message).to_uppercase()).size(9.5).color(muted()));
    });
}

pub fn time(seconds: f64) -> String {
    if seconds <= 0.0 {
        return "0:00".into();
    }
    let s = seconds as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod order_tests {
    use super::reorder;

    #[test]
    fn dragging_moves_one_tile() {
        let keys = || ["a", "b", "c", "d"].map(String::from).to_vec();
        let all = ["a", "b", "c", "d"];
        assert_eq!(reorder(keys(), &all, "c".into(), 0), ["c", "a", "b", "d"]);
        assert_eq!(reorder(keys(), &all, "a".into(), 4), ["b", "c", "d", "a"]);
        // Dropped where it already is.
        assert_eq!(reorder(keys(), &all, "b".into(), 1), ["a", "b", "c", "d"]);
        assert_eq!(reorder(keys(), &all, "b".into(), 2), ["a", "b", "c", "d"]);
        // With "c" filtered out of sight.
        assert_eq!(reorder(keys(), &["a", "b", "d"], "d".into(), 1), ["a", "d", "b", "c"]);
    }
}
