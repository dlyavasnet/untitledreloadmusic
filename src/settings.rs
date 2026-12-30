//! The settings page: profile, appearance, playback, accounts and keys.

use crate::{
    app::App,
    model::Source,
    profile,
    sources,
    theme::*,
    views::{centred, icon_button, line, txt, width_of},
    icons::Icon,
};
use crate::{i18n::{Lang, tr}, sys::keys};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

const WIDTH: f32 = 600.0;
pub const SCALES: (f32, f32) = (0.7, 1.6);

impl App {
    /// Settings in a window over whatever is on screen.
    pub fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let screen = ctx.content_rect();
        let width = WIDTH.min(screen.width() - 90.0);
        let height = (screen.height() - 110.0).max(240.0);
        let frame = egui::Frame::new().fill(bg()).stroke(Stroke::new(1.0, bd2())).corner_radius(18).inner_margin(18);
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("settings-window")).frame(frame).show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let (head, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
            line(ui.painter(), head.left_center(), tr("Настройки"), display(16.0), fg(), width - 60.0);
            let button = Rect::from_center_size(pos2(head.right() - 14.0, head.center().y), vec2(28.0, 28.0));
            close = icon_button(ui, button, "close-settings", Icon::Close, 12.0, muted());
            ui.add_space(6.0);
            // Just opened: nothing was drawn here on the frame before.
            let frame_now = ctx.cumulative_frame_nr();
            let seen = egui::Id::unique("settings-seen");
            let fresh = ctx.data(|d| d.get_temp::<u64>(seen)).is_none_or(|last| last + 1 < frame_now);
            ctx.data_mut(|d| d.insert_temp(seen, frame_now));
            let mut area = egui::ScrollArea::vertical().id_salt("settings").max_height(height).min_scrolled_height(height);
            if fresh {
                area = area.vertical_scroll_offset(0.0);
            }
            area.show(ui, |ui| {
                ui.set_width(width);
                self.profile_card(ui);
                self.language_card(ui);
                self.services_card(ui);
                self.spotify_engine_card(ui);
                if cfg!(target_os = "macos") { self.network_card(ui); }
                self.appearance_card(ui);
                self.playback_card(ui);
                ui.add_space(12.0);
                if self.onboarding.is_none() && pill(ui, tr("Первоначальная настройка"), false) {
                    self.open_onboarding();
                }
                keys_card(ui);
                about(ui);
                ui.add_space(8.0);
            });
        });
        // The cross, Esc, or a click beside the window.
        if close || modal.should_close() {
            self.settings_open = false;
            self.save_config();
        }
    }

    fn services_card(&mut self, ui: &mut Ui) {
        title(ui, tr("Библиотеки и подключения"));
        card(ui, |ui| {
            for (i, source) in Source::ALL.into_iter().enumerate() {
                if i > 0 {
                    divider(ui);
                }
                let on = self.enabled(source);
                let account = Source::ACCOUNTS.contains(&source);
                let signed = account && sources::signed_in(source, &self.config);
                let note = match source {
                    Source::Yandex => tr("Плейлисты, лайки и поиск · полные треки с Плюсом"),
                    Source::Spotify => tr("Медиатека и воспроизведение Spotify"),
                    Source::SoundCloud => tr("Плейлисты, лайки и поиск SoundCloud"),
                    Source::YouTube => tr("Поиск и миксы · аккаунт не требуется"),
                };
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
                crate::brand::mark(ui.painter(), pos2(row.left() + 13.0, row.top() + 11.0), source, 22.0, !on);
                let left = row.left() + 34.0;
                let controls_width = if account { 160.0 } else { 48.0 };
                let text_width = (row.right() - controls_width - left - 12.0).max(0.0);
                line(ui.painter(), pos2(left, row.top() + 8.0), tr(source.name()), label(11.0), fg(), text_width);
                if account {
                    let dot = if signed { Color32::from_rgb(0x5c, 0xff, 0x00) } else { s4() };
                    ui.painter().circle_filled(pos2(left + 3.0, row.top() + 23.0), 3.0, dot);
                    line(ui.painter(), pos2(left + 11.0, row.top() + 23.0),
                        if signed { tr("Аккаунт подключён") } else { tr("Аккаунт не подключён") },
                        FontId::proportional(9.0), muted(), text_width - 11.0);
                }
                line(ui.painter(), pos2(left, row.top() + if account { 39.0 } else { 25.0 }),
                    note, FontId::proportional(9.0), muted(), text_width);

                let controls = Rect::from_min_max(pos2(row.right() - controls_width, row.top()), row.max);
                let mut slot = ui.new_child(egui::UiBuilder::new().id_salt(("service-controls", source))
                    .max_rect(controls).layout(egui::Layout::right_to_left(egui::Align::Center)));
                slot.spacing_mut().item_spacing.x = 10.0;
                if switch(&mut slot, on) {
                    self.set_enabled(source, !on);
                }
                if account {
                    if self.signing_in.contains(&source) {
                        pill(&mut slot, tr("Ждём вход…"), false);
                    } else if signed {
                        if pill(&mut slot, tr("Выйти"), false) {
                            self.sign_out(source);
                        }
                    } else if pill(&mut slot, tr("Войти"), true) {
                        self.sign_in(source);
                    }
                }

            }
        });
    }

    /// The round photo, or the first letter of the name.
    pub fn avatar_circle(&mut self, ui: &mut Ui, center: egui::Pos2, radius: f32) {
        let rect = Rect::from_center_size(center, vec2(radius, radius) * 2.0);
        let ground = crate::emoji::swatch(self.config.avatar_color);
        if !self.config.avatar_emoji.is_empty() {
            ui.painter().circle_filled(center, radius, ground.unwrap_or(Color32::from_gray(0x2a)));
            if let Some(texture) = crate::emoji::texture(ui.ctx(), &self.config.avatar_emoji) {
                let side = radius * 1.3;
                ui.painter().image(
                    texture.id(),
                    Rect::from_center_size(center, vec2(side, side)),
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            return;
        }
        match &self.avatar {
            Some(texture) => {
                egui::Image::new(texture).corner_radius(CornerRadius::same(radius.min(127.0) as u8)).paint_at(ui, rect);
            }
            None => {
                let letter = self.config.name.chars().next().map_or("U".into(), |c| c.to_uppercase().to_string());
                ui.painter().circle_filled(center, radius, ground.unwrap_or_else(s4));
                let ink = if ground.is_some() { Color32::WHITE } else { fg() };
                ui.painter().text(center, Align2::CENTER_CENTER, letter, display(radius * 0.85), ink);
            }
        }
    }

    fn profile_card(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::hover());
            let center = pos2(row.left() + 42.0, row.center().y);
            self.avatar_circle(ui, center, 42.0);
            let photo = ui.interact(Rect::from_center_size(center, vec2(84.0, 84.0)), ui.scope_id().with("photo"), Sense::click());
            if photo.hovered() {
                ui.painter().circle_filled(center, 42.0, Color32::from_black_alpha(150));
                centred(ui.painter(), center, tr("СМЕНИТЬ"), bold(8.0), Color32::WHITE, 1.0);
            }
            if photo.clicked() {
                self.choose_avatar();
            }

            let field = Rect::from_min_size(pos2(row.left() + 104.0, row.top() + 12.0), vec2(row.width() - 104.0, 32.0));
            ui.painter().rect(field, 8.0, s3(), Stroke::new(1.0, bd()), StrokeKind::Inside);
            let edit = egui::TextEdit::singleline(&mut self.config.name)
                .hint_text(egui::RichText::new(tr("Ваше имя")).color(faint()))
                .font(label(13.0))
                .char_limit(28)
                .frame(egui::Frame::NONE)
                .align(Align2::LEFT_CENTER);
            if ui.put(field.shrink2(vec2(12.0, 4.0)), edit).lost_focus() {
                self.save_config();
            }
            ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(field.left(), field.bottom() + 8.0), vec2(field.width(), 26.0))), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if pill(ui, tr("Выбрать фото"), true) {
                        self.choose_avatar();
                    }
                    if (self.avatar.is_some() || !self.config.avatar_emoji.is_empty()) && pill(ui, tr("Убрать"), false) {
                        self.remove_avatar();
                    }
                });
            });
            hint(ui, tr("Хранится только на этом компьютере. Картинку можно просто перетащить в окно."));
        });
    }

    /// The chosen language takes effect with the next frame.
    pub fn set_language(&mut self, lang: Lang) {
        crate::i18n::set(lang);
        self.config.language = Some(lang);
        self.save_config();
        self.ctx.request_repaint();
    }

    fn language_card(&mut self, ui: &mut Ui) {
        title(ui, tr("Язык"));
        card(ui, |ui| {
            setting(ui, tr("Язык интерфейса"), tr("Меняется сразу, без перезапуска"), |_| {});
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for lang in Lang::ALL {
                    if pill(ui, lang.name(), lang == crate::i18n::lang()) {
                        self.set_language(lang);
                    }
                }
            });
        });
    }

    fn appearance_card(&mut self, ui: &mut Ui) {
        title(ui, tr("Внешний вид"));
        card(ui, |ui| {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 66.0), Sense::hover());
            let tile = (row.width() - 30.0) / 4.0;
            // Background, panel and text colour of each theme.
            let swatches = [(0x000000, 0x1e1e1e, 0xffffff), (0x000000, 0x0a0a0a, 0xaaaaaa), (0xf5f5f5, 0xdddddd, 0x111111), (0xf2ece4, 0xddd3c5, 0x3a2a1a)];
            for (i, (name, (back, panel, ink_color))) in THEMES.iter().zip(swatches).enumerate() {
                let rect = Rect::from_min_size(pos2(row.left() + i as f32 * (tile + 10.0), row.top()), vec2(tile, 66.0));
                let res = ui.interact(rect, ui.scope_id().with(name), Sense::click());
                let hex = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
                let active = self.config.theme == i;
                let border = if active { fg() } else if res.hovered() { bd2() } else { bd() };
                ui.painter().rect(rect, 10.0, hex(back), Stroke::new(if active { 2.0 } else { 1.0 }, border), StrokeKind::Inside);
                let sample = Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(tile - 20.0, 18.0));
                ui.painter().rect_filled(sample, 5.0, hex(panel));
                ui.painter().circle_filled(pos2(sample.left() + 10.0, sample.center().y), 4.0, hex(ink_color));
                centred(ui.painter(), pos2(rect.center().x, rect.bottom() - 17.0), tr(name), bold(9.0), hex(ink_color), 0.5);
                if res.clicked() {
                    self.config.theme = i;
                    set(ui.ctx(), i);
                    self.save_config();
                }
            }
            ui.add_space(12.0);
            if pill(ui, tr("Своя тема"), self.config.theme == CUSTOM_THEME) {
                self.config.theme = CUSTOM_THEME;
                set_config(ui.ctx(), &self.config);
                self.save_config();
            }
            if self.config.theme == CUSTOM_THEME {
                ui.add_space(10.0);
                let mut changed = false;
                ui.horizontal_wrapped(|ui| {
                    for (name, color) in [
                        (tr("Фон"), &mut self.config.custom_colors.background),
                        (tr("Панели"), &mut self.config.custom_colors.surface),
                        (tr("Текст и акцент"), &mut self.config.custom_colors.foreground),
                    ] {
                        ui.label(name);
                        changed |= ui.color_edit_button_srgb(color).changed();
                        ui.add_space(12.0);
                    }
                });
                if changed {
                    set_config(ui.ctx(), &self.config);
                    self.save_config();
                }
            }
            divider(ui);
            self.font_controls(ui);
            divider(ui);

            setting(ui, tr("Масштаб интерфейса"), &keys(tr("⌘ +  и  ⌘ −  работают везде, ⌘ 0 возвращает 100%")), |_| {});
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for percent in [80, 90, 100, 110, 125, 150] {
                    let value = percent as f32 / 100.0;
                    if pill(ui, &format!("{percent}%"), (self.config.scale - value).abs() < 0.005) {
                        self.set_scale(value);
                    }
                }
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().slider_width = ui.available_width() - 60.0;
                let mut value = self.scale_drag.unwrap_or(self.config.scale) * 100.0;
                let res = ui.add(egui::Slider::new(&mut value, SCALES.0 * 100.0..=SCALES.1 * 100.0).step_by(5.0).show_value(false));
                ui.add_space(10.0);
                ui.label(egui::RichText::new(format!("{value:.0}%")).font(bold(11.0)));
                // Applied on release: rescaling under the pointer would move the slider.
                if res.dragged() {
                    self.scale_drag = Some(value / 100.0);
                } else if res.drag_stopped() || res.changed() {
                    self.scale_drag = None;
                    self.set_scale(value / 100.0);
                }
            });
            divider(ui);
            setting(ui, tr("Компактная боковая панель"), &keys(tr("Только значки. Быстро переключается ⌘ B")), |ui| {
                if switch(ui, self.config.compact_sidebar) {
                    self.config.compact_sidebar = !self.config.compact_sidebar;
                    self.save_config();
                }
            });
        });
    }

    fn font_controls(&mut self, ui: &mut Ui) {
        let selected = self.config.font.as_ref().map_or(tr("UNTITLED (по умолчанию)"), |font| font.name.as_str()).to_owned();
        ui.label(egui::RichText::new(tr("Шрифт интерфейса")).font(bold(11.0)));
        ui.add_space(8.0);
        let mut selected_font = self.config.font.clone();
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("interface-font")
                .selected_text(selected).width(220.0).height(250.0)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    let id = egui::Id::unique("font-search");
                    let mut query = ui.data_mut(|data| data.get_temp::<String>(id).unwrap_or_default());
                    ui.add(egui::TextEdit::singleline(&mut query).hint_text(tr("Найти шрифт")));
                    ui.data_mut(|data| data.insert_temp(id, query.clone()));
                    let query = query.trim().to_lowercase();
                    if ui.selectable_value(&mut selected_font, None, tr("UNTITLED (по умолчанию)")).clicked() {
                        ui.close();
                    }
                    for font in system_fonts().iter().filter(|font| font.name.to_lowercase().contains(&query)) {
                        if ui.selectable_value(&mut selected_font, Some(font.clone()), &font.name).clicked() {
                            ui.close();
                        }
                    }
                });
            ui.add_space(8.0);
            if pill(ui, tr("Загрузить OTF / TTF"), false) {
                self.task(|| {
                    let picked = crate::sys::pick_font(tr("Выберите шрифт"));
                    let result = picked.map(|path| import_font(&path));
                    Box::new(move |app| match result {
                        Some(Ok(font)) => {
                            app.config.font = Some(font);
                            apply_font(&app.ctx, app.config.font.as_ref());
                            app.save_config();
                        }
                        Some(Err(error)) => app.notify(crate::toast::Kind::Error, error),
                        None => {}
                    })
                });
            }
        });
        if selected_font != self.config.font {
            self.config.font = selected_font;
            apply_font(ui.ctx(), self.config.font.as_ref());
            self.save_config();
        }
    }

    fn spotify_engine_card(&mut self, ui: &mut Ui) {
        title(ui, tr("Движок Spotify"));
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(if cfg!(windows) { "WebView2" } else { "WebKit" }).strong().size(11.0).color(fg()));
                if !cfg!(windows) {
                    ui.label(egui::RichText::new(tr("Рекомендовано")).size(9.0)
                        .color(Color32::from_rgb(0x5c, 0xff, 0x00)).background_color(s3()));
                }
                ui.label(egui::RichText::new(tr("Нужен Premium")).size(9.0).color(soft()).background_color(s3()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(if self.config.spotify_browser { "—" } else { tr("Выбран") });
                });
            });
            if !cfg!(windows) {
                hint(ui, tr("Основной движок Spotify"));
            }
            divider(ui);
            setting(ui, tr("Скрытый браузер"), tr("Spotify Free и Premium · Firefox"), |ui| {
                if ui.add_enabled_ui(!self.spotify_reloading, |ui| switch(ui, self.config.spotify_browser)).inner {
                    self.set_spotify_browser(!self.config.spotify_browser);
                }
            });
            if self.config.spotify_browser {
                hint(ui, tr("Войдите в Spotify в отдельном профиле Firefox. Для WebKit нужен Premium."));
                if !crate::spotify_browser::configured() {
                    if crate::spotify_browser::available() {
                        if ui.add_enabled(!self.signing_in.contains(&Source::Spotify), egui::Button::new(tr("Подключить Spotify"))).clicked() {
                            self.sign_in(Source::Spotify);
                        }
                    } else {
                        ui.hyperlink_to(tr("Установить Firefox"), "https://www.mozilla.org/firefox/new/");
                    }
                }
            }
            if sources::likes_signed_in(Source::Spotify, &self.config) {
                divider(ui);
                ui.horizontal(|ui| {
                    let enabled = self.enabled(Source::Spotify) && !self.spotify_reloading
                        && !self.pending_likes.contains(&Source::Spotify);
                    if ui.add_enabled(enabled, egui::Button::new(tr("Перезагрузить плеер"))).clicked() {
                        self.reload_spotify();
                    }
                    if self.spotify_reloading {
                        ui.spinner();
                        ui.label(tr("Обновляем медиатеку"));
                    } else if let Some(crate::app::Load::Ready(tracks)) = self.liked.get(&Source::Spotify) {
                        ui.label(format!("{} {}", tracks.len(), tr("треков сохранено")));
                    }
                });
                hint(ui, tr("Spotify перезапустится с сохранённым входом. Лайки и плейлисты обновятся в фоне."));
            }

        });
    }

    fn network_card(&mut self, ui: &mut Ui) {
        title(ui, tr("Сеть"));
        card(ui, |ui| {
            setting(ui, tr("Zapret внутри плеера"), tr("Spotify, SoundCloud и YouTube · только для этого приложения"), |ui| {
                if ui.add_enabled_ui(self.signing_in.is_empty(), |ui| switch(ui, self.config.zapret)).inner {
                    self.set_zapret(!self.config.zapret);
                }
            });
            hint(ui, tr("При смене режима воспроизведение приостановится. Вход откроется в окне плеера."));
            if self.config.zapret {
                ui.add_space(8.0);
                if ui.button(tr("Проверить подключение")).clicked() {
                    self.network_check = Some(tr("Проверяем…").into());
                    self.task(|| {
                        let result = crate::network::check();
                        Box::new(move |app| {
                            if app.config.zapret { app.network_check = Some(result); }
                        })
                    });
                }
                if let Some(result) = &self.network_check { hint(ui, result); }
            }
        });
    }

    fn playback_card(&mut self, ui: &mut Ui) {
        title(ui, tr("Воспроизведение"));
        card(ui, |ui| {
            setting(ui, tr("Автовоспроизведение"), tr("Следующий трек включается сам"), |ui| {
                if switch(ui, self.config.autoplay) {
                    self.config.autoplay = !self.config.autoplay;
                    self.save_config();
                }
            });
            divider(ui);
            setting(ui, "Discord Rich Presence", tr("Показывать трек в Discord"), |ui| {
                if switch(ui, self.config.discord) {
                    self.config.discord = !self.config.discord;
                    self.save_config();
                }
            });
            divider(ui);
            ui.label(egui::RichText::new(tr("История прослушиваний")).font(bold(11.0)).color(fg()));
            hint(ui, tr("Ссылка, число прослушиваний и время по каждому треку. Файл хранится только на этом компьютере."));
            ui.add_space(10.0);
            if pill(ui, tr("Показать файл"), false) {
                let _ = crate::sys::reveal(&crate::plays::location());
            }
        });
    }


}

