//! Playback through Spotify Web Playback SDK or an mpv process over JSON IPC.

use crate::{
    model::{Source, Track},
    soundcloud, spotify,
    spotify_playback::{Event as SpotifyEvent, Playback},
    spotify_web_auth,
    store::Config,
    sys::{self, Pipe},
    tools, yandex, ytmusic,
};
use librespot_core::SpotifyUri;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

static MPV_IDS: AtomicU64 = AtomicU64::new(100);
const SPOTIFY_IDLE_RENEWAL: Duration = Duration::from_secs(180);

#[derive(Clone)]
struct MpvLoad {
    track: Arc<Track>,
    config: Arc<Config>,
    attempt: u8,
    backend: Option<u64>,
    command: Option<u64>,
    entry: Option<u64>,
}

impl MpvLoad {
    fn matches_file(&self, file: Option<u64>) -> bool {
        self.entry.is_some() && self.entry == file
    }
}

#[derive(Default, Clone)]
pub struct State {
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub loading: bool,
    /// Set once when a track finishes by itself.
    pub ended: bool,
    pub error: Option<String>,
    spotify: bool,
    spotify_backend: Option<u64>,
    spotify_uri: Option<String>,
    spotify_title: Option<String>,
    /// Spotify Free is playing an advertisement.
    pub advert: bool,
    spotify_resume: bool,
    spotify_retries: u8,
    spotify_restart_at: Option<Instant>,
    spotify_ready: bool,
    spotify_device_id: Option<String>,
    spotify_idle_since: Option<Instant>,
    spotify_standby_retry_at: Option<Instant>,
    pub spotify_finished: bool,
    pending_spotify_track: Option<Track>,
    yandex_listening: Option<yandex::Listening>,
    mpv_path: Option<Arc<str>>,
    mpv_load: Option<MpvLoad>,
    mpv_file: Option<u64>,
    seeking: bool,
    /// Counts the presses of play and pause.
    presses: u64,
    /// Bumped on every new track so that stale workers can bail out.
    generation: u64,
}

impl State {
    pub fn listening(&self) -> bool {
        !self.paused && !self.loading && !self.seeking && !self.spotify_finished && self.error.is_none()
    }

    /// Nothing is loaded to go on with: the queue ran out, or the stream was given up.
    pub fn unloaded(&self) -> bool {
        !self.spotify && self.mpv_load.is_none()
    }

    fn spotify_idle(&self) -> bool {
        !self.spotify || self.paused || self.spotify_finished
    }

    fn spotify_playing(&self) -> bool {
        self.spotify_ready && self.spotify && !self.paused && !self.loading && !self.spotify_finished && self.error.is_none()
    }
}

struct SpotifyStandby {
    playback: Playback,
    device_id: Option<String>,
}

struct Mpv {
    id: u64,
    child: Child,
    socket: Pipe,
}

#[derive(Clone)]
pub struct Player {
    pub state: Arc<Mutex<State>>,
    mpv: Arc<Mutex<Option<Mpv>>>,
    spotify: Arc<Mutex<Option<Playback>>>,
    spotify_standby: Arc<Mutex<Option<SpotifyStandby>>>,
    keep_spotify_connected: Arc<AtomicBool>,
    spotify_webkit: Arc<AtomicBool>,
    spotify_supervisor: Arc<AtomicBool>,
    mpv_warming: Arc<AtomicBool>,
    volume: Arc<Mutex<f32>>,
    filter: Arc<Mutex<String>>,
    device: Arc<Mutex<Option<String>>>,
    repaint: Arc<dyn Fn() + Send + Sync>,
}

impl Player {
    pub fn new(volume: f32, repaint: impl Fn() + Send + Sync + 'static) -> Self {
        Player {
            state: Default::default(),
            mpv: Default::default(),
            spotify: Default::default(),
            spotify_standby: Default::default(),
            keep_spotify_connected: Default::default(),
            spotify_webkit: Arc::new(AtomicBool::new(true)),
            spotify_supervisor: Default::default(),
            mpv_warming: Default::default(),
            volume: Arc::new(Mutex::new(volume)),
            filter: Default::default(),
            device: Default::default(),
            repaint: Arc::new(repaint),
        }
    }

