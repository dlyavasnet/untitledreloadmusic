//! Application state and behaviour. Drawing lives in `views` and `bar`.

use crate::{
    art::ArtCache,
    auth,
    details::{self, Info, Lyrics},
    eq,
    cache::Cached,
    discord::Presence,
    model::{Collection, Source, Track},
    player::Player,
    sources, ytmusic, spotify,
    store::{self, Config, MixMode},
    theme, yandex,
    toast::{Kind, Toasts},
};
use eframe::egui::{self, Key, Modifiers, ViewportCommand};
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const SIZE: [f32; 2] = [1180.0, 760.0];
pub const MIN_SIZE: [f32; 2] = [940.0, 600.0];
const MINI: [f32; 2] = [320.0, 440.0];

#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Home,
    Search,
    Collection,
    Favorites,
    History,
    Queue,
    Lyrics,
    Artist,
    Track,
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Repeat {
    Off,
    All,
    One,
}

/// The last selected recording and the queue it belongs to.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct PlaybackSession {
    track: Track,
    queue: Vec<Track>,
    index: usize,
    unshuffled: Option<Vec<Track>>,
    repeat: Repeat,
    position: f64,
    duration: f64,
    #[serde(default)]
    listened_seconds: f64,
    #[serde(default)]
    vibe: bool,
    #[serde(default)]
    vibe_pinned: HashSet<(Source, String)>,
}

const PLAYBACK_SESSION: &str = "playback-session.json";
const HISTORY_TITLE: &str = "Недавно слушали";

/// Something fetched in the background.
pub enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> From<Result<T, String>> for Load<T> {
    fn from(r: Result<T, String>) -> Self {
        match r {
            Ok(v) => Load::Ready(v),
            Err(e) => Load::Failed(e),
        }
    }
}

pub enum Shelf {
    Tracks(Vec<Track>),
    Collections(Vec<Collection>),
}

pub struct Row {
    pub order: u8,
    pub title: String,
    pub shelf: Shelf,
}

type Apply = Box<dyn FnOnce(&mut App) + Send>;