fn title(ui: &mut Ui, name: &str) {
    ui.add_space(24.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    txt(ui.painter(), pos2(rect.left() + 4.0, rect.top() + 7.0), &name.to_uppercase(), label(9.5), muted(), 1.7);
}

fn card(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(s1())
        .stroke(Stroke::new(1.0, bd()))
        .corner_radius(14)
        .inner_margin(18)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            contents(ui);
        });
}

fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, bd()));
}

fn hint(ui: &mut Ui, message: &str) {
    ui.add_space(10.0);
    ui.label(egui::RichText::new(message).size(9.0).color(faint()));
}

/// A name with its explanation on the left and a control on the right.
fn setting(ui: &mut Ui, name: &str, description: &str, control: impl FnOnce(&mut Ui)) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    line(ui.painter(), pos2(row.left(), row.top() + 8.0), name, bold(11.0), fg(), row.width() - 60.0);
    line(ui.painter(), pos2(row.left(), row.top() + 25.0), description, FontId::proportional(9.0), muted(), row.width() - 60.0);
    let right = Rect::from_min_max(pos2(row.right() - 48.0, row.top()), row.max);
    // A child that does not move the cursor: an empty control must not pull the
    // next widget up into this row.
    control(&mut ui.new_child(egui::UiBuilder::new().max_rect(right)));
}