    pub fn snapshot(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    pub fn take_ended(&self) -> bool {
        std::mem::take(&mut self.state.lock().unwrap().ended)
    }

    pub fn take_spotify_track(&self) -> Option<Track> {
        self.state.lock().unwrap().pending_spotify_track.take()
    }

    pub fn set_spotify_webkit(&self, webkit: bool) {
        if self.spotify_webkit.swap(webkit, Ordering::AcqRel) != webkit {
            self.disconnect_spotify();
            let mut s = self.state.lock().unwrap();
            if s.spotify { s.error = None; s.spotify_resume = true; }
        }
    }

    fn spotify_signed_in(&self) -> bool {
        if self.spotify_webkit.load(Ordering::Acquire) { spotify_web_auth::signed_in() }
        else { crate::spotify_browser::configured() }
    }

    pub fn warm_spotify(&self) {
        if !self.spotify_signed_in() {
            return;
        }
        if !self.keep_spotify_connected.swap(true, Ordering::AcqRel) {
            // The supervisor also needs to run while the main window is in the background.
            crate::spotify_playback::keep_active();
        }
        self.ensure_spotify_in_background();
    }

    pub fn playback_ready(&self) -> bool {
        !self.mpv_warming.load(Ordering::Acquire)
            && (!self.keep_spotify_connected.load(Ordering::Acquire)
                || self.state.lock().unwrap().spotify_ready)
    }

    fn ensure_spotify_in_background(&self) {
        if self.spotify_supervisor.swap(true, Ordering::AcqRel) {
            return;
        }
        let player = self.clone();
        thread::spawn(move || {
            while player.keep_spotify_connected.load(Ordering::Acquire) {
                player.poll_spotify_backend();
                thread::sleep(Duration::from_millis(400));
            }
            player.spotify_supervisor.store(false, Ordering::Release);
            if player.keep_spotify_connected.load(Ordering::Acquire) {
                player.ensure_spotify_in_background();
            }
        });
    }

    fn poll_spotify_backend(&self) {
        let mut s = self.state.lock().unwrap();
        if !self.keep_spotify_connected.load(Ordering::Acquire) {
            return;
        }
        let mut slot = self.spotify.lock().unwrap();
        let mut standby = self.spotify_standby.lock().unwrap();
        // Never retire a healthy device just to start its replacement. Once the
        // replacement is ready, swap only during idle or a real disconnection.
        if standby.as_ref().is_some_and(|candidate| {
            slot.is_none() || candidate.device_id.is_some() && (s.spotify_idle() || !s.spotify_ready)
        }) {
            self.activate_spotify_standby(&mut s, &mut slot, standby.take().unwrap());
        }
        if slot.is_none() {
            if s.spotify_restart_at.is_some_and(|at| Instant::now() < at) {
                return;
            }
            if !self.spotify_signed_in() {
                return;
            }
            let playback = match self.spawn_spotify() {
                Ok(playback) => playback,
                Err(error) => {
                    s.spotify_restart_at = Some(Instant::now() + Duration::from_secs(3));
                    if s.spotify && s.loading && s.spotify_resume {
                        Self::spotify_failure(&mut s, error.strip_prefix("Spotify: ").unwrap_or(&error));
                        (self.repaint)();
                    }
                    return;
                }
            };
            s.spotify_backend = Some(playback.id);
            s.spotify_ready = false;
            s.spotify_device_id = None;
            s.spotify_idle_since = None;
            s.spotify_restart_at = None;
            self.warm_spotify_instance(&playback, s.generation);
            *slot = Some(playback);
        }
        let now = Instant::now();
        if self.spotify_webkit.load(Ordering::Acquire) && s.spotify_idle() && s.spotify_ready {
            let idle_since = *s.spotify_idle_since.get_or_insert(now);
            if standby.is_none() && now.saturating_duration_since(idle_since) >= SPOTIFY_IDLE_RENEWAL
                && s.spotify_standby_retry_at.is_none_or(|at| now >= at)
            {
                match self.spawn_spotify() {
                    Ok(playback) => {
                        crate::spotify_playback::diagnostic("Preparing an idle replacement");
                        self.warm_spotify_instance(&playback, s.generation);
                        *standby = Some(SpotifyStandby { playback, device_id: None });
                    }
                    Err(_) => s.spotify_standby_retry_at = Some(now + Duration::from_secs(10)),
                }
            }
        } else if !s.spotify_idle() {
            s.spotify_idle_since = None;
            if s.spotify_playing() {
                if let Some(candidate) = standby.take() {
                    candidate.playback.retire();
                }
            }
        }
        if s.spotify_ready && s.spotify && s.spotify_resume && !s.paused && s.error.is_none() {
            self.load_spotify(&mut s, slot.as_ref().unwrap());
        }
    }

    fn warm_spotify_instance(&self, playback: &Playback, generation: u64) {
        let volume = *self.volume.lock().unwrap() / 100.0;
        if playback.send(json!({ "type": "warm", "volume": volume, "generation": generation })).is_err() {
            playback.stop();
        }
    }

    fn activate_spotify_standby(&self, s: &mut State, slot: &mut Option<Playback>, candidate: SpotifyStandby) {
        if s.spotify && s.spotify_uri.is_some() && !s.spotify_finished && s.error.is_none() {
            if !s.spotify_resume {
                s.generation += 1;
            }
            s.spotify_resume = true;
            s.loading = !s.paused;
        }
        s.spotify_backend = Some(candidate.playback.id);
        s.spotify_ready = candidate.device_id.is_some();
        s.spotify_device_id = candidate.device_id;
        s.spotify_idle_since = (s.spotify_idle() && s.spotify_ready).then(Instant::now);
        s.spotify_standby_retry_at = None;
        s.spotify_restart_at = None;
        self.warm_spotify_instance(&candidate.playback, s.generation);
        crate::spotify_playback::diagnostic("Switched to the prepared Spotify device");
        // Drop the retired process only after switching the state and command output.
        if let Some(previous) = slot.replace(candidate.playback) {
            previous.retire();
        }
    }

    pub fn warm_mpv(&self) {
        if self.mpv_warming.swap(true, Ordering::AcqRel) {
            return;
        }
        let player = self.clone();
        thread::spawn(move || {
            let _ = player.ensure_mpv();
            player.mpv_warming.store(false, Ordering::Release);
            (player.repaint)();
        });
    }

    fn spawn_spotify(&self) -> Result<Playback, String> {
        let player = self.clone();
        if self.spotify_webkit.load(Ordering::Acquire) {
            Playback::spawn(move |id, event| player.spotify_event(id, event))
        } else {
            crate::spotify_browser::spawn(move |id, event| player.spotify_event(id, event))
        }
    }

    /// Restore the transport without contacting a streaming service or starting audio.
    pub fn restore_paused(&self, position: f64, duration: f64) {
        let mut s = self.state.lock().unwrap();
        s.duration = duration.max(0.0);
        s.position = position.max(0.0).min(s.duration);
        s.paused = true;
    }

    #[cfg(test)]
    pub fn play(&self, track: Track, cfg: Config, record_yandex: bool) {
        self.play_from(track, cfg, record_yandex, 0.0);
    }

    pub fn play_from(&self, track: Track, cfg: Config, record_yandex: bool, position: f64) {
        let mut silence = None;
        let generation = {
            let mut s = self.state.lock().unwrap();
            let _ = s.yandex_listening.take().and_then(yandex::Listening::submit);
            let generation = s.generation + 1;
            if s.spotify_backend.is_some() {
                let command = if track.source == Source::Spotify { "select" } else { "stop" };
                let _ = self.spotify_command(json!({ "type": command, "generation": generation }));
                if command == "stop" && !self.spotify_webkit.load(Ordering::Acquire) {
                    if let Some(browser) = self.spotify.lock().unwrap().as_ref() {
                        let (ack, done) = std::sync::mpsc::channel();
                        if browser.control.send(crate::spotify_playback::HelperMessage::Silence(ack)).is_ok() {
                            silence = Some(done);
                        }
                    }
                }
            }
            *s = State {
                duration: track.duration,
                position: position.max(0.0).min(track.duration.max(0.0)),
                loading: true,
                spotify: track.source == Source::Spotify,
                spotify_backend: s.spotify_backend,
                spotify_uri: (track.source == Source::Spotify).then(|| track.url.clone()),
                spotify_title: (track.source == Source::Spotify).then(|| track.title.clone()),
                spotify_restart_at: s.spotify_restart_at,
                spotify_ready: s.spotify_ready,
                spotify_device_id: s.spotify_device_id.clone(),
                spotify_idle_since: s.spotify_idle_since,
                spotify_standby_retry_at: s.spotify_standby_retry_at,
                yandex_listening: (record_yandex && track.source == Source::Yandex && !cfg.yandex_token.is_empty())
                    .then(|| yandex::Listening::new(&track.id, &cfg.yandex_token)),
                mpv_load: (track.source != Source::Spotify).then(|| MpvLoad {
                    track: Arc::new(track.clone()), config: Arc::new(cfg), attempt: 0,
                    backend: None, command: None, entry: None,
                }),
                generation,
                ..Default::default()
            };
            s.generation
        };
        let player = self.clone();
        thread::spawn(move || {
            if track.source == Source::Spotify {
                if let Err(e) = player.start_spotify(&track, generation) {
                    player.fail(generation, e);
                }
            } else {
                if let Some(done) = silence {
                    if done.recv_timeout(Duration::from_secs(5)).is_err() {
                        player.fail(generation, "Spotify: не удалось подтвердить остановку воспроизведения".into());
                        (player.repaint)();
                        return;
                    }
                }
                player.load_mpv(generation, 0);
            }
            (player.repaint)();
        });
    }

    fn load_mpv(&self, generation: u64, attempt: u8) {
        if let Err(error) = self.start_mpv(generation, attempt) {
            self.retry_mpv(generation, attempt, error, false);
        }
    }

    fn start_mpv(&self, generation: u64, attempt: u8) -> Result<(), String> {
        let load = {
            let s = self.state.lock().unwrap();
            let Some(load) = s.mpv_load.as_ref().filter(|l| s.generation == generation && l.attempt == attempt) else {
                return Ok(());
            };
            load.clone()
        };
        let (track, cfg) = (&load.track, &load.config);
        let mut options = serde_json::Map::new();
        if matches!(track.source, Source::Yandex | Source::YouTube) {
            options.insert("ytdl".into(), json!("no"));
            options.insert("network-timeout".into(), json!("8"));
        }
        let url = match track.source {
            Source::Yandex => yandex::stream_variant(&track.id, &cfg.yandex_token, attempt as usize)?,
            // yt-dlp, inside mpv, covers whatever the quick way cannot.
            Source::SoundCloud => {
                if cfg.soundcloud_token.is_empty() {
                    soundcloud::stream(&track.url, &cfg.soundcloud_token).unwrap_or_else(|_| track.url.clone())
                } else {
                    soundcloud::account_stream(&track.id)
                        .or_else(|_| soundcloud::stream(&track.url, &cfg.soundcloud_token))
                        .unwrap_or_else(|_| track.url.clone())
                }
            }
            Source::YouTube => {
                let audio = ytmusic::audio(&track.url, attempt != 0)?;
                if let Some(agent) = audio.user_agent {
                    options.insert("user-agent".into(), json!(agent));
                }
                if let Some(referrer) = audio.referrer {
                    options.insert("referrer".into(), json!(referrer));
                }
                audio.url
            }
            _ => track.url.clone(),
        };
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return Err("Некорректная ссылка на трек".into());
        }
        self.ensure_mpv()?;
        let mut s = self.state.lock().unwrap();
        if s.spotify || s.generation != generation || s.mpv_load.as_ref().is_none_or(|load| load.attempt != attempt) {
            return Ok(());
        }
        let mut slot = self.mpv.lock().unwrap();
        let mpv = slot.as_mut().ok_or("Аудиодвижок отключился")?;
        let command = MPV_IDS.fetch_add(1, Ordering::Relaxed);
        let load = s.mpv_load.as_mut().unwrap();
        load.backend = Some(mpv.id);
        load.command = Some(command);
        if let Some(listening) = &mut s.yandex_listening {
            listening.set_stream(&url);
            listening.discontinuity();
        }
        if s.position > 0.0 {
            options.insert("start".into(), json!(s.position.to_string()));
        }
        writeln!(mpv.socket, "{}", json!({
            "command": ["loadfile", url, "replace", -1, options], "request_id": command
        })).map_err(|_| "Аудиодвижок не принял трек")?;
        write(&mut slot, json!(["set_property", "pause", s.paused]));
        drop(slot);
        drop(s);
        let player = self.clone();
        spotify::runtime().spawn(async move {
            tokio::time::sleep(Duration::from_secs(14)).await;
            let s = player.state.lock().unwrap();
            if s.loading && s.generation == generation
                && s.mpv_load.as_ref().is_some_and(|load| load.command == Some(command))
            {
                drop(s);
                player.retry_mpv(generation, attempt, "Поток слишком долго не запускается".into(), true);
            }
        });
        Ok(())
    }