pub struct App {
    pub view: View,
    history: Vec<View>,
    pub source: Source,
    pub query: String,
    pub results: Option<Load<Vec<Track>>>,
    pub search_artists: Option<Load<Vec<Collection>>>,
    pub search_albums: Option<Load<Vec<Collection>>>,
    pub search_show_all: bool,
    search_id: u64,
    pub home: Vec<Row>,
    pub recommend_loading: bool,
    recommend_epoch: u64,
    pub libraries: HashMap<Source, Load<Vec<Collection>>>,
    pub collection: Option<(Collection, Load<Vec<Track>>)>,
    pub artist: Option<crate::artist::Page>,
    pub track_page: Option<crate::pages::TrackPage>,
    pub album_page: Option<crate::pages::AlbumPage>,
    /// The open lyrics editor.
    pub author: Option<Box<crate::author::Author>>,
    pub favorites: Vec<Track>,
    pub recent: Vec<Track>,
    pub queue: Vec<Track>,
    unshuffled: Option<Vec<Track>>,
    pub index: usize,
    pub current: Option<Track>,
    resume_pending: bool,
    taste: crate::taste::Taste,
    listening: Option<crate::taste::Listening>,
    saved_session: Option<PlaybackSession>,
    checkpoint_at: Instant,
    pub repeat: Repeat,
    /// Batch id while «Моя волна» is the queue.
    pub wave: Option<String>,
    pub wave_loading: bool,
    wave_epoch: u64,
    wave_batches: HashMap<String, String>,
    wave_track: Option<(String, String, bool)>,
    wave_radio_pending: bool,
    pub active_mix: Option<MixMode>,
    vibe_pinned: HashSet<(Source, String)>,
    pub lyrics: Load<Lyrics>,
    /// Which track `lyrics` belongs to.
    lyrics_for: Option<(Source, String)>,
    /// The right hand track panel and what it shows.
    pub panel: Option<(Track, Load<Info>)>,
    pub panel_lyrics: Load<Lyrics>,
    pub immersive: bool,
    /// The full screen shows only the lyrics, three lines at a time.
    pub karaoke: bool,
    /// Updates for the Discord status, and what was last sent.
    discord: std::sync::mpsc::Sender<Option<Presence>>,
    /// The dropdown under the search field.
    pub quick_open: bool,
    pub settings_open: bool,
    /// Counts the lists opened, so that each starts at its top.
    pub page: u64,
    pub quick: Option<Result<Vec<Track>, String>>,
    /// Text and service typed, with the time; and the ones last asked for.
    pub quick_typed: ((String, Source), f64),
    pub quick_asked: (String, Source),
    shown: Option<Presence>,
    /// Current width of the sidebar, which glides between its two sizes.
    pub sidebar_now: f32,
    pub avatar: Option<egui::TextureHandle>,
    /// Zoom slider value while it is being dragged.
    pub scale_drag: Option<f32>,
    /// Liked tracks of each signed in service.
    pub liked: HashMap<Source, Load<Vec<Track>>>,
    /// Playlists as they were last seen.
    pub cached: HashMap<String, Cached>,
    /// Background checks still running.
    pub syncing: usize,
    pub sync_started: Instant,
    pub network_check: Option<String>,
    /// `None` shows all likes, `Some(None)` those made in mono.
    pub likes_filter: Option<Option<Source>>,
    /// Likes found since earlier starts, newest first.
    pub fresh: Vec<Track>,
    /// Counts changes of the liked lists, and the merged list built from them.
    pub likes_changed: u64,
    pub likes_lists: HashMap<Option<Option<Source>>, (crate::cache::LikesStamp, std::sync::Arc<crate::likes::Likes>)>,
    pub like_revisions: HashMap<Source, u64>,
    pub pending_likes: HashSet<Source>,
    pub eq_open: bool,
    /// Line the lyrics views last scrolled to.
    pub scrolled: HashMap<&'static str, usize>,
    pub config: Config,
    pub signing_in: HashSet<Source>,
    pub spotify_reloading: bool,
    pub toasts: Toasts,
    playback_error: Option<String>,
    advert: bool,
    pub player: Player,
    pub art: ArtCache,
    pub devices: Vec<(String, String)>,
    pub device: String,
    pub mini: bool,
    drag_locked: bool,
    pub focus_search: bool,
    pub seek_drag: Option<f32>,
    /// Library filter chip in the sidebar; `None` shows every service.
    pub filter: Option<Source>,
    /// Carousels on their way after an arrow.
    pub shelves: HashMap<String, crate::anim::Glide>,
    /// How far the card being drawn has arrived, 0…1.
    pub entrance: f32,
    /// The start screen, while it is up.
    pub splash: Option<crate::splash::Splash>,
    pub onboarding: Option<crate::onboarding::Onboarding>,
    /// Background tasks still working.
    pub greeting: String,
    pub jobs: Sender<Apply>,
    done: Receiver<Apply>,
    pub ctx: egui::Context,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, first_setup: bool) -> Self {
        theme::apply(&cc.egui_ctx);
        let mut config = store::load_config();
        // Old browser sessions use a different profile. Prefer Free if there
        // is no SDK login and this account previously used the web player.
        if !crate::spotify_web_auth::signed_in() && store::dir().join("spotify-browser/signed-in").is_file() {
            config.spotify_browser = true;
        }
        let route_error = crate::network::configure(config.zapret).err();
        if route_error.is_some() { config.zapret = false; }
        let ctx = cc.egui_ctx.clone();
        let player = Player::new(config.volume, move || ctx.request_repaint());
        player.set_spotify_webkit(!config.spotify_browser);
        let (jobs, done) = channel();
        let mut app = App {
            view: View::Home,
            history: Vec::new(),
            source: Source::Yandex,
            query: String::new(),
            results: None,
            search_artists: None,
            search_albums: None,
            search_show_all: false,
            search_id: 0,
            home: Vec::new(),
            recommend_loading: false,
            recommend_epoch: 0,
            libraries: crate::cache::load_library(),
            collection: None,
            artist: None,
            track_page: None,
            album_page: None,
            author: None,
            favorites: store::load_tracks("favorites.json"),
            recent: store::load_tracks("recent.json"),
            queue: Vec::new(),
            unshuffled: None,
            index: 0,
            current: None,
            resume_pending: false,
            taste: crate::taste::Taste::load(),
            listening: None,
            saved_session: None,
            checkpoint_at: Instant::now(),
            repeat: Repeat::Off,
            wave: None,
            wave_loading: false,
            wave_epoch: 0,
            wave_batches: Default::default(),
            wave_track: None,
            wave_radio_pending: false,
            active_mix: None,
            vibe_pinned: HashSet::new(),
            lyrics: Load::Loading,
            lyrics_for: None,
            panel: None,
            panel_lyrics: Load::Loading,
            immersive: false,
            karaoke: false,
            discord: crate::discord::start(),
            quick_open: false,
            settings_open: false,
            page: 0,
            quick: None,
            quick_typed: ((String::new(), Source::Yandex), 0.0),
            quick_asked: (String::new(), Source::Yandex),
            shown: None,
            sidebar_now: 210.0,
            avatar: crate::profile::load_avatar(&cc.egui_ctx),
            scale_drag: None,
            liked: crate::cache::load_liked(),
            cached: crate::cache::load_playlists(),
            syncing: 0,
            sync_started: Instant::now(),
            network_check: None,
            likes_filter: None,
            fresh: crate::cache::load_fresh(),
            likes_changed: 0,
            likes_lists: Default::default(),
            like_revisions: Default::default(),
            pending_likes: Default::default(),
            eq_open: false,
            scrolled: HashMap::new(),
            config,
            signing_in: HashSet::new(),
            spotify_reloading: false,
            toasts: Default::default(),
            playback_error: None,
            advert: false,
            player,
            art: ArtCache::new(cc.egui_ctx.clone()),
            devices: Vec::new(),
            device: "auto".into(),
            mini: false,
            drag_locked: false,
            focus_search: false,
            seek_drag: None,
            filter: None,
            shelves: HashMap::new(),
            entrance: 1.0,
            splash: (!first_setup).then(Default::default),
            onboarding: first_setup.then(|| crate::onboarding::Onboarding::new(true)),
            greeting: greeting(),
            jobs,
            done,
            ctx: cc.egui_ctx.clone(),
        };
        theme::set_config(&app.ctx, &app.config);
        if app.config.font.is_some() { theme::apply_font(&app.ctx, app.config.font.as_ref()); }
        app.ctx.set_zoom_factor(if first_setup { 1.0 } else {
            app.config.scale.clamp(crate::settings::SCALES.0, crate::settings::SCALES.1)
        });
        if let Some(error) = route_error { app.notify(Kind::Error, error); }
        app.restore_playback();
        app.player.set_filter(eq::filter(&app.config));
        if app.enabled(Source::Spotify) {
            app.player.warm_spotify();
        }
        if Source::ALL.into_iter().any(|source| source != Source::Spotify && app.enabled(source)) {
            app.player.warm_mpv();
        }
        if app.enabled(Source::YouTube) {
            for track in app.recent.iter().filter(|track| track.source == Source::YouTube).take(2) {
                ytmusic::prepare(track);
            }
        }

        app.load_home();
        if !app.enabled(app.source) {
            app.source = Source::ALL.into_iter().find(|s| app.enabled(*s)).unwrap_or(app.source);
        }
        // Stored likes and playlists are already on screen; check them quietly.
        app.sync(Source::ACCOUNTS.to_vec());
        app
    }

    /// Runs `work` off the UI thread; the closure it returns updates the app.
    pub fn task(&self, work: impl FnOnce() -> Apply + Send + 'static) {
        let (jobs, ctx) = (self.jobs.clone(), self.ctx.clone());
        thread::spawn(move || {
            let _ = jobs.send(work());
            ctx.request_repaint();
        });
    }

    pub fn open(&mut self, view: View) {
        if view != self.view {
            self.history.push(self.view);
            self.view = view;
        }
    }

    pub fn back(&mut self) {
        self.view = self.history.pop().unwrap_or(View::Home);
    }

    pub fn toggle_view(&mut self, view: View) {
        if self.view == view { self.back() } else { self.open(view) }
    }

    // Home

    fn add_row(&mut self, order: u8, title: String, shelf: Shelf) {
        self.home.retain(|r| r.title != title);
        let at = self.home.partition_point(|r| r.order <= order);
        self.home.insert(at, Row { order, title, shelf });
    }

    /// The player's own picks, first on the page. The last ones show at once.
    pub(crate) fn recommend(&mut self) {
        self.recommend_epoch += 1;
        let epoch = self.recommend_epoch;
        let recent: Vec<Track> = self.recent.iter().filter(|t| self.enabled(t.source)).cloned().collect();
        let service_likes: Vec<Track> = Source::ALL.into_iter().filter(|s| self.enabled(*s))
            .filter_map(|source| match self.liked.get(&source) {
                Some(Load::Ready(tracks)) => Some(tracks.as_slice()),
                _ => None,
            }).flatten().chain(self.favorites.iter().filter(|t| self.enabled(t.source))).cloned().collect();
        let seeds = crate::recs::seeds(&recent, &service_likes);
        let known: Vec<Track> = recent.iter().chain(&service_likes).cloned().collect();
        let stored: Vec<Track> = crate::recs::stored().into_iter().filter(|t| self.enabled(t.source)).collect();
        let stored = crate::recs::mix(vec![stored], &known, 30);
        if !stored.is_empty() {
            self.add_row(0, crate::recs::TITLE.into(), Shelf::Tracks(stored));
        }
        self.recommend_loading = !seeds.is_empty();
        if seeds.is_empty() { return; }
        let config = self.config.clone();
        self.task(move || {
            let found = crate::recs::build(seeds, &known, &config);
            Box::new(move |app| {
                if app.recommend_epoch != epoch { return; }
                app.recommend_loading = false;
                let found: Vec<_> = found.into_iter().filter(|track| app.enabled(track.source)).collect();
                if !found.is_empty() {
                    crate::recs::keep(&found);
                    app.add_row(0, crate::recs::TITLE.into(), Shelf::Tracks(found));
                }
            })
        });
    }

    /// Each service fills its own rows; one that fails is simply left out.
    pub fn load_home(&mut self) {
        self.home.clear();
        if !self.recent.is_empty() {
            self.add_row(1, HISTORY_TITLE.into(), Shelf::Tracks(self.recent.clone()));
        }
        self.recommend();
        // An empty token makes a switched off service answer with nothing.
        let token = self.config.yandex_token.clone();
        let wanted = self.enabled(Source::Yandex);
        self.task(move || {
            let chart = if wanted { yandex::tracks("chart", &token) } else { Err(String::new()) };
            Box::new(move |app| {
                if let Ok(t) = chart {
                    app.add_row(2, "Чарт Яндекс Музыки".into(), Shelf::Tracks(t));
                }
            })
        });
        let token = self.config.soundcloud_token.clone();
        let wanted = self.enabled(Source::SoundCloud);
        self.task(move || {
            let rows = if wanted { crate::soundcloud::selections(&token) } else { Err(String::new()) };
            Box::new(move |app| {
                for (title, items) in rows.unwrap_or_default() {
                    app.add_row(4, format!("SoundCloud · {title}"), Shelf::Collections(items));
                }
            })
        });
        if spotify::signed_in() && self.enabled(Source::Spotify) {
            if let Some(Load::Ready(likes)) = self.liked.get(&Source::Spotify) {
                let n = random(likes.len().max(1) as u64) as usize;
                if let Some(seed) = likes.get(n).map(|t| t.id.clone()) {
                    self.task(move || {
                        let station = spotify::station(&seed);
                        Box::new(move |app| {
                            if let Ok(t) = station {
                                app.add_row(3, "Spotify · для вас".into(), Shelf::Tracks(t));
                            }
                        })
                    });
                }
            }
        }
        if let Some(seed) = self.recent.iter().find(|t| t.source == Source::YouTube && self.enabled(t.source)).cloned() {
            self.task(move || {
                let mix = sources::youtube_mix(&seed.id);
                Box::new(move |app| {
                    if let Ok(t) = mix {
                        app.add_row(5, "YouTube · микс по недавнему".into(), Shelf::Tracks(t));
                    }
                })
            });
        }
    }

    // Search and library

    pub fn search(&mut self) {
        let query = self.query.trim().to_string();
        if query.is_empty() {
            return;
        }
        self.open(View::Search);
        self.search_id += 1;
        self.page += 1;
        self.results = Some(Load::Loading);
        if self.source == Source::Spotify {
            let local = self.search_saved_spotify(&query);
            if !local.is_empty() { self.results = Some(Load::Ready(local)); }
        }
        self.search_artists = Some(Load::Loading);
        self.search_albums = Some(Load::Loading);
        self.search_show_all = false;
        self.shelves.remove("Артисты");
        self.shelves.remove("Альбомы поиска");
        let (id, source, config) = (self.search_id, self.source, self.config.clone());
        let track_query = query.clone();
        self.task(move || {
            let found = sources::search(source, &track_query, &config);
            Box::new(move |app| {
                if app.search_id != id { return; }
                if let Some(Load::Ready(local)) = &app.results {
                    let Ok(mut remote) = found else { return };
                    let mut ids: HashSet<_> = remote.iter().map(|t| t.id.clone()).collect();
                    remote.extend(local.iter().filter(|t| ids.insert(t.id.clone())).cloned());
                    app.results = Some(Load::Ready(remote));
                } else {
                    app.results = Some(found.into());
                }
            })
        });
        for artists in [true, false] {
            let (id, source, config, query) = (self.search_id, self.source, self.config.clone(), query.clone());
            self.task(move || {
                let found = sources::search_collections(source, &query, &config, artists);
                Box::new(move |app| {
                    if app.search_id == id {
                        let state = if artists { &mut app.search_artists } else { &mut app.search_albums };
                        *state = Some(found.into());
                    }
                })
            });
        }
    }

    // Accounts

    pub fn set_spotify_browser(&mut self, browser: bool) {
        if self.config.spotify_browser == browser || self.signing_in.contains(&Source::Spotify) { return; }
        self.config.spotify_browser = browser;
        self.player.set_spotify_webkit(!browser);
        self.save_config();
        if self.enabled(Source::Spotify) {
            self.player.warm_spotify();
            self.sync(vec![Source::Spotify]);
        }
    }

    pub fn set_zapret(&mut self, enabled: bool) {
        if self.config.zapret == enabled || !self.signing_in.is_empty() { return; }
        if let Err(error) = crate::network::configure(enabled) {
            self.notify(Kind::Error, error);
            return;
        }
        let state = self.player.snapshot();
        self.player.reset_network();
        crate::spotify::disconnect_session();
        self.config.zapret = enabled;
        self.network_check = None;
        self.save_config();
        if self.current.is_some() {
            self.player.restore_paused(state.position, state.duration);
            self.resume_pending = true;
        }
        if self.enabled(Source::Spotify) { self.player.warm_spotify(); }
        self.player.warm_mpv();
        self.sync(Source::ACCOUNTS.to_vec());
    }

    pub fn sign_in(&mut self, source: Source) {
        if source == Source::YouTube {
            return;
        }
        if !self.signing_in.insert(source) {
            return;
        }
        if source == Source::Spotify { self.player.disconnect_spotify(); }
        let browser = self.config.spotify_browser;
        self.task(move || {
            let result = match source {
                Source::Spotify if browser => crate::spotify_browser::sign_in().map(|_| String::new()),
                Source::Spotify => spotify::sign_in().map(|_| String::new()),
                Source::SoundCloud => crate::soundcloud::sign_in(),
                _ => auth::request_token(source),
            };
            Box::new(move |app| {
                app.signing_in.remove(&source);
                match result {
                    Ok(token) => app.signed_in(source, token),
                    Err(e) => app.notify(Kind::Error, e),
                }
            })
        });
    }

    pub fn signed_in(&mut self, source: Source, token: String) {
        match source {
            Source::Yandex => self.config.yandex_token = token,
            Source::SoundCloud => self.config.soundcloud_token = token,
            Source::Spotify => {
                self.player.disconnect_spotify();
                self.forget(Source::Spotify);
                if self.enabled(Source::Spotify) {
                    self.player.warm_spotify();
                }
                self.notify(Kind::Success, "Spotify подключён");
                if self.config.spotify_browser && !crate::spotify_browser::configured() {
                    self.notify(Kind::Error, "Spotify: сессия браузера не восстановилась. Повторите подключение в настройках.");
                }
            }
            _ => {}
        }
        self.save_config();
        self.sync(vec![source]);
        self.load_home();
    }

    pub fn sign_out(&mut self, source: Source) {
        match source {
            Source::Yandex => self.config.yandex_token.clear(),
            Source::SoundCloud => {
                self.config.soundcloud_token.clear();
                crate::soundcloud::sign_out();
            }
            Source::Spotify => {
                crate::spotify_web_auth::sign_out();
                self.player.disconnect_spotify();
                crate::spotify_browser::sign_out();
                spotify::sign_out();
            }
            Source::YouTube => {}
        }
        self.save_config();
        self.forget(source);
        self.load_home();
    }

    pub fn save_config(&mut self) {
        if let Err(e) = store::save_config(&self.config) {
            self.notify(Kind::Error, format!("Не удалось сохранить настройки: {e}"));
        }
    }

    pub fn notify(&mut self, kind: Kind, text: impl Into<String>) {
        self.toasts.push(kind, text.into());
        self.ctx.request_repaint();
    }

    // Playback

    fn restore_playback(&mut self) {
        let saved: Option<PlaybackSession> = store::load_json(PLAYBACK_SESSION);
        self.saved_session = saved.clone();
        let Some(mut session) = saved.or_else(|| {
            let track = self.recent.first()?.clone();
            Some(PlaybackSession {
                duration: track.duration,
                queue: vec![track.clone()],
                track,
                index: 0,
                unshuffled: None,
                repeat: Repeat::Off,
                position: 0.0,
                listened_seconds: 0.0,
                vibe: false,
                vibe_pinned: HashSet::new(),
            })
        }) else { return };
        let duration = if session.duration.is_finite() && session.duration > 0.0 {
            session.duration
        } else {
            session.track.duration.max(0.0)
        };
        session.track.duration = duration;
        // A missing or changed queue entry must still restore the selected recording.
        if !session.queue.get(session.index).is_some_and(|track| track.same(&session.track)) {
            session.index = session.queue.iter().position(|track| track.same(&session.track))
                .unwrap_or_else(|| {
                    session.queue.insert(0, session.track.clone());
                    0
                });
        }
        session.queue[session.index] = session.track.clone();
        self.player.restore_paused(session.position, duration);
        self.listening = Some(crate::taste::Listening::resume(session.track.clone(), session.listened_seconds));
        self.current = Some(session.track);
        self.queue = session.queue;
        self.index = session.index;
        self.prepare_spotify_art();
        self.unshuffled = session.unshuffled;
        self.repeat = session.repeat;
        if session.vibe {
            self.active_mix = Some(MixMode::Vibe);
            self.vibe_pinned = session.vibe_pinned;
        }
        self.resume_pending = true;
        self.load_lyrics();
    }

    fn save_playback(&mut self) {
        self.checkpoint_at = Instant::now();
        let Some(track) = self.current.clone() else { return };
        let state = self.player.snapshot();
        let session = PlaybackSession {
            track,
            queue: self.queue.clone(),
            index: self.index,
            unshuffled: self.unshuffled.clone(),
            repeat: self.repeat,
            position: state.position.max(0.0),
            duration: state.duration.max(0.0),
            listened_seconds: self.listening.as_ref().map_or(0.0, crate::taste::Listening::seconds),
            vibe: self.active_mix == Some(MixMode::Vibe),
            vibe_pinned: self.vibe_pinned.clone(),
        };
        if self.saved_session.as_ref() != Some(&session) && store::save_json(PLAYBACK_SESSION, &session).is_ok() {
            self.saved_session = Some(session);
        }
    }

    fn observe_listening(&mut self, state: &crate::player::State) {
        // Started again after it had played to the end.
        if self.listening.is_none() && state.listening() {
            self.listening = self.current.clone().map(crate::taste::Listening::new);
        }
        if let Some(listening) = &mut self.listening {
            listening.sample(state.position, state.duration, state.listening() && self.config.volume > 0.0, Instant::now());
        }
    }

    fn finish_listening(&mut self, end: crate::taste::End) -> bool {
        let Some(listening) = self.listening.take() else { return false };
        if listening.played() {
            if let Err(error) = crate::plays::record(&listening.track, listening.seconds()) {
                self.notify(Kind::Error, format!("Не удалось записать историю прослушиваний: {error}"));
            }
        }
        self.taste.record(listening, end)
    }

    fn taste_profile(&mut self) -> crate::taste::Profile {
        let liked = self.likes(None);
        self.taste.profile(&self.recent, &liked.tracks)
    }

    /// Keep the current track and the platform distribution of the upcoming mix.
    pub(crate) fn refresh_vibe_order(&mut self) {
        if self.active_mix != Some(MixMode::Vibe) || self.shuffled() || self.resume_pending {
            return;
        }
        let profile = self.taste_profile();
        let start = (self.index + 1).min(self.queue.len());
        let (preceding, remaining) = self.queue.split_at_mut(start);
        profile.reorder(remaining, preceding, &self.vibe_pinned);

    }

    pub fn play_list(&mut self, list: Vec<Track>, index: usize) {
        self.clear_wave();
        self.queue = list;
        self.unshuffled = None;
        self.play_at(index);
        // As in Spotify: starting something brings up what it is.
        if self.panel.is_none() {
            if let Some(track) = self.current.clone() {
                self.show_info(track);
            }
        }
    }

    /// Starts anywhere in the list and mixes what follows.
    pub fn play_shuffled(&mut self, list: Vec<Track>) {
        if list.is_empty() { return; }
        let start = random(list.len() as u64) as usize;
        self.play_list(list, start);
        // Everything else, including what preceded the start, comes after it.
        let original = self.queue.clone();
        self.queue.swap(0, start);
        self.index = 0;
        shuffle(&mut self.queue[1..]);
        self.unshuffled = Some(original);
    }

    pub fn play_at(&mut self, index: usize) {
        self.play_at_from(index, 0.0);
    }

    fn play_at_from(&mut self, index: usize, position: f64) {
        let Some(track) = self.queue.get(index).cloned() else { return };
        let mut learned = false;
        if self.current.as_ref().is_some_and(|current| !current.same(&track)) {
            let state = self.player.snapshot();
            self.observe_listening(&state);
            let end = if self.resume_pending || state.error.is_some() {
                crate::taste::End::Interrupted
            } else {
                crate::taste::End::Switched
            };
            learned = self.finish_listening(end);
        } else if let Some(listening) = &mut self.listening {
            listening.discontinuity();
        }
        self.resume_pending = false;
        self.vibe_pinned.remove(&(track.source, track.id.clone()));
        self.index = index;
        let yandex_wave = self.active_mix == Some(MixMode::Wave) && self.wave.is_some();
        self.player.play_from(track.clone(), self.config.clone(), !yandex_wave, position);
        self.wave_track = self.wave_batches.get(&track.id).filter(|_| yandex_wave)
            .map(|batch| (batch.clone(), track.id.clone(), false));
        self.set_current_track(track);
        if learned { self.refresh_vibe_order(); }
        // Have the actual next recording ready after updating the mix.
        if let Some(next) = self.queue.get(index + 1) {
            ytmusic::prepare(next);
        }
        if self.wave.is_some() && index + 2 >= self.queue.len() {
            self.extend_wave();
        } else if self.active_mix == Some(MixMode::Vibe) && index + 5 >= self.queue.len() {
            self.extend_vibe();
        }
    }

    fn follow_spotify_track(&mut self, track: Track) {
        if let Some(current) = self.current.as_mut().filter(|current| current.same(&track)) {
            if track.art.is_some() {
                current.art.clone_from(&track.art);
                if let Some(item) = self.queue.get_mut(self.index).filter(|item| item.same(&track)) {
                    item.art = track.art;
                }
            }
            return;
        }
        if self.current.as_ref().is_some_and(|current| !current.same(&track)) {
            let end = if self.resume_pending { crate::taste::End::Interrupted } else { crate::taste::End::Switched };
            self.finish_listening(end);
        }
        self.resume_pending = false;
        self.clear_wave();
        self.index = if let Some(index) = self.queue.iter().position(|item| item.same(&track)) {
            index
        } else {
            let index = if self.current.is_some() { (self.index + 1).min(self.queue.len()) } else { 0 };
            self.queue.insert(index, track.clone());
            if let Some(original) = &mut self.unshuffled {
                original.push(track.clone());
            }
            index
        };
        self.set_current_track(track);
    }

    fn prepare_spotify_art(&mut self) {
        for track in self.current.iter().chain(self.queue.get(self.index + 1)) {
            if track.source == Source::Spotify && let Some(url) = &track.art {
                self.art.prepare(url);
            }
        }
    }

    fn set_current_track(&mut self, track: Track) {
        if self.listening.as_ref().is_none_or(|listening| !listening.track.same(&track)) {
            self.listening = Some(crate::taste::Listening::new(track.clone()));
        }
        self.current = Some(track.clone());
        self.prepare_spotify_art();
        self.recent.retain(|t| !t.same(&track));
        self.recent.insert(0, track.clone());
        self.recent.truncate(200);
        let _ = store::save_tracks("recent.json", &self.recent);
        if let Some(Row { shelf: Shelf::Tracks(t), .. }) = self.home.iter_mut().find(|r| r.title == HISTORY_TITLE) {
            *t = self.recent.clone();
        } else {
            self.add_row(1, HISTORY_TITLE.into(), Shelf::Tracks(self.recent.clone()));
        }
        // An open panel follows the music.
        if self.panel.is_some() {
            self.show_info(track);
        }
        // Looked up for every track: the microphone shows whether there is any.
        self.load_lyrics();
    }

    pub fn start_dj(&mut self) {
        if !crate::spotify_web_auth::signed_in() {
            self.sign_in(Source::Spotify);
            return;
        }
        if std::mem::replace(&mut self.wave_loading, true) {
            return;
        }
        let epoch = self.wave_epoch;
        self.task(move || {
            let batch = spotify::dj(None);
            Box::new(move |app| {
                if app.wave_epoch != epoch { return }
                app.wave_loading = false;
                match batch {
                    Ok(Some((next, tracks))) if !tracks.is_empty() && app.enabled(Source::Spotify) => {
                        app.clear_wave();
                        app.queue = tracks;
                        app.unshuffled = None;
                        app.wave = (!next.is_empty()).then_some(next);
                        app.active_mix = Some(MixMode::Dj);
                        app.play_at(0);
                    }
                    _ => app.use_vibe("Spotify DJ недоступен. Включаю общий микс"),
                }
            })
        });
    }

    pub fn selected_mix(&self) -> MixMode {
        let mode = self.config.mix_mode.unwrap_or(if self.config.wave_dj { MixMode::Dj } else { MixMode::Wave });
        if mode.source().is_some_and(|source| !self.enabled(source)) { MixMode::Vibe } else { mode }
    }

    pub fn select_mix(&mut self, mode: MixMode) {
        if self.selected_mix() != mode {
            self.wave_epoch += 1;
            self.wave_loading = false;
        }
        self.config.mix_mode = Some(mode);
        self.save_config();
    }

    fn vibe_seeds(&self) -> Vec<Track> {
        let service_likes = Source::ALL.into_iter().filter_map(|source| match self.liked.get(&source) {
            Some(Load::Ready(tracks)) => Some(tracks.as_slice()),
            _ => None,
        }).flatten();
        self.recent.iter().chain(&self.favorites).chain(service_likes)
            .filter(|track| self.enabled(track.source)).cloned().collect()
    }

    /// Keep the personal mix independent of the recommendations shelf.
    fn vibe_exclusions(&self) -> Vec<Track> {
        let displayed = self.home.iter().filter(|row| row.title == crate::recs::TITLE)
            .filter_map(|row| match &row.shelf {
                Shelf::Tracks(tracks) => Some(tracks.as_slice()),
                _ => None,
            }).flatten();
        crate::recs::stored().into_iter()
            .chain(displayed.cloned())
            .chain(self.recent.iter().take(10).cloned()).collect()
    }

    fn use_vibe(&mut self, notice: &str) {
        self.select_mix(MixMode::Vibe);
        self.start_vibe();
        self.notify(Kind::Info, notice);
    }

    pub(crate) fn vibe_disliked(&self, track: &Track) -> bool {
        self.taste.is_disliked(track)
    }

    pub(crate) fn allow_in_vibe(&mut self, track: &Track) {
        match self.taste.set_disliked(track, false) {
            Ok(()) => self.notify(Kind::Success, "Трек снова доступен для Вайба"),
            Err(error) => self.notify(Kind::Error, format!("Не удалось сохранить предпочтение: {error}")),
        }
    }

    pub fn dislike_vibe(&mut self) {
        if self.active_mix != Some(MixMode::Vibe) { return; }
        let Some(track) = self.current.clone() else { return };
        if let Err(error) = self.taste.set_disliked(&track, true) {
            self.notify(Kind::Error, format!("Не удалось сохранить дизлайк: {error}"));
            return;
        }
        // Keep the current row until its replacement starts, and remove all
        // rejected future selections, even if they have already been fetched.
        self.listening = None;
        let start = (self.index + 1).min(self.queue.len());
        let mut tail = self.queue.split_off(start);
        tail.retain(|candidate| !self.taste.is_disliked(candidate));
        self.queue.extend(tail);
        if let Some(original) = &mut self.unshuffled {
            original.retain(|candidate| !self.taste.is_disliked(candidate));
        }
        self.vibe_pinned.retain(|(source, id)| self.queue.iter().skip(start)
            .any(|candidate| candidate.source == *source && candidate.id == *id));
        self.refresh_vibe_order();
        self.notify(Kind::Success, "Трек больше не появится в Вайбе");
        if self.index + 1 < self.queue.len() {
            self.play_at(self.index + 1);
        } else {
            if !self.player.snapshot().paused { self.player.toggle(); }
            // Cancel a possibly outstanding batch, then request a new one with
            // the permanent exclusion so the mix can continue.
            self.wave_epoch += 1;
            self.wave_loading = false;
            self.start_vibe();
        }
    }

    pub fn start_vibe(&mut self) {
        if std::mem::replace(&mut self.wave_loading, true) {
            return;
        }
        let seeds = self.vibe_seeds();
        let profile = self.taste_profile();
        let excluded = self.vibe_exclusions();
        let config = self.config.clone();
        let epoch = self.wave_epoch;
        self.task(move || {
            let mut tracks = crate::recs::vibe(seeds, &excluded, &profile, &config);
            Box::new(move |app| {
                if app.wave_epoch != epoch { return }
                app.wave_loading = false;
                let excluded = app.vibe_exclusions();
                tracks.retain(|track| app.enabled(track.source) && !app.taste.is_disliked(track)
                    && !excluded.iter().any(|old| crate::likes::same_recording(old, track)));
                if tracks.is_empty() {
                    app.notify(Kind::Info, "Для общего микса пока нет доступных треков");
                } else {
                    app.play_list(tracks, 0);
                    app.active_mix = Some(MixMode::Vibe);
                    app.refresh_vibe_order();
                    if app.queue.len() <= 5 { app.extend_vibe(); }
                }
            })
        });
    }

    fn extend_vibe(&mut self) {
        if std::mem::replace(&mut self.wave_loading, true) { return; }
        let seeds = self.vibe_seeds();
        let profile = self.taste_profile();
        let mut excluded = self.vibe_exclusions();
        excluded.extend(self.queue.iter().cloned());
        let config = self.config.clone();
        let epoch = self.wave_epoch;
        self.task(move || {
            let tracks = crate::recs::vibe(seeds, &excluded, &profile, &config);
            Box::new(move |app| {
                if app.wave_epoch != epoch || app.active_mix != Some(MixMode::Vibe) { return; }
                app.wave_loading = false;
                let excluded = app.vibe_exclusions();
                for track in tracks {
                    if app.enabled(track.source) && !app.taste.is_disliked(&track) && !app.queue.iter().chain(&excluded).any(|old| crate::likes::same_recording(old, &track)) {
                        app.queue.push(track);
                    }
                }
                app.refresh_vibe_order();
            })
        });
    }

    pub fn start_wave(&mut self) {
        if self.config.yandex_token.is_empty() {
            self.sign_in(Source::Yandex);
            return;
        }
        if std::mem::replace(&mut self.wave_loading, true) {
            return;
        }
        let token = self.config.yandex_token.clone();
        let epoch = self.wave_epoch;
        self.task(move || {
            let batch = yandex::wave(&token, None);
            Box::new(move |app| {
                if app.wave_epoch != epoch { return }
                app.wave_loading = false;
                match batch {
                    Ok((id, tracks)) if !tracks.is_empty() && app.enabled(Source::Yandex) => {
                        app.clear_wave();
                        app.wave_batches.extend(tracks.iter().map(|t| (t.id.clone(), id.clone())));
                        app.wave_radio_pending = true;
                        app.queue = tracks;
                        app.unshuffled = None;
                        app.wave = Some(id);
                        app.active_mix = Some(MixMode::Wave);
                        app.play_at(0);
                    }
                    _ => app.use_vibe("Моя волна недоступна. Включаю общий микс"),
                }
            })
        });
    }

    fn extend_wave(&mut self) {
        if std::mem::replace(&mut self.wave_loading, true) {
            return;
        }
        let token = self.config.yandex_token.clone();
        let last = self.queue.last().map(|t| t.id.clone());
        let dj = self.active_mix == Some(MixMode::Dj);
        let next = self.wave.clone().filter(|_| dj);
        let source = if dj { Source::Spotify } else { Source::Yandex };
        let seeds = self.vibe_seeds();
        let profile = self.taste_profile();
        let mut excluded = self.vibe_exclusions();
        excluded.extend(self.queue.iter().cloned());
        let config = self.config.clone();
        let epoch = self.wave_epoch;
        self.task(move || {
            let batch = if config.disabled.contains(&source) {
                Ok(None)
            } else {
                match &next {
                    Some(next) => spotify::dj(Some(next)),
                    None => yandex::wave(&token, last.as_deref()).map(Some),
                }
            };
            let fallback = (!matches!(&batch, Ok(Some((_, tracks))) if !tracks.is_empty()))
                .then(|| crate::recs::vibe(seeds, &excluded, &profile, &config));
            Box::new(move |app| {
                if app.wave_epoch != epoch { return }
                app.wave_loading = false;
                if app.wave.is_none() {
                    return;
                }
                match batch {
                    Ok(Some((id, tracks))) if !tracks.is_empty() && app.enabled(source) => {
                        app.wave = (!dj || !id.is_empty()).then(|| id.clone());
                        for t in tracks {
                            if !app.queue.iter().any(|q| q.same(&t)) {
                                if !dj {
                                    app.wave_batches.insert(t.id.clone(), id.clone());
                                }
                                app.queue.push(t);
                            }
                        }
                    }
                    _ => {
                        app.wave = None;
                        app.select_mix(MixMode::Vibe);
                        app.active_mix = Some(MixMode::Vibe);
                        let before = app.queue.len();
                        let excluded = app.vibe_exclusions();
                        for track in fallback.into_iter().flatten() {
                            if app.enabled(track.source) && !app.taste.is_disliked(&track) && !app.queue.iter().chain(&excluded).any(|queued| crate::likes::same_recording(queued, &track)) {
                                app.queue.push(track);
                            }
                        }
                        if app.queue.len() > before {
                            app.notify(Kind::Info, "Очередь продолжит общий микс");
                        } else {
                            app.notify(Kind::Info, "Очередь закончится после загруженных треков");
                        }
                    }
                }
            })
        });
    }

    fn clear_wave(&mut self) {
        self.wave_epoch += 1;
        self.wave_loading = false;
        self.wave = None;
        self.active_mix = None;
        self.vibe_pinned.clear();
        self.wave_track = None;
        self.wave_batches.clear();
        self.wave_radio_pending = false;
    }

    fn mark_wave_started(&mut self, state: &crate::player::State) {
        if state.loading || state.paused || state.error.is_some() || state.position <= 0.0 {
            return;
        }
        let Some((batch, id, started)) = &mut self.wave_track else { return };
        if std::mem::replace(started, true) {
            return;
        }
        let radio = std::mem::take(&mut self.wave_radio_pending);
        let (token, batch, id) = (self.config.yandex_token.clone(), batch.clone(), id.clone());
        thread::spawn(move || {
            if radio {
                yandex::feedback(&token, &batch, "radioStarted", "", 0.0);
            }
            yandex::feedback(&token, &batch, "trackStarted", &id, 0.0);
        });
    }

    fn wave_feedback(&self, kind: &'static str, track_id: &str, played: f64) {
        if let Some((batch, id, true)) = self.wave_track.clone().filter(|(_, id, _)| id == track_id) {
            let token = self.config.yandex_token.clone();
            thread::spawn(move || yandex::feedback(&token, &batch, kind, &id, played));
        }
    }

    pub fn next(&mut self) {
        if let Some(track) = &self.current {
            self.wave_feedback("skip", &track.id, self.player.snapshot().position);
        }
        if self.index + 1 < self.queue.len() || self.repeat == Repeat::All && !self.queue.is_empty() {
            let state = self.player.snapshot();
            self.observe_listening(&state);
            let end = if self.resume_pending || state.error.is_some() { crate::taste::End::Interrupted } else { crate::taste::End::Switched };
            if self.finish_listening(end) { self.refresh_vibe_order(); }
        }
        self.advance();
    }

    fn advance(&mut self) {
        let start = (self.index + 1).min(self.queue.len());
        let available = |i: &usize| self.active_mix != Some(MixMode::Vibe)
            || !self.taste.is_disliked(&self.queue[*i])
            || self.vibe_pinned.contains(&(self.queue[*i].source, self.queue[*i].id.clone()));
        let mut next = (start..self.queue.len()).find(available);
        if next.is_none() && self.repeat == Repeat::All {
            next = (0..start).find(available);
        }
        if let Some(index) = next {
            self.play_at(index);
        }
    }

    fn finished(&mut self) {
        if self.finish_listening(crate::taste::End::Finished) { self.refresh_vibe_order(); }
        if let Some(track) = &self.current {
            self.wave_feedback("trackFinished", &track.id, track.duration);
        }
        if !self.config.autoplay && self.repeat != Repeat::One {
            self.seek(0.0);
            if !self.player.snapshot().paused {
                self.player.toggle();
            }
        } else if self.repeat == Repeat::One {
            self.play_at(self.index);
        } else if self.index + 1 < self.queue.len() || self.repeat == Repeat::All {
            self.advance();
        } else {
            self.seek(0.0);
            if !self.player.snapshot().paused {
                self.player.toggle();
            }
        }
    }

    pub fn seek(&mut self, position: f64) {
        let state = self.player.snapshot();
        self.observe_listening(&state);
        if let Some(listening) = &mut self.listening { listening.discontinuity(); }
        self.player.seek(position);
    }

    pub fn previous(&mut self) {
        if self.player.snapshot().position > 3.0 || self.index == 0 {
            self.seek(0.0);
        } else {
            self.play_at(self.index - 1);
        }
    }

    pub fn toggle(&mut self) {
        let state = self.player.snapshot();
        if self.resume_pending {
            self.play_at_from(self.index, state.position);
            return;
        }
        if state.error.is_some() && self.player.retry_spotify() {
            return;
        }
        if state.error.is_some() || state.spotify_finished || state.unloaded() {
            let position = if state.position < state.duration { state.position } else { 0.0 };
            self.play_at_from(self.index, position);
        } else if let Some(track) = &self.current {
            if self.listening.is_none() {
                self.listening = Some(crate::taste::Listening::new(track.clone()));
            }
            if let Some(listening) = &mut self.listening { listening.discontinuity(); }
            self.player.toggle();
        }
    }

    pub fn shuffled(&self) -> bool {
        self.unshuffled.is_some()
    }

    /// Mixes the tracks after the current one, or restores the original order.
    pub fn toggle_shuffle(&mut self) {
        match self.unshuffled.take() {
            Some(original) => {
                if let Some(current) = &self.current {
                    self.index = original.iter().position(|t| t.same(current)).unwrap_or(0);
                }
                self.queue = original;
            }
            None => {
                self.unshuffled = Some(self.queue.clone());
                let from = (self.index + 1).min(self.queue.len());
                shuffle(&mut self.queue[from..]);
            }
        }
    }

    pub fn is_favorite(&self, track: &Track) -> bool {
        self.favorites.iter().any(|f| crate::likes::same_recording(f, track))
    }

    pub fn like(&mut self, track: Track) {
        let liked = !self.is_favorite(&track);
        if liked {
            self.favorites.insert(0, track);
        } else {
            self.favorites.retain(|f| !crate::likes::same_recording(f, &track));
        }
        self.likes_changed += 1;
        match store::save_tracks("favorites.json", &self.favorites) {
            Ok(()) => self.notify(Kind::Success, if liked { "Лайк поставлен" } else { "Лайк снят" }),
            Err(e) => self.notify(Kind::Error, format!("Не удалось сохранить избранное: {e}")),
        }
        self.refresh_vibe_order();
    }

    /// False once it is known that there is nothing to show.
    pub fn has_lyrics(&self) -> bool {
        self.current.is_some() && !matches!(self.lyrics, Load::Failed(_))
    }

    pub fn load_lyrics(&mut self) {
        let Some(track) = self.current.clone() else {
            self.lyrics = Load::Failed("Сначала включите трек".into());
            return;
        };
        let key = (track.source, track.id.clone());
        if self.lyrics_for.as_ref() == Some(&key) {
            return;
        }
        self.lyrics_for = Some(key);
        self.lyrics = Load::Loading;
        self.scrolled.clear();
        let token = self.config.yandex_token.clone();
        self.task(move || {
            let found = details::lyrics(&track, &token);
            Box::new(move |app| {
                if app.current.as_ref().is_some_and(|c| c.same(&track)) {
                    app.lyrics = found.ok_or_else(|| "Текст не найден".to_string()).into();
                }
            })
        });
    }

    // Track panel and menu actions

    pub fn show_info(&mut self, track: Track) {
        self.panel = Some((track.clone(), Load::Loading));
        if self.current.as_ref().is_some_and(|current| current.same(&track)) {
            self.load_lyrics();
        } else if track.source != Source::SoundCloud {
            self.panel_lyrics = Load::Loading;
            let (preview, token) = (track.clone(), self.config.yandex_token.clone());
            self.task(move || {
                let found = details::lyrics(&preview, &token);
                Box::new(move |app| {
                    if app.panel.as_ref().is_some_and(|(open, _)| open.same(&preview)) {
                        app.panel_lyrics = found.ok_or_else(|| "Текст не найден".to_string()).into();
                    }
                })
            });
        }
        let config = self.config.clone();
        self.task(move || {
            let found = details::info(&track, &config);
            Box::new(move |app| {
                if let Some((open, state)) = &mut app.panel {
                    if open.same(&track) {
                        *state = found.into();
                    }
                }
            })
        });
    }

    pub fn toggle_panel(&mut self) {
        match (&self.panel, self.current.clone()) {
            (Some(_), _) => self.panel = None,
            (None, Some(track)) => self.show_info(track),
            (None, None) => {}
        }
    }

    fn update_discord(&mut self) {
        let state = self.player.snapshot();
        let playing = !state.paused && !state.loading && state.error.is_none();
        let next = self.current.as_ref().filter(|_| self.config.discord && playing).map(|t| {
            let start = crate::discord::now().saturating_sub(state.position as u64);
            let length = if state.duration > 0.0 { state.duration } else { t.duration };
            Presence {
                title: t.title.clone(),
                artist: t.artist.clone(),
                art: t.art.clone(),
                start,
                end: start + length as u64,
            }
        });
        // The start time wobbles by a second; only a seek is worth an update.
        let same = match (&self.shown, &next) {
            (Some(a), Some(b)) => a.title == b.title && a.artist == b.artist && a.start.abs_diff(b.start) <= 3,
            (None, None) => true,
            _ => false,
        };
        if !same {
            let _ = self.discord.send(next.clone());
            self.shown = next;
        }
    }

    pub fn enabled(&self, source: Source) -> bool {
        !self.config.disabled.contains(&source)
    }

    /// Hides a service everywhere, or brings it back.
    pub fn set_enabled(&mut self, source: Source, on: bool) {
        if on {
            self.config.disabled.retain(|s| *s != source);
        } else if Source::ALL.iter().any(|s| *s != source && self.enabled(*s)) {
            // One service always stays, or there is nothing to search.
            self.config.disabled.push(source);
        } else {
            return;
        }
        if !self.enabled(self.source) {
            self.source = Source::ALL.into_iter().find(|s| self.enabled(*s)).unwrap_or(self.source);
        }
        self.filter = self.filter.filter(|f| self.enabled(*f));
        self.likes_filter = None;
        self.quick = None;
        self.quick_asked.0.clear();
        self.save_config();
        if on {
            if source == Source::Spotify {
                self.player.warm_spotify();
            }
            self.sync(vec![source]);
        } else if self.active_mix.and_then(MixMode::source) == Some(source) {
            self.clear_wave();
            self.use_vibe("Площадка отключена. Включаю общий микс");
        }
        self.load_home();
    }

    pub fn set_immersive(&mut self, on: bool) {
        self.immersive = on;
        self.karaoke &= on;
        self.ctx.send_viewport_cmd(ViewportCommand::Fullscreen(on));
        if on {
            self.scrolled.clear();
            self.load_lyrics();
        }
    }

    pub(crate) fn pin_vibe_track(&mut self, track: &Track) {
        if self.active_mix == Some(MixMode::Vibe) {
            self.vibe_pinned.insert((track.source, track.id.clone()));
        }
    }

    pub fn play_next(&mut self, track: Track) {
        self.pin_vibe_track(&track);
        if self.current.is_none() {
            self.play_list(vec![track], 0);
        } else {
            self.queue.insert((self.index + 1).min(self.queue.len()), track);
        }
    }

    pub fn enqueue(&mut self, track: Track) {
        self.pin_vibe_track(&track);
        if self.current.is_none() {
            self.play_list(vec![track], 0);
        } else {
            self.queue.push(track);
        }
    }

    /// Searches the track's own service for the artist or a tag.
    pub fn search_for(&mut self, source: Source, query: &str) {
        self.source = source;
        self.query = query.to_string();
        self.search();
    }

    /// Stores a dragged panel width once the pointer is released.
    pub fn remember_width(&mut self, ctx: &egui::Context, width: f32) {
        let saved = &mut self.config.panel_width;
        if (*saved - width).abs() > 1.0 && !ctx.input(|i| i.pointer.any_down()) {
            *saved = width;
            self.save_config();
        }
    }

    pub fn load_likes(&mut self) {
        let config = self.config.clone();
        for source in Source::ACCOUNTS {
            if !self.enabled(source) || !sources::likes_signed_in(source, &config) {
                continue;
            }
            if matches!(self.liked.get(&source), Some(Load::Loading | Load::Ready(_)))
                || self.pending_likes.contains(&source)
            {
                continue;
            }
            let revision = self.like_revision(source);
            self.liked.insert(source, Load::Loading);
            let config = config.clone();
            self.task(move || {
                let found = sources::tracks(&Collection::new(source, "likes", ""), &config);
                Box::new(move |app| {
                    app.receive_likes(source, revision, found);
                })
            });
        }
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.config.scale = scale.clamp(crate::settings::SCALES.0, crate::settings::SCALES.1);
        self.ctx.set_zoom_factor(self.config.scale);
        self.save_config();
    }

    pub fn apply_eq(&mut self) {
        self.player.set_filter(eq::filter(&self.config));
    }

    pub fn load_devices(&mut self) {
        self.task(|| {
            let found = Player::devices();
            Box::new(move |app| app.devices = found)
        });
    }

    // Window

    pub fn set_mini(&mut self, mini: bool) {
        self.mini = mini;
        let size = egui::vec2(MINI[0], MINI[1]);
        let (min, size, level) = if mini {
            (size, size, egui::WindowLevel::AlwaysOnTop)
        } else {
            (MIN_SIZE.into(), SIZE.into(), egui::WindowLevel::Normal)
        };
        self.ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(min));
        self.ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        self.ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            if self.mini {
                self.set_mini(false);
            }
            self.focus_search = true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::B)) {
            self.config.compact_sidebar = !self.config.compact_sidebar;
            self.save_config();
        }
        let typing = ctx.egui_wants_keyboard_input();
        // The lyrics editor has its own keys and keeps the others from the player.
        if self.author.is_some() {
            self.author_keys(ctx, typing);
            return;
        }
        if typing {
            return;
        }
        if self.immersive && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.set_immersive(false);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space)) {
            self.toggle();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::ArrowRight)) {
            self.next();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::ArrowLeft)) {
            self.previous();
        }
        let position = self.player.snapshot().position;
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowRight)) {
            self.seek(position + 10.0);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowLeft)) {
            self.seek(position - 10.0);
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        // Setup is a bare card; everything else paints on an opaque ground.
        if self.onboarding.is_some() {
            [0.0; 4]
        } else {
            egui::Color32::from_rgb(12, 12, 12).to_normalized_gamma_f32()
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok(apply) = self.done.try_recv() {
            apply(self);
        }
        if let Some(track) = self.player.take_spotify_track() {
            self.follow_spotify_track(track);
        }
        let state = self.player.snapshot();
        self.observe_listening(&state);
        self.mark_wave_started(&state);
        if state.advert != self.advert {
            self.advert = state.advert;
            if self.advert {
                self.notify(Kind::Info, "Пропускаем рекламу Spotify");
            }
        }
        let error = state.error;
        if error != self.playback_error {
            if let Some(message) = &error {
                self.notify(Kind::Error, message.clone());
            }
            self.playback_error = error;
        }
        if self.player.take_ended() {
            self.finished();
        }
        self.update_discord();
        if self.checkpoint_at.elapsed() >= Duration::from_secs(5) {
            self.save_playback();
        }
        // Keeps auto-advance working while the window is idle or hidden.
        if self.current.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        if !self.drag_locked {
            self.drag_locked = crate::views::lock_native_drag();
        }
        crate::views::relock_native_drag(ui.ctx());
        // A picture dropped onto the window becomes the profile photo.
        let dropped = ui.ctx().input(|i| i.raw.dropped_files.iter().find_map(|f| Some(f.path().to_path_buf()).filter(|p| p.is_file())));
        if let Some(path) = dropped {
            self.set_avatar(&path);
        }
        if self.onboarding.is_some() {
            self.onboarding_screen(ui);
            self.settings_window(&ui.ctx().clone());
            self.window_controls(ui.ctx());
            self.toasts.show(ui.ctx(), false);
            return;
        }
        // egui handles ⌘+ and ⌘− itself; remember what the user chose.
        let zoom = ui.ctx().zoom_factor();
        if (zoom - self.config.scale).abs() > 0.001 {
            self.set_scale(zoom);
        }
        // Keys wait until the start screen is gone, so that nothing starts unseen.
        if !self.splash_screen(&ui.ctx().clone()) {
            self.keyboard(&ui.ctx().clone());
        }
        self.settings_window(&ui.ctx().clone());
        self.author_window(&ui.ctx().clone());
        let state = self.player.snapshot();
        if self.mini {
            self.mini_player(ui, &state);
        } else if self.immersive {
            self.immersive_view(ui, &state);
        } else {
            // Panels claim space in order: the player spans the whole width.
            self.top_bar(ui, state.loading);
            self.player_bar(ui, &state);
            self.sidebar(ui);
            self.track_panel(ui, &state);
            self.content(ui);
            self.equaliser(ui.ctx());
        }
        self.toasts.show(ui.ctx(), self.mini);
        self.window_controls(ui.ctx());
    }

    #[cfg(windows)]
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.shut_down();
    }

    #[cfg(not(windows))]
    fn on_exit(&mut self) {
        self.shut_down();
    }
}

impl App {
    fn shut_down(&mut self) {
        if let Some(track) = self.player.take_spotify_track() {
            self.follow_spotify_track(track);
        }
        self.observe_listening(&self.player.snapshot());
        self.save_playback();
        let _ = store::save_config(&self.config);
        self.player.shutdown();
        let _ = crate::network::configure(false);
    }
}

fn greeting() -> String {
    let hour: u32 = crate::sys::hour().unwrap_or(12);
    match hour {
        5..=11 => "ДОБРОЕ УТРО",
        12..=17 => "ДОБРЫЙ ДЕНЬ",
        18..=22 => "ДОБРЫЙ ВЕЧЕР",
        _ => "ДОБРОЙ НОЧИ",
    }
    .to_string()
}

fn random(below: u64) -> u64 {
    use std::hash::{BuildHasher, RandomState};
    let time = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    RandomState::new().hash_one(time) % below.max(1)
}

fn shuffle<T>(items: &mut [T]) {
    for i in (1..items.len()).rev() {
        items.swap(i, random(i as u64 + 1) as usize);
    }
}