fn switch(ui: &mut Ui, on: bool) -> bool {
    let (rect, res) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    let t = ui.ctx().animate_bool(res.id, on);
    ui.painter().rect_filled(rect, 11.0, if on { fg() } else { s4() });
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    ui.painter().circle_filled(pos2(x, rect.center().y), 8.0, if on { bg() } else { muted() });
    res.clicked()
}

fn pill(ui: &mut Ui, name: &str, strong: bool) -> bool {
    let width = width_of(ui.painter(), name, bold(9.5), 0.5) + 26.0;
    let (rect, res) = ui.allocate_exact_size(vec2(width, 26.0), Sense::click());
    let (fill, color, border) = if strong {
        (if res.hovered() { g8() } else { fg() }, bg(), fg())
    } else {
        (if res.hovered() { s3() } else { Color32::TRANSPARENT }, soft(), bd2())
    };
    ui.painter().rect(rect, 13.0, fill, Stroke::new(1.0, border), StrokeKind::Inside);
    centred(ui.painter(), rect.center(), name, bold(9.5), color, 0.5);
    res.clicked()
}

fn keys_card(ui: &mut Ui) {
    title(ui, tr("Клавиши"));
    card(ui, |ui| {
        let shortcuts = [(tr("Пауза"), tr("Пробел")), (tr("Перемотка"), "← →"), (tr("Соседние треки"), "⌘ ← →"), (tr("Поиск"), "⌘ F"), (tr("Боковая панель"), "⌘ B"), (tr("Масштаб"), "⌘ + −  0"), (tr("Выйти из полного экрана"), "Esc")];
        for (what, key) in shortcuts {
            let key = &keys(key);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            line(ui.painter(), row.left_center(), what, FontId::proportional(10.0), g8(), 300.0);
            let width = width_of(ui.painter(), key, bold(9.5), 0.0) + 16.0;
            let cap = Rect::from_min_size(pos2(row.right() - width, row.top() + 2.0), vec2(width, 20.0));
            ui.painter().rect(cap, 5.0, s3(), Stroke::new(1.0, bd()), StrokeKind::Inside);
            centred(ui.painter(), cap.center(), key, bold(9.5), soft(), 0.0);
        }
    });
}

fn about(ui: &mut Ui) {
    ui.add_space(28.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
    let icon = Rect::from_min_size(pos2(rect.left() + 4.0, rect.top()), vec2(52.0, 52.0));
    egui::Image::new(&profile::app_icon(ui.ctx())).corner_radius(CornerRadius::same(12)).paint_at(ui, icon);
    txt(ui.painter(), pos2(icon.right() + 14.0, icon.center().y - 8.0), crate::APP_NAME, label(13.0), fg(), 0.0);
    let version = &trf!("версия {}", env!("CARGO_PKG_VERSION"));
    txt(ui.painter(), pos2(icon.right() + 14.0, icon.center().y + 11.0), version, FontId::proportional(9.0), muted(), 0.4);
}