    fn retry_mpv(&self, generation: u64, attempt: u8, reason: String, only_loading: bool) {
        let mut s = self.state.lock().unwrap();
        if s.generation != generation || (only_loading && !s.loading) {
            return;
        }
        let playing = !s.loading;
        let Some(load) = s.mpv_load.as_mut().filter(|load| load.attempt == attempt) else { return };
        let source = load.track.source;
        let stop = load.command.is_some();
        // A stream that broke off halfway is worth another try with any service.
        let retry = attempt == 0 && (playing || matches!(source, Source::Yandex | Source::YouTube));
        if retry {
            load.attempt += 1;
            load.command = None;
            load.entry = None;
            s.loading = true;
            s.mpv_file = None;
        } else {
            s.mpv_load = None;
            s.loading = false;
            s.paused = true;
            s.error = Some(if reason.starts_with(source.name()) { reason } else { format!("{} · {reason}", source.name()) });
            let _ = s.yandex_listening.take().and_then(yandex::Listening::submit);
        }
        if stop {
            self.send(json!(["stop"]));
        }
        drop(s);
        (self.repaint)();
        if retry {
            let player = self.clone();
            thread::spawn(move || player.load_mpv(generation, attempt + 1));
        }
    }

    fn start_spotify(&self, track: &Track, generation: u64) -> Result<(), String> {
        let uri = spotify::uri(&track.url)?;
        if !matches!(uri, SpotifyUri::Track { .. }) {
            return Err("Spotify: некорректная ссылка на трек".into());
        }
        {
            let s = self.state.lock().unwrap();
            if s.generation != generation {
                return Ok(());
            }
            self.send(json!(["stop"]));
        }
        if !self.spotify_signed_in() {
            return Err(if self.spotify_webkit.load(Ordering::Acquire) { "Spotify: войдите в аккаунт в настройках" } else { "Spotify: войдите в веб-плеер через настройки" }.into());
        }
        self.warm_spotify();
        self.poll_spotify_backend();
        let mut s = self.state.lock().unwrap();
        if s.generation != generation {
            return Ok(());
        }
        let mut slot = self.spotify.lock().unwrap();
        let playback = if let Some(playback) = slot.as_ref() {
            playback
        } else {
            slot.insert(self.spawn_spotify()?)
        };
        s.spotify_backend = Some(playback.id);
        if !self.spotify_webkit.load(Ordering::Acquire) && !s.spotify_ready {
            s.spotify_resume = true;
            // Wait for the browser to restore its signed-in session.
            let player = self.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(30));
                let mut s = player.state.lock().unwrap();
                if s.generation == generation && s.loading && !s.spotify_ready {
                    Self::spotify_failure(&mut s, "Веб-плеер Spotify не готов. Проверьте вход в настройках");
                    (player.repaint)();
                }
            });
        } else {
            self.load_spotify(&mut s, playback);
        }
        Ok(())
    }

    fn load_spotify(&self, s: &mut State, playback: &Playback) {
        let Some(uri) = &s.spotify_uri else { return };
        let generation = s.generation;
        let backend = playback.id;
        s.loading = true;
        s.spotify_resume = false;
        if playback.send(json!({
            "type": "load",
            "generation": generation,
            "uri": uri,
            "title": s.spotify_title,
            "position_ms": (s.position * 1000.0).round() as u32,
            "paused": s.paused,
            "volume": *self.volume.lock().unwrap() / 100.0,
        })).is_err() {
            playback.stop();
            return;
        }
        // The hidden browser keeps its own time, which advertisements do not count towards.
        if !self.spotify_webkit.load(Ordering::Acquire) {
            return;
        }
        let player = self.clone();
        spotify::runtime().spawn(async move {
            tokio::time::sleep(Duration::from_secs(40)).await;
            let s = player.state.lock().unwrap();
            if s.generation == generation && s.spotify_backend == Some(backend) && s.loading {
                if let Some(playback) = player.spotify.lock().unwrap().as_ref() {
                    playback.stop();
                }
            }
        });
    }

    fn spotify_event(&self, backend: u64, event: SpotifyEvent) {
        let mut s = self.state.lock().unwrap();
        if s.spotify_backend != Some(backend) {
            let mut standby = self.spotify_standby.lock().unwrap();
            let Some(candidate) = standby.as_mut().filter(|candidate| candidate.playback.id == backend) else { return };
            let ready = matches!(&event, SpotifyEvent::Ready { .. });
            match event {
                SpotifyEvent::Ready { device_id } => candidate.device_id = Some(device_id),
                SpotifyEvent::DeviceLost | SpotifyEvent::Disconnected { .. } => candidate.device_id = None,
                SpotifyEvent::Closed { .. } | SpotifyEvent::Failed { .. } => {
                    standby.take();
                    s.spotify_standby_retry_at = Some(Instant::now() + Duration::from_secs(10));
                }
                _ => {}
            }
            drop(standby);
            drop(s);
            if ready {
                self.poll_spotify_backend();
            }
            return;
        }
        let ready = matches!(&event, SpotifyEvent::Ready { .. });
        let interrupted = matches!(&event, SpotifyEvent::Closed { .. })
            || matches!(&event, SpotifyEvent::Disconnected { generation, .. } if *generation == s.generation);
        match event {
            SpotifyEvent::State { generation, position_ms, duration_ms, paused, track }
                if s.generation == generation && (track.is_some() || (s.spotify && !s.spotify_finished)) =>
            {
                if let Some(track) = track {
                    if !s.spotify {
                        let _ = s.yandex_listening.take().and_then(yandex::Listening::submit);
                        s.mpv_load = None;
                        s.mpv_file = None;
                        self.send(json!(["stop"]));
                    }
                    s.spotify = true;
                    s.spotify_finished = false;
                    s.ended = false;
                    s.error = None;
                    s.spotify_uri = Some(track.url.clone());
                    s.spotify_title = Some(track.title.clone());
                    s.pending_spotify_track = Some(track);
                }
                s.advert = false;
                s.position = position_ms as f64 / 1000.0;
                s.duration = duration_ms as f64 / 1000.0;
                s.paused = paused;
                s.loading = false;
                s.spotify_resume = false;
                s.spotify_retries = 0;
            }
            SpotifyEvent::Ended { generation } if s.spotify && s.generation == generation => {
                s.position = s.duration;
                s.paused = true;
                s.loading = false;
                s.ended = true;
                s.spotify_finished = true;
            }
            SpotifyEvent::Failed { generation, message }
                if s.spotify && generation.is_none_or(|generation| generation == s.generation) =>
            {
                if s.paused && !s.loading && s.error.is_none() {
                    // A broken idle decoder is recoverable. Only playback requested
                    // by the user should surface a track error.
                    s.spotify_ready = false;
                    s.spotify_device_id = None;
                    Self::spotify_interrupted(&mut s, &message);
                    if let Some(playback) = self.spotify.lock().unwrap().as_ref() {
                        playback.stop();
                    }
                } else {
                    Self::spotify_failure(&mut s, &message);
                    s.generation += 1;
                    let _ = self.spotify_command(json!({ "type": "stop", "generation": s.generation }));
                }
            }
            SpotifyEvent::Detached { generation } if generation == s.generation && s.spotify && !s.spotify_finished => {
                s.paused = true;
                s.loading = false;
                s.spotify_resume = true;
            }
            SpotifyEvent::Disconnected { generation, refresh } => {
                s.spotify_ready = false;
                s.spotify_device_id = None;
                if refresh {
                    spotify_web_auth::refresh_next_access();
                }
                if generation == s.generation {
                    Self::spotify_interrupted(&mut s, "Соединение прервалось");
                }
            }
            SpotifyEvent::Ad { generation, active } if generation == s.generation => s.advert = active,
            SpotifyEvent::Ready { device_id } => {
                s.spotify_ready = true;
                s.spotify_device_id = Some(device_id);
                s.spotify_idle_since = s.spotify_idle().then(Instant::now);
                crate::spotify_playback::diagnostic("Spotify device ready");
            }
            SpotifyEvent::DeviceLost => {
                s.spotify_ready = false;
                s.spotify_device_id = None;
                crate::spotify_playback::diagnostic("Spotify device lost");
            }
            SpotifyEvent::Closed { reason } => {
                s.spotify_backend = None;
                s.spotify_ready = false;
                s.spotify_device_id = None;
                s.spotify_idle_since = None;
                self.spotify.lock().unwrap().take();
                s.spotify_restart_at = Some(Instant::now() + Duration::from_millis(1200));
                Self::spotify_interrupted(&mut s, &reason);
            }
            _ => return,
        }
        let recovery = (interrupted && s.loading && s.spotify_resume).then_some(s.generation);
        drop(s);
        if ready || interrupted {
            self.poll_spotify_backend();
        }
        if let Some(generation) = recovery {
            let player = self.clone();
            spotify::runtime().spawn(async move {
                tokio::time::sleep(Duration::from_secs(70)).await;
                let mut s = player.state.lock().unwrap();
                if s.generation == generation && s.loading && s.spotify_resume && !s.spotify_ready {
                    Self::spotify_failure(&mut s, "Не удалось восстановить соединение");
                    drop(s);
                    (player.repaint)();
                }
            });
        }
        (self.repaint)();
    }

    fn spotify_interrupted(s: &mut State, reason: &str) {
        if !s.spotify || s.spotify_finished || s.spotify_resume || s.error.is_some() || s.spotify_uri.is_none() {
            return;
        }
        s.generation += 1;
        if s.spotify_retries >= 3 && !s.paused {
            Self::spotify_failure(s, reason);
            return;
        }
        s.spotify_resume = true;
        s.loading = !s.paused;
        if !s.paused {
            s.spotify_retries += 1;
        }
    }

    fn spotify_failure(s: &mut State, message: &str) {
        s.loading = false;
        s.paused = true;
        s.spotify_resume = false;
        s.error = Some(format!("Spotify: {message}"));
    }

    fn spotify_command(&self, command: Value) -> Result<(), String> {
        if let Some(playback) = self.spotify.lock().unwrap().as_ref() {
            playback.send(command)?;
        }
        Ok(())
    }

    fn fail(&self, generation: u64, error: String) {
        let mut s = self.state.lock().unwrap();
        if s.generation == generation {
            s.loading = false;
            s.paused = true;
            s.error = Some(error);
            if s.spotify {
                let _ = self.spotify_command(json!({ "type": "stop", "generation": generation }));
            }
        }
    }

    /// Output devices known to mpv: (id, readable name).
    pub fn devices() -> Vec<(String, String)> {
        let Some(bin) = tools::find("mpv") else { return Vec::new() };
        let Ok(out) = crate::sys::command(bin).arg("--audio-device=help").output() else { return Vec::new() };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| {
                let (id, name) = l.trim().strip_prefix('\'')?.split_once('\'')?;
                (id == "auto" || id.starts_with("coreaudio/") || id.starts_with("wasapi/"))
                    .then(|| (id.to_string(), name.trim().trim_matches(['(', ')']).to_string()))
            })
            .collect()
    }

    /// An mpv audio filter chain combining normalization and equalization.
    pub fn set_filter(&self, filter: String) {
        *self.filter.lock().unwrap() = filter.clone();
        self.send(json!(["set_property", "af", filter]));
    }

    pub fn set_device(&self, id: &str) {
        *self.device.lock().unwrap() = Some(id.to_string());
        self.send(json!(["set_property", "audio-device", id]));
    }

    fn ensure_mpv(&self) -> Result<(), String> {
        let mut slot = self.mpv.lock().unwrap();
        if let Some(mpv) = slot.as_mut() {
            if matches!(mpv.child.try_wait(), Ok(None)) {
                return Ok(());
            }
        }
        let bin = tools::need("mpv")?;
        static ONCE: std::sync::Once = std::sync::Once::new();
        // Engines of earlier runs that ended in a crash.
        #[cfg(not(test))]
        ONCE.call_once(|| sys::end_orphans(&["--idle=yes", "--input-ipc-server=", "/mono-"]));
        let path = sys::pipe_path(&format!("mono-{}.sock", std::process::id()));
        #[cfg(unix)]
        let _ = std::fs::remove_file(&path);
        let mut cmd = tools::media_command(bin);
        if let Some(proxy) = crate::network::http_proxy() {
            cmd.arg(format!("--http-proxy={proxy}"));
        }
        cmd.env("PATH", tools::path_env())
            .args(["--idle=yes", "--no-video", "--force-window=no", "--no-terminal", "--replaygain=no", "--ytdl-format=bestaudio/best"])
            // Do not probe every format before starting.
            .arg("--ytdl-raw-options-append=no-check-formats=")
            .arg(format!("--input-ipc-server={}", path.display()))
            .arg(format!("--volume={}", *self.volume.lock().unwrap()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(ytdl) = tools::find("yt-dlp") {
            cmd.arg(format!("--script-opts=ytdl_hook-ytdl_path={}", ytdl.display()));
        }
        if let Some(device) = self.device.lock().unwrap().as_ref() {
            cmd.arg(format!("--audio-device={device}"));
        }
        let child = cmd.spawn().map_err(|e| format!("mpv: {e}"))?;
        let started = Instant::now();
        let socket = loop {
            match sys::connect(&path) {
                Ok(s) => break s,
                Err(e) if started.elapsed() > Duration::from_secs(5) => {
                    return Err(format!("mpv не отвечает: {e}"));
                }
                Err(_) => thread::sleep(Duration::from_millis(50)),
            }
        };
        let reader = socket.try_clone().map_err(|e| e.to_string())?;
        let id = MPV_IDS.fetch_add(1, Ordering::Relaxed);
        *slot = Some(Mpv { id, child, socket });
        for (i, prop) in ["time-pos", "duration", "pause", "seeking", "path"].iter().enumerate() {
            write(&mut slot, json!(["observe_property", i + 1, prop]));
        }
        let filter = self.filter.lock().unwrap().clone();
        write(&mut slot, json!(["set_property", "af", filter]));
        let player = self.clone();
        thread::spawn(move || {
            for line in BufReader::new(reader).lines() {
                let Ok(line) = line else { break };
                if let Ok(event) = serde_json::from_str::<Value>(&line) {
                    player.handle(id, &event);
                }
            }
        });
        Ok(())
    }

    fn handle(&self, backend: u64, event: &Value) {
        let mut s = self.state.lock().unwrap();
        let Some(load) = s.mpv_load.as_ref().filter(|load| load.backend == Some(backend)) else {
            return;
        };
        let attempt = load.attempt;
        let generation = s.generation;
        if event["request_id"].as_u64().is_some_and(|id| load.command == Some(id)) {
            if let Some(entry) = event["data"]["playlist_entry_id"].as_u64() {
                s.mpv_load.as_mut().unwrap().entry = Some(entry);
            } else {
                drop(s);
                self.retry_mpv(generation, attempt, "Аудиодвижок не смог открыть поток".into(), false);
            }
            return;
        }
        let event_kind = event["event"].as_str();
        if event_kind == Some("start-file") {
            s.mpv_file = event["playlist_entry_id"].as_u64();
            return;
        }
        let file = if event_kind == Some("end-file") { event["playlist_entry_id"].as_u64() } else { s.mpv_file };
        if !load.matches_file(file) {
            return;
        }
        match event_kind {
            Some("property-change") => {
                let data = &event["data"];
                match event["name"].as_str() {
                    // While loading, these still describe the previous file.
                    Some("time-pos") if !s.loading => {
                        if let Some(position) = data.as_f64() {
                            s.position = position;
                            let path = s.mpv_path.clone();
                            if !s.paused && !s.seeking {
                                if let Some(listening) = &mut s.yandex_listening {
                                    if listening.is_stream(path.as_deref()) && *self.volume.lock().unwrap() > 0.0 {
                                        listening.sample(Instant::now(), position);
                                    } else {
                                        listening.discontinuity();
                                    }
                                }
                            }
                        }
                    }
                    Some("duration") => s.duration = data.as_f64().unwrap_or(s.duration),
                    Some("path") => s.mpv_path = data.as_str().map(Arc::from),
                    Some("pause") => {
                        s.paused = data.as_bool().unwrap_or(false);
                        if let Some(listening) = &mut s.yandex_listening {
                            listening.discontinuity();
                        }
                    }
                    Some("seeking") => {
                        s.seeking = data.as_bool().unwrap_or(false);
                        if let Some(listening) = &mut s.yandex_listening {
                            listening.discontinuity();
                        }
                    }
                    _ => return,
                }
            }
            Some("file-loaded") if s.paused => {
                s.loading = false;
            }
            Some("playback-restart") => {
                s.loading = false;
            }
            Some("end-file") => match event["reason"].as_str() {
                Some("eof") if !s.loading && (s.duration <= 0.0 || s.position + 12.0 >= s.duration) => {
                    s.ended = true;
                    s.mpv_load = None;
                    let _ = s.yandex_listening.take().and_then(yandex::Listening::submit);
                }
                Some("redirect") => {
                    s.mpv_load.as_mut().unwrap().entry = event["playlist_insert_id"].as_u64();
                }
                Some("error" | "eof") => {
                    let reason = match event["file_error"].as_str() {
                        Some("unrecognized file format") => "Формат потока не удалось открыть",
                        _ if !s.loading => "Аудиопоток оборвался",
                        _ => "Не удалось открыть аудиопоток",
                    };
                    drop(s);
                    self.retry_mpv(generation, attempt, reason.into(), false);
                    return;
                }
                _ => return,
            },
            _ => return,
        }
        drop(s);
        (self.repaint)();
    }

    fn send(&self, command: Value) {
        write(&mut self.mpv.lock().unwrap(), command);
    }

    /// After a long pause an engine may have lost the stream, the page or the sound
    /// device, and takes a resume without a sound. Then the track is loaded anew
    /// from where it stood.
    fn watch_resume(&self, generation: u64, press: u64) {
        let player = self.clone();
        spotify::runtime().spawn(async move {
            tokio::time::sleep(Duration::from_millis(2300)).await;
            let position = player.state.lock().unwrap().position;
            tokio::time::sleep(Duration::from_millis(2000)).await;
            let mut s = player.state.lock().unwrap();
            let stuck = s.generation == generation && s.presses == press && s.position == position
                && !s.loading && !s.ended && !s.advert && s.error.is_none();
            if !stuck {
                return;
            }
            s.generation += 1;
            s.paused = false;
            if s.spotify {
                if s.spotify_finished || s.spotify_uri.is_none() {
                    return;
                }
                s.loading = true;
                s.spotify_resume = true;
                s.spotify_retries = 0;
                drop(s);
                player.poll_spotify_backend();
            } else {
                let Some(load) = s.mpv_load.as_mut() else { return };
                *load = MpvLoad { attempt: 0, backend: None, command: None, entry: None, ..load.clone() };
                s.loading = true;
                s.mpv_file = None;
                let generation = s.generation;
                drop(s);
                // The device it was playing to may be gone as well.
                player.send(json!(["ao-reload"]));
                let player = player.clone();
                thread::spawn(move || player.load_mpv(generation, 0));
            }
            (player.repaint)();
        });
    }

    pub fn toggle(&self) {
        let mut s = self.state.lock().unwrap();
        s.paused = !s.paused;
        s.presses += 1;
        if !s.paused && !s.loading {
            self.watch_resume(s.generation, s.presses);
        }
        if s.spotify {
            if s.paused && s.loading {
                // Invalidate both the loading worker and any late browser events.
                s.generation += 1;
                s.loading = false;
                s.spotify_resume = true;
                s.pending_spotify_track = None;
                s.spotify_retries = 0;
                let _ = self.spotify_command(json!({"type": "stop", "generation": s.generation}));
            } else if s.spotify_resume {
                s.loading = !s.paused;
                if !s.paused {
                    s.generation += 1;
                    s.spotify_retries = 0;
                }
            } else if s.spotify_backend.is_some() && !s.spotify_resume {
                let _ = self.spotify_command(json!({
                    "type": "pause", "generation": s.generation, "paused": s.paused,
                }));
            }
        } else {
            self.send(json!(["set_property", "pause", s.paused]));
        }
    }

    pub fn seek(&self, seconds: f64) {
        let mut s = self.state.lock().unwrap();
        if let Some(listening) = &mut s.yandex_listening {
            listening.discontinuity();
        }
        s.position = seconds.clamp(0.0, s.duration.max(0.0));
        if s.spotify {
            if s.spotify_backend.is_some() && !s.spotify_finished && !s.spotify_resume {
                let _ = self.spotify_command(json!({
                    "type": "seek", "generation": s.generation, "position_ms": (s.position * 1000.0).round() as u32,
                }));
            }
        } else if s.generation != 0 && s.mpv_load.as_ref().is_none_or(|load| load.command.is_some()) {
            self.send(json!(["seek", s.position, "absolute"]));
        }
    }

    pub fn retry_spotify(&self) -> bool {
        let mut s = self.state.lock().unwrap();
        if !s.spotify || s.spotify_uri.is_none() || !self.spotify_signed_in() {
            return false;
        }
        s.generation += 1;
        s.error = None;
        s.ended = false;
        s.spotify_finished = false;
        s.paused = false;
        s.loading = true;
        s.spotify_resume = true;
        s.spotify_retries = 0;
        // A manual retry must also work if the SDK still thinks a dead device is ready.
        s.spotify_ready = false;
        s.spotify_restart_at = None;
        spotify_web_auth::refresh_next_access();
        if let Some(playback) = self.spotify.lock().unwrap().as_ref() {
            playback.stop();
        }
        drop(s);
        self.warm_spotify();
        true
    }

    pub fn set_volume(&self, volume: f32) {
        *self.volume.lock().unwrap() = volume;
        {
            let s = self.state.lock().unwrap();
            if s.spotify_backend.is_some() {
                let _ = self.spotify_command(json!({
                    "type": "volume", "generation": s.generation, "volume": volume / 100.0,
                }));
            }
        }
        self.send(json!(["set_property", "volume", volume]));
    }

    pub fn reload_spotify(&self) -> Option<Playback> {
        self.detach_spotify(true)
    }

    pub fn disconnect_spotify(&self) {
        if let Some(playback) = self.detach_spotify(false) { playback.close(); }
    }

    fn detach_spotify(&self, reload: bool) -> Option<Playback> {
        self.keep_spotify_connected.store(false, Ordering::Relaxed);
        let playback = {
            let mut s = self.state.lock().unwrap();
            s.spotify_backend = None;
            s.spotify_ready = false;
            s.spotify_device_id = None;
            s.spotify_idle_since = None;
            s.spotify_standby_retry_at = None;
            self.spotify_standby.lock().unwrap().take();
            if s.spotify {
                s.generation += 1;
                s.loading = false;
                s.paused = true;
                s.ended = false;
                s.pending_spotify_track = None;
                s.error = (!reload).then(|| "Войдите в Spotify".into());
                s.spotify_resume = reload;
                s.spotify_retries = 0;
                s.spotify_finished = false;
            }
            s.spotify_restart_at = None;
            self.spotify.lock().unwrap().take()
        };
        playback
    }

    pub fn reset_network(&self) {
        self.shutdown();
        let mut state = self.state.lock().unwrap();
        let generation = state.generation + 1;
        *state = State { generation, paused: true, ..Default::default() };
    }

    pub fn shutdown(&self) {
        let report = self.state.lock().unwrap().yandex_listening.take().and_then(yandex::Listening::submit);
        self.disconnect_spotify();
        if let Some(mut mpv) = self.mpv.lock().unwrap().take() {
            let _ = mpv.child.kill();
            let _ = mpv.child.wait();
        }
        if let Some(report) = report {
            let _ = report.recv_timeout(Duration::from_secs(2));
        }
    }
}

fn write(mpv: &mut Option<Mpv>, command: Value) {
    if let Some(mpv) = mpv {
        let _ = writeln!(mpv.socket, "{}", json!({ "command": command }));
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources;

    #[test]
    fn restored_playback_is_paused_and_can_be_scrubbed_without_a_backend() {
        let player = Player::new(70.0, || {});
        player.restore_paused(42.5, 120.0);
        let state = player.snapshot();
        assert_eq!(state.position, 42.5);
        assert_eq!(state.duration, 120.0);
        assert!(state.paused && !state.loading);
        assert!(state.mpv_load.is_none() && state.spotify_uri.is_none());
        player.seek(90.0);
        assert_eq!(player.snapshot().position, 90.0);
        assert!(player.snapshot().paused);
        assert!(player.mpv.lock().unwrap().is_none());
    }

    #[test]
    fn mpv_ignores_a_stale_file_and_leaves_a_failed_track_selected() {
        let player = Player::new(0.0, || {});
        let track = Track { source: Source::YouTube, id: "selected".into(), url: String::new(),
            title: String::new(), artist: String::new(), art: None, duration: 180.0 };
        *player.state.lock().unwrap() = State {
            generation: 2, loading: true, duration: 180.0,
            mpv_load: Some(MpvLoad { track: Arc::new(track), config: Default::default(), attempt: 1,
                backend: Some(5), command: Some(101), entry: None }),
            ..Default::default()
        };
        player.handle(5, &json!({"request_id":101, "data":{"playlist_entry_id":12}}));
        player.handle(5, &json!({"event":"end-file", "playlist_entry_id":11, "reason":"error"}));
        assert!(player.snapshot().loading);
        assert!(player.snapshot().error.is_none());
        player.handle(5, &json!({"event":"end-file", "playlist_entry_id":12, "reason":"error"}));
        let state = player.snapshot();
        assert!(state.error.unwrap().contains("Не удалось открыть аудиопоток"));
        assert!(state.paused && !state.loading && !state.ended);
    }

    #[test]
    #[ignore = "uses the signed-in Yandex account to resolve and play a muted Wave track"]
    fn live_wave_playback() {
        let cfg = crate::store::load_config();
        let (_, tracks) = yandex::wave(&cfg.yandex_token, None).unwrap();
        let player = Player::new(0.0, || {});
        player.set_filter(crate::eq::filter(&cfg));
        player.play(tracks.into_iter().next().expect("empty Wave"), cfg, false);
        let started = Instant::now();
        loop {
            let state = player.snapshot();
            if state.position > 1.0 {
                break;
            }
            if state.error.is_some() || started.elapsed() > Duration::from_secs(60) {
                player.shutdown();
                panic!("Wave did not begin playback: {:?}", state.error);
            }
            thread::sleep(Duration::from_millis(100));
        }
        player.shutdown();
    }

    #[test]
    #[ignore = "uses a local HTTP failure and a public YouTube audio stream"]
    fn live_youtube_recovers_from_rejected_cached_stream() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        let (seen, rejected) = std::sync::mpsc::channel();
        thread::spawn(move || {
            if let Ok((mut connection, _)) = server.accept() {
                let _ = connection.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = BufReader::new(&connection).read_line(&mut String::new());
                let _ = connection.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                let _ = seen.send(());
            }
        });
        let url = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
        ytmusic::remember_test_audio(url, format!("http://{address}/audio"));
        let player = Player::new(0.0, || {});
        player.play(Track { source: Source::YouTube, id: "aqz-KE-bpKQ".into(), url: url.into(),
            title: "Test video".into(), artist: String::new(), art: None, duration: 0.0 },
            Config::default(), false);
        rejected.recv_timeout(Duration::from_secs(10)).unwrap();
        let started = Instant::now();
        loop {
            let state = player.snapshot();
            if state.position > 1.0 {
                assert_eq!(state.mpv_load.as_ref().unwrap().attempt, 1);
                break;
            }
            if state.error.is_some() || started.elapsed() > Duration::from_secs(40) {
                player.shutdown();
                panic!("YouTube did not recover: {:?}", state.error);
            }
            thread::sleep(Duration::from_millis(100));
        }
        player.shutdown();
    }

    /// What a long pause may do to an engine: it has lost the track, or is gone.
    #[test]
    #[ignore = "network and mpv"]
    fn live_resume_after_the_engine_lost_the_track() {
        let player = Player::new(0.0, || {});
        let url = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
        player.play_from(Track { source: Source::YouTube, id: "aqz-KE-bpKQ".into(), url: url.into(),
            title: "Test video".into(), artist: String::new(), art: None, duration: 600.0 }, Config::default(), false, 60.0);
        resumes(&player, "stopped", || player.send(json!(["stop"])));
        resumes(&player, "killed", || {
            let mut mpv = player.mpv.lock().unwrap();
            let child = &mut mpv.as_mut().unwrap().child;
            let _ = child.kill();
            let _ = child.wait();
        });
        resumes(&player, "healthy", || {});
        player.shutdown();
    }

    /// The same with the hidden browser, whose page no longer answers to clicks.
    #[test]
    #[ignore = "plays: network, Firefox and a signed-in profile; HOME should be a copy"]
    fn live_browser_resume_after_the_page_died() {
        let player = Player::new(1.0, || {});
        player.spotify_webkit.store(false, Ordering::Release);
        player.play_from(Track { source: Source::Spotify, id: "3n3Ppam7vgaVa1iaRUc9Lp".into(), url: "spotify:track:3n3Ppam7vgaVa1iaRUc9Lp".into(),
            title: "Mr. Brightside".into(), artist: "The Killers".into(), art: None, duration: 222.0 }, Config::default(), false, 60.0);
        resumes(&player, "healthy", || {});
        resumes(&player, "dead page", || { player.spotify_command(json!({"type": "deaf"})).unwrap(); });
        player.shutdown();
    }

    fn resumes(player: &Player, what: &str, harm: impl Fn()) {
        let moves = |limit: u64| {
            let (since, from) = (Instant::now(), player.snapshot().position);
            let mut told = String::new();
            loop {
                let s = player.snapshot();
                let now = format!("at {:.0}, paused {}, loading {}, ad {}, generation {}", s.position, s.paused, s.loading, s.advert, s.generation);
                if now != told { println!("PROBE   {:.1?} {now}", since.elapsed()); told = now; }
                if !s.loading && !s.paused && s.position > from + 0.4 && s.position < from + 60.0 { return since.elapsed(); }
                assert!(s.error.is_none() && since.elapsed() < Duration::from_secs(limit), "{what}: {:?} at {}, paused {}, loading {}", s.error, s.position, s.paused, s.loading);
                thread::sleep(Duration::from_millis(50));
            }
        };
        moves(60);
        player.toggle();
        thread::sleep(Duration::from_millis(1500));
        harm();
        thread::sleep(Duration::from_millis(1000));
        assert!(player.snapshot().paused);
        let (at, generation) = (player.snapshot().position, player.snapshot().generation);
        player.toggle();
        let took = moves(40);
        thread::sleep(Duration::from_millis(3500));
        assert!((player.snapshot().position - at - took.as_secs_f64()).abs() < 12.0, "{what}: lost its place, {at} -> {}", player.snapshot().position);
        println!("PROBE {what}: plays {took:.2?} after the press, from {at:.1} to {:.1}, loaded anew: {}", player.snapshot().position, player.snapshot().generation != generation);
    }

    #[test]
    fn spotify_pause_while_loading_rejects_late_playback() {
        let player = Player::new(0.0, || {});
        *player.state.lock().unwrap() = State {
            generation: 3, spotify: true, spotify_backend: Some(5), spotify_ready: true,
            spotify_uri: Some("spotify:track:example".into()), position: 12.0,
            loading: true, ..Default::default()
        };
        player.toggle();
        player.spotify_event(5, SpotifyEvent::State {
            generation: 3, position_ms: 0, duration_ms: 200_000, paused: false, track: None,
        });
        let paused = player.snapshot();
        assert!(paused.paused && !paused.loading && paused.spotify_resume);
        assert_eq!(paused.position, 12.0);
        player.toggle();
        assert!(player.snapshot().loading && !player.snapshot().paused);
    }

    #[test]
    fn spotify_recovers_the_active_track_and_rejects_the_old_helper() {
        let player = Player::new(0.0, || {});
        *player.state.lock().unwrap() = State {
            generation: 3, spotify: true, spotify_backend: Some(5),
            spotify_uri: Some("spotify:track:example".into()), position: 72.5,
            ..Default::default()
        };
        player.spotify_event(5, SpotifyEvent::Closed { reason: "WebKit остановился".into() });
        let interrupted = player.snapshot();
        assert_eq!(interrupted.generation, 4);
        assert_eq!(interrupted.position, 72.5);
        assert!(interrupted.loading && interrupted.spotify_resume && interrupted.error.is_none());
        assert!(!interrupted.spotify_ready);

        player.state.lock().unwrap().spotify_backend = Some(6);
        player.spotify_event(5, SpotifyEvent::State {
            generation: 4, position_ms: 0, duration_ms: 100_000, paused: false, track: None,
        });
        assert_eq!(player.snapshot().position, 72.5);
        player.spotify_event(6, SpotifyEvent::State {
            generation: 4, position_ms: 73_000, duration_ms: 100_000, paused: false, track: None,
        });
        let recovered = player.snapshot();
        assert_eq!(recovered.position, 73.0);
        assert!(!recovered.loading && recovered.spotify_retries == 0);
    }

    #[test]
    fn spotify_recovery_obeys_pause_and_does_not_replace_another_source() {
        let mut paused = State {
            spotify: true, spotify_uri: Some("spotify:track:example".into()),
            paused: true, position: 21.0, ..Default::default()
        };
        Player::spotify_interrupted(&mut paused, "WebKit");
        assert!(paused.spotify_resume && paused.paused && !paused.loading);
        let mut other = State { generation: 4, position: 19.0, ..Default::default() };
        Player::spotify_interrupted(&mut other, "WebKit");
        assert!(!other.spotify_resume && !other.loading && other.error.is_none());
        assert_eq!(other.generation, 4);
    }

    #[test]
    fn idle_spotify_failure_keeps_the_paused_track_resumable() {
        let player = Player::new(0.0, || {});
        *player.state.lock().unwrap() = State {
            generation: 3, spotify: true, spotify_backend: Some(5), spotify_ready: true,
            spotify_uri: Some("spotify:track:example".into()), position: 72.5,
            paused: true, ..Default::default()
        };
        player.spotify_event(5, SpotifyEvent::Failed { generation: Some(3), message: "offline".into() });
        let state = player.snapshot();
        assert!(state.error.is_none() && state.paused && state.spotify_resume);
        assert_eq!(state.position, 72.5);
    }

    #[test]
    fn spotify_transport_loss_keeps_the_helper_and_waits_for_ready() {
        let player = Player::new(0.0, || {});
        *player.state.lock().unwrap() = State {
            generation: 3, spotify: true, spotify_backend: Some(5), spotify_ready: true,
            spotify_uri: Some("spotify:track:example".into()), position: 72.5,
            ..Default::default()
        };
        player.spotify_event(5, SpotifyEvent::Disconnected { generation: 3, refresh: false });
        let interrupted = player.snapshot();
        assert_eq!(interrupted.spotify_backend, Some(5));
        assert_eq!(interrupted.position, 72.5);
        assert!(!interrupted.spotify_ready && interrupted.spotify_resume);
        player.spotify_event(4, SpotifyEvent::Ready { device_id: "old".into() });
        assert!(!player.snapshot().spotify_ready);
        player.spotify_event(5, SpotifyEvent::Ready { device_id: "new".into() });
        assert!(player.snapshot().spotify_ready);
    }

    #[test]
    #[ignore = "uses the signed-in Spotify account and the built app; set MONO_TEST_BINARY"]
    fn live_spotify_restarts_the_helper_after_disconnect() {
        assert!(std::env::var_os("MONO_TEST_BINARY").is_some());
        let player = Player::new(0.0, || {});
        let wait_ready = |old| {
            let deadline = Instant::now() + Duration::from_secs(60);
            while Instant::now() < deadline {
                let state = player.snapshot();
                if state.spotify_ready && state.spotify_backend != old {
                    return state.spotify_backend;
                }
                thread::sleep(Duration::from_millis(100));
            }
            None
        };
        player.warm_spotify();
        let first = wait_ready(None);
        if first.is_some() {
            if let Some(playback) = player.spotify.lock().unwrap().as_ref() {
                playback.stop();
            }
        }
        let replacement = first.and_then(|id| wait_ready(Some(id)));
        player.shutdown();
        assert!(first.is_some() && replacement.is_some() && replacement != first);
    }

    #[test]
    #[ignore = "uses the signed-in Spotify account and the built app; set MONO_TEST_BINARY"]
    fn live_spotify_renews_idle_device_without_gap() {
        assert!(std::env::var_os("MONO_TEST_BINARY").is_some());
        let player = Player::new(0.0, || {});
        player.warm_spotify();
        let deadline = Instant::now() + Duration::from_secs(60);
        let first = loop {
            let state = player.snapshot();
            if state.spotify_ready {
                break Some((state.spotify_backend.unwrap(), state.spotify_device_id.unwrap()));
            }
            if Instant::now() >= deadline {
                break None;
            }
            thread::sleep(Duration::from_millis(100));
        };
        let mut stayed_ready = true;
        let mut replacement = None;
        if let Some((old, _)) = &first {
            player.state.lock().unwrap().spotify_idle_since = Some(Instant::now() - SPOTIFY_IDLE_RENEWAL);
            let deadline = Instant::now() + Duration::from_secs(60);
            while Instant::now() < deadline {
                let state = player.snapshot();
                stayed_ready &= state.spotify_ready;
                if state.spotify_ready && state.spotify_backend != Some(*old) {
                    replacement = state.spotify_device_id;
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        player.shutdown();
        assert!(stayed_ready, "the current device was disconnected before the standby was ready");
        let (_, first_device) = first.expect("the first device became ready");
        assert!(replacement.as_deref() != Some(first_device.as_str()), "replacement has the same device identity");
        assert!(replacement.is_some(), "the standby device became ready");
    }

    #[test]
    fn spotify_only_finishes_the_current_request() {
        let player = Player::new(0.0, || {});
        *player.state.lock().unwrap() = State {
            generation: 2,
            spotify: true,
            spotify_backend: Some(5),
            loading: true,
            duration: 180.0,
            ..Default::default()
        };
        player.spotify_event(5, SpotifyEvent::Ended { generation: 1 });
        player.spotify_event(4, SpotifyEvent::Ended { generation: 2 });
        assert!(!player.take_ended());
        player.spotify_event(5, SpotifyEvent::State {
            generation: 2, position_ms: 500, duration_ms: 180000, paused: false, track: None,
        });
        let state = player.snapshot();
        assert_eq!(state.position, 0.5);
        assert!(!state.loading && !state.paused);
        player.spotify_event(5, SpotifyEvent::Ended { generation: 2 });
        assert!(player.take_ended());
        assert!(!player.take_ended());
    }

    #[test]
    fn spotify_connect_track_can_take_over_a_warmed_backend() {
        let player = Player::new(0.0, || {});
        player.state.lock().unwrap().spotify_backend = Some(5);
        let uri = "spotify:track:4cOdK2wGLETKBW3PvgPWqT";
        player.spotify_event(5, SpotifyEvent::State {
            generation: 0,
            position_ms: 1700,
            duration_ms: 213000,
            paused: false,
            track: Some(Track {
                source: Source::Spotify,
                id: "4cOdK2wGLETKBW3PvgPWqT".into(),
                url: uri.into(),
                title: "Test track".into(),
                artist: "Test artist".into(),
                duration: 213.0,
                art: None,
            }),
        });
        assert_eq!(player.take_spotify_track().unwrap().url, uri);
        assert!(player.take_spotify_track().is_none());
        assert_eq!(player.snapshot().position, 1.7);
        assert!(player.snapshot().spotify);
    }

    #[test]
    #[ignore = "requires an authorized Spotify SDK account and MONO_TEST_BINARY set to the built mono binary"]
    fn spotify_web_playback() {
        // With MONO_TEST_BROWSER the hidden browser plays instead of the SDK.
        let browser = std::env::var_os("MONO_TEST_BROWSER").is_some();
        assert!(browser || std::env::var_os("MONO_TEST_BINARY").is_some());
        let track = Track {
            source: Source::Spotify,
            id: "4cOdK2wGLETKBW3PvgPWqT".into(),
            title: "Never Gonna Give You Up".into(),
            artist: "Rick Astley".into(),
            duration: 213.0,
            art: None,
            url: "spotify:track:4cOdK2wGLETKBW3PvgPWqT".into(),
        };
        let player = Player::new(0.0, || {});
        player.set_spotify_webkit(!browser);
        let wait_for = |expected: &str, check: &dyn Fn(&State) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(45);
            loop {
                let state = player.snapshot();
                if let Some(error) = &state.error {
                    panic!("{expected}: {error}");
                }
                if check(&state) {
                    return state;
                }
                assert!(Instant::now() < deadline, "Spotify: {expected}");
                thread::sleep(Duration::from_millis(100));
            }
        };
        player.play(track.clone(), Config::default(), false);
        wait_for("first playback", &|s| !s.loading && !s.paused && s.position > 1.0);
        player.toggle();
        thread::sleep(Duration::from_millis(900));
        let paused = wait_for("pause", &|s| s.paused && !s.loading);
        thread::sleep(Duration::from_millis(900));
        let still_paused = player.snapshot();
        assert!(still_paused.paused && (still_paused.position - paused.position).abs() < 0.5);
        player.seek(paused.duration - 1.5);
        player.toggle();
        wait_for("seek, resume and end of track", &|s| s.ended && s.spotify_finished);
        player.play(track, Config::default(), false);
        wait_for("replay", &|s| !s.loading && !s.paused && (0.5..8.0).contains(&s.position));
        assert!(player.mpv.lock().unwrap().is_none());
        player.shutdown();
    }

    /// Where the wait goes, for the recently played tracks.
    #[test]
    #[ignore = "network and mpv"]
    fn live_timing() {
        let cfg: Config = crate::store::load_json("config.json");
        let recent = crate::store::load_tracks("recent.json");
        let player = Player::new(0.0, || {});
        for source in [Source::Yandex, Source::SoundCloud, Source::YouTube] {
            for track in recent.iter().filter(|t| t.source == source).take(3) {
                let t = Instant::now();
                let url = match source {
                    Source::Yandex => yandex::stream(&track.id, &cfg.yandex_token),
                    Source::SoundCloud => soundcloud::stream(&track.url, &cfg.soundcloud_token),
                    _ => ytmusic::stream(&track.url),
                };
                let resolved = t.elapsed();
                let kind = match &url {
                    Ok(u) if u.contains(".m3u8") => "hls".into(),
                    Ok(_) => "file".into(),
                    Err(e) => format!("fallback ({e})"),
                };
                let t = Instant::now();
                player.play(track.clone(), cfg.clone(), false);
                while player.snapshot().position < 0.2 && t.elapsed() < Duration::from_secs(40) {
                    thread::sleep(Duration::from_millis(20));
                }
                println!("PROBE {source:?} {kind}: address {resolved:.2?}, click to sound {:.2?}", t.elapsed());
                player.send(json!(["stop"]));
            }
        }
        player.shutdown();
    }

    /// Plays real tracks (muted) through mpv.
    #[test]
    #[ignore = "network and mpv"]
    fn live_playback() {
        for source in [Source::SoundCloud, Source::YouTube] {
            let cfg = Config::default();
            let found = sources::search(source, "kevin macleod", &cfg).unwrap();
            let track = found.into_iter().find(|t| t.duration > 60.0).unwrap();
            let player = Player::new(0.0, || {});
            player.play(track.clone(), cfg, false);
            let started = Instant::now();
            while player.snapshot().position < 3.0 {
                let s = player.snapshot();
                assert!(s.error.is_none(), "{source:?}: {:?}", s.error);
                assert!(started.elapsed() < Duration::from_secs(40), "{source:?}: no audio");
                thread::sleep(Duration::from_millis(200));
            }
            player.shutdown();
        }
    }
}

