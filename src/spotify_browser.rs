//! Play through the actual Spotify web player in a dedicated, local Firefox profile.
use crate::{model::{Source, Track, Collection}, spotify_playback::{Event, HelperMessage, Playback}};
use serde_json::{Value, json};
use std::{
    fs, net::TcpStream, path::PathBuf, process::{Child, Stdio},
    sync::{Mutex, MutexGuard, atomic::{AtomicBool, Ordering}, mpsc}, thread, time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};

const HOME: &str = "https://open.spotify.com/";
static SIGNING_IN: AtomicBool = AtomicBool::new(false);
type SearchReply = mpsc::Sender<Result<Value, String>>;
static LIBRARY: Mutex<Option<Value>> = Mutex::new(None);
type PageQueue = mpsc::Sender<(String, SearchReply)>;
static SEARCH: Mutex<Option<PageQueue>> = Mutex::new(None);
static LIKES: Mutex<Option<PageQueue>> = Mutex::new(None);
/// The list the user is looking at. It does not wait for the background ones.
static OPENED: Mutex<Option<PageQueue>> = Mutex::new(None);
static DISCOGRAPHY: Mutex<Option<PageQueue>> = Mutex::new(None);
static PROFILE_LOCK: Mutex<()> = Mutex::new(());

fn profile() -> PathBuf { crate::store::dir().join("spotify-firefox") }
fn marker() -> PathBuf { profile().join("signed-in") }
#[cfg(windows)]
fn executable() -> Option<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].into_iter()
        .filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join(r"Mozilla Firefox\firefox.exe"))
        .find(|path| path.is_file())
}
#[cfg(not(windows))]
fn executable() -> Option<PathBuf> {
    ["/Applications/Firefox.app/Contents/MacOS/firefox", "/Applications/Firefox Developer Edition.app/Contents/MacOS/firefox"]
        .into_iter().map(PathBuf::from).find(|path| path.is_file())
}
pub fn available() -> bool { executable().is_some() }
pub fn configured() -> bool { available() && marker().is_file() && !signing_in() }
pub fn signing_in() -> bool { SIGNING_IN.load(Ordering::Acquire) }

struct Browser {
    child: Child,
    socket: Option<WebSocket<TcpStream>>,
    sequence: u64,
    player: String,
    catalog: String,
    likes: String,
    opened: String,
    discography: String,
    _profile_lock: MutexGuard<'static, ()>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        if let Some(socket) = self.socket.as_mut() {
            let _ = socket.send(Message::Text(json!({"id": 0, "method":"browser.close","params":{}}).to_string().into()));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if !matches!(self.child.try_wait(), Ok(None)) { return; }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Browser {
    fn launch(hidden: bool) -> Result<Self, String> {
        let profile_lock = PROFILE_LOCK.lock().unwrap();
        let binary = executable().ok_or("Spotify: установите Firefox")?;
        let dir = profile();
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        crate::sys::private_folder(&dir).map_err(|e| e.to_string())?;
        // A browser left behind by a crash would keep the profile to itself.
        crate::sys::end_orphans(&[" --profile ", &dir.display().to_string()]);
        let file = dir.join("WebDriverBiDiServer.json");
        let _ = fs::remove_file(&file);
        let mut prefs = String::from(concat!(
            "user_pref(\"media.eme.enabled\", true);\n",
            "user_pref(\"media.gmp-widevinecdm.enabled\", true);\n",
            "user_pref(\"media.autoplay.default\", 0);\n",
            "user_pref(\"browser.shell.checkDefaultBrowser\", false);\n",
            "user_pref(\"browser.sessionstore.resume_from_crash\", false);\n",
            "user_pref(\"browser.startup.page\", 0);\n",
            // Pages are never in sight here, so none may be slowed down or put away.
            "user_pref(\"media.block-autoplay-until-in-foreground\", false);\n",
            "user_pref(\"dom.min_background_timeout_value\", 50);\n",
            "user_pref(\"dom.timeout.enable_budget_timer_throttling\", false);\n",
            "user_pref(\"browser.tabs.unloadOnLowMemory\", false);\n",
            "user_pref(\"browser.aboutwelcome.enabled\", false);\n",
            "user_pref(\"datareporting.policy.dataSubmissionEnabled\", false);\n",
            "user_pref(\"app.update.auto\", false);\n",
        ));
        if let Some(proxy) = crate::network::socks_proxy() {
            let port = proxy.rsplit_once(':').unwrap().1;
            prefs.push_str(&format!(concat!(
                "user_pref(\"network.proxy.type\", 1);\n",
                "user_pref(\"network.proxy.socks\", \"127.0.0.1\");\n",
                "user_pref(\"network.proxy.socks_port\", {});\n",
                "user_pref(\"network.proxy.socks_remote_dns\", true);\n",
                "user_pref(\"network.proxy.no_proxies_on\", \"localhost, 127.0.0.1, ::1\");\n",
                "user_pref(\"network.http.http3.enable\", false);\n",
            ), port));
        } else {
            prefs.push_str("user_pref(\"network.proxy.type\", 5);\n");
        }
        fs::write(dir.join("user.js"), prefs).map_err(|e| e.to_string())?;
        let mut command = crate::sys::command(binary);
        if hidden { command.arg("--headless"); }
        command.args(["--no-remote", "--profile"]).arg(&dir)
            .args(["--remote-debugging-port", "0", "about:blank"])
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let child = command.spawn().map_err(|e| format!("Spotify Firefox: {e}"))?;
        let mut browser = Self {
            child, socket: None, sequence: 0, player: String::new(), catalog: String::new(), likes: String::new(), opened: String::new(), discography: String::new(),
            _profile_lock: profile_lock,
        };
        let start = Instant::now();
        loop {
            if browser.child.try_wait().map_err(|e| e.to_string())?.is_some() {
                return Err("Spotify: Firefox закрылся. Повторите подключение".into());
            }
            if let Some(port) = fs::read(&file).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|value| value["ws_port"].as_u64()).and_then(|p| u16::try_from(p).ok()) {
                let address = format!("127.0.0.1:{port}");
                if let Ok(stream) = TcpStream::connect(&address) {
                    stream.set_read_timeout(Some(Duration::from_secs(8))).map_err(|e| e.to_string())?;
                    stream.set_write_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
                    if let Ok((socket, _)) = tungstenite::client(format!("ws://{address}/session"), stream) {
                        browser.socket = Some(socket);
                        break;
                    }
                }
            }
            if start.elapsed() > Duration::from_secs(30) { return Err("Spotify: Firefox не запустился".into()); }
            thread::sleep(Duration::from_millis(100));
        }
        browser.call("session.new", json!({"capabilities":{"alwaysMatch":{}}}))?;
        let tree = browser.call("browsingContext.getTree", json!({"maxDepth":0}))?;
        browser.player = tree["contexts"][0]["context"].as_str().ok_or("Spotify: нет вкладки Firefox")?.into();
        if hidden {
            browser.call("script.addPreloadScript", json!({"functionDeclaration":include_str!("spotify_browser_ads.js").trim(),"contexts":[browser.player]}))?;
        }
        browser.navigate(HOME)?;
        if hidden {
            browser.catalog = browser.list_tab()?;
            browser.call("browsingContext.navigate", json!({"context":browser.catalog,"url":HOME,"wait":"none"}))?;
        }
        Ok(browser)
    }

    /// A tab for reading long lists. Spotify draws only the rows in sight, so the
    /// page is made very tall: forty rows at a time instead of ten. It is a window
    /// of its own because Firefox hardly redraws the tabs behind another one.
    fn list_tab(&mut self) -> Result<String, String> {
        let tab = self.call("browsingContext.create", json!({"type":"window","background":true}))?;
        let context = tab["context"].as_str().ok_or("Spotify: вкладка лайков недоступна")?.to_owned();
        let _ = self.call("browsingContext.setViewport", json!({"context":context,"viewport":{"width":1280,"height":2500}}));
        Ok(context)
    }

    fn show(&mut self, context: &str, path: &str) -> Result<(), String> {
        let url = format!("{}{path}", HOME.trim_end_matches('/'));
        self.call("browsingContext.navigate", json!({"context":context,"url":url,"wait":"none"}))?;
        Ok(())
    }

    fn navigate(&mut self, url: &str) -> Result<(), String> {
        self.call("browsingContext.navigate", json!({"context":self.player,"url":url,"wait":"none"}))?;
        Ok(())
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.sequence += 1;
        let id = self.sequence;
        let socket = self.socket.as_mut().ok_or("Spotify: браузер отключён")?;
        socket.send(Message::Text(json!({"id": id, "method":method, "params":params}).to_string().into())).map_err(|e| e.to_string())?;
        loop {
            let msg = socket.read().map_err(|e| e.to_string())?;
            if let Message::Text(msg) = msg {
                let Ok(value) = serde_json::from_str::<Value>(&msg) else { continue };
                if value["id"].as_u64() == Some(id) {
                    if value.get("error").is_some() { return Err("Spotify: команда браузера отклонена".into()); }
                    return Ok(value["result"].clone());
                }
            }
        }
    }

    fn evaluate_in(&mut self, expression: &str, context: &str) -> Result<Value, String> {
        let value = self.call("script.evaluate", json!({
            "expression":format!("JSON.stringify(({expression}))"),
            "target":{"context":context}, "awaitPromise":false, "userActivation":true
        }))?;
        if value["type"] != "success" { return Err("Spotify: страница обновляется".into()); }
        let data = value["result"]["value"].as_str().unwrap_or("null");
        serde_json::from_str(data).map_err(|e| e.to_string())
    }

    fn evaluate(&mut self, expression: &str) -> Result<Value, String> {
        self.evaluate_in(expression, &self.player.clone())
    }

    fn state(&mut self) -> Result<Value, String> {
        self.evaluate(include_str!("spotify_browser_state.js"))
    }
    fn action(&mut self, action: &str, value: Value) -> Result<bool, String> {
        let expression = format!("({})({}, {})", include_str!("spotify_browser_controls.js"), json!(action), value);
        Ok(self.evaluate(&expression)?.as_bool().unwrap_or(false))
    }
}

/// Keep the authorization tab and the playback tab in the same private profile.
pub struct Authorization {
    browser: Browser,
}

impl Drop for Authorization {
    fn drop(&mut self) {
        SIGNING_IN.store(false, Ordering::Release);
    }
}

pub fn begin_authorization(url: Option<&str>) -> Result<Authorization, String> {
    if SIGNING_IN.swap(true, Ordering::AcqRel) {
        return Err("Spotify: вход уже выполняется".into());
    }
    let result = (|| {
        let mut browser = Browser::launch(false)?;
        if let Some(url) = url {
            browser.navigate(url)?;
        }
        Ok(Authorization { browser })
    })();
    if result.is_err() { SIGNING_IN.store(false, Ordering::Release); }
    result
}

impl Authorization {
    pub fn finish(mut self, direct: bool) -> Result<(), String> {
        if !direct {
            self.browser.navigate(HOME)?;
        }
        let deadline = Instant::now() + Duration::from_secs(if direct { 300 } else { 30 });
        let mut clicked_login = false;
        while Instant::now() < deadline {
            if let Ok(state) = self.browser.state() {
                if state["signed_in"] == true {
                    return fs::write(marker(), "").map_err(|e| e.to_string());
                }
                // The OAuth login and the web player use the same Spotify session.
                // Some web-player versions ask to activate that session once.
                if !clicked_login {
                    clicked_login = self.browser.evaluate(
                        "(() => { if (location.hostname !== 'open.spotify.com') return false; const b = document.querySelector('[data-testid=login-button]'); if (!b) return false; b.click(); return true; })()"
                    ).ok().and_then(|v| v.as_bool()).unwrap_or(false);
                }
            }
            if self.browser.child.try_wait().map_err(|e| e.to_string())?.is_some() { break; }
            thread::sleep(Duration::from_millis(300));
        }
        Err("Spotify: сессия веб-плеера не восстановилась".into())
    }
}

pub fn sign_in() -> Result<(), String> {
    begin_authorization(None)?.finish(true)
}

fn page(path: String) -> Result<Value, String> {
    let queue = if path == "/collection/tracks" || path.starts_with("/playlist/") || path.starts_with("/album/") {
        &LIKES
    } else {
        &SEARCH
    };
    page_from(queue, path, |_| {})
}

fn page_from(queue: &Mutex<Option<PageQueue>>, path: String, progress: impl Fn(Vec<Track>)) -> Result<Value, String> {
    let (reply, result) = mpsc::channel();
    let deadline = Instant::now() + Duration::from_secs(45);
    let sender = loop {
        if let Some(sender) = queue.lock().unwrap().clone() { break sender; }
        if Instant::now() > deadline || !configured() { return Err("Spotify: веб-плеер недоступен".into()); }
        thread::sleep(Duration::from_millis(100));
    };
    sender.send((path, reply)).map_err(|_| "Spotify: веб-плеер отключён")?;
    loop {
        let data = result.recv_timeout(Duration::from_secs(120)).map_err(|_| "Spotify: веб-плеер не ответил".to_owned())??;
        if data["complete"] == true { return Ok(data); }
        if data["tracks"].is_array() { progress(tracks_from(&data["tracks"])); }
    }
}

fn search_path(query: &str, kind: &str) -> String {
    let query = url::form_urlencoded::byte_serialize(query.as_bytes()).collect::<String>().replace('+', "%20");
    format!("/search/{query}/{kind}")
}

fn tracks_from(rows: &Value) -> Vec<Track> {
    rows.as_array().into_iter().flatten().filter_map(|row| {
        let id = row["id"].as_str()?;
        Some(Track {
            source: Source::Spotify,
            id: id.into(),
            url: format!("spotify:track:{id}"),
            title: row["title"].as_str()?.into(),
            artist: row["artist"].as_str().unwrap_or_default().into(),
            art: row["art"].as_str().map(str::to_owned),
            duration: row["duration"].as_f64().unwrap_or_default(),
        })
    }).collect()
}

fn collections_from(rows: &Value) -> Vec<Collection> {
    let mut ids = std::collections::HashSet::new();
    rows.as_array().into_iter().flatten().filter_map(|item| {
        let id = item["id"].as_str()?;
        if !ids.insert(id) { return None; }
        let mut collection = Collection::new(Source::Spotify, id, item["title"].as_str()?);
        collection.art = item["art"].as_str().map(str::to_owned);
        Some(collection)
    }).collect()
}

pub fn search(query: &str) -> Result<Vec<Track>, String> {
    Ok(tracks_from(&page(search_path(query, "tracks"))?["tracks"]))
}

pub fn search_collections(query: &str, artists: bool) -> Result<Vec<Collection>, String> {
    let kind = if artists { "artist" } else { "album" };
    let data = page(search_path(query, &format!("{kind}s")))?;
    let prefix = format!("spotify:{kind}:");
    let mut found = collections_from(&data["cards"]);
    // Some artist result pages show no cards. Track rows also link to the artists.
    if artists && !found.iter().any(|c| c.id.starts_with(&prefix)) {
        found = collections_from(&page(search_path(query, "tracks"))?["cards"]);
    }
    Ok(found.into_iter().filter(|c| c.id.starts_with(&prefix)).take(10).collect())
}

pub fn library() -> Result<Vec<Collection>, String> {
    let deadline = Instant::now() + Duration::from_secs(55);
    loop {
        if let Some(rows) = LIBRARY.lock().unwrap().as_ref() {
            let mut list = vec![Collection::new(Source::Spotify, "likes", "Любимые треки")];
            list.extend(collections_from(rows));
            return Ok(list);
        }
        if Instant::now() > deadline || !configured() { return Err("Spotify: медиатека не загрузилась".into()); }
        thread::sleep(Duration::from_millis(150));
    }
}

pub fn artist(name: &str) -> Result<crate::artist::Side, String> {
    let mut artists = search_collections(name, true)?;
    if !artists.iter().any(|c| crate::artist::same(&c.title, name)) {
        // The page may have been caught between two searches.
        artists = search_collections(name, true)?;
    }
    // Spotify may write a name in another alphabet; any other first find is somebody else.
    let artist = artists.iter().find(|c| crate::artist::same(&c.title, name))
        .or_else(|| artists.first().filter(|c| c.title.is_ascii() != name.is_ascii()))
        .ok_or("Spotify: артист не найден")?;
    let page = page(list_path(&artist.id)?)?;
    let mut tracks = tracks_from(&page["tracks"]);
    tracks.truncate(10);
    Ok(crate::artist::Side {
        name: artist.title.clone(), art: artist.art.clone(), fallback_art: None,
        banner: page["banner"].as_str().map(str::to_owned),
        stat: page["listeners"].as_str().and_then(crate::artist::count).map(|n| (n, crate::artist::MONTHLY)),
        tracks, key: artist.id.clone(),
    })
}

/// Albums and singles with their tracks, newest first.
pub fn catalog(id: &str) -> Result<crate::artist::Catalog, String> {
    use crate::artist::{Catalog, Item, Record, Release};
    let page = page_from(&DISCOGRAPHY, format!("{}/discography/all", list_path(id)?), |_| {})?;
    let mut records = Vec::new();
    let (mut singles, mut others) = (Vec::new(), Vec::new());
    for row in page["releases"].as_array().into_iter().flatten() {
        let (Some(id), Some(title)) = (row["id"].as_str(), row["title"].as_str()) else { continue };
        let release = Release { date: row["date"].as_str().unwrap_or_default().into(), ..Default::default() };
        let tracks = tracks_from(&row["tracks"]);
        let mut collection = Collection::new(Source::Spotify, id, title);
        collection.art = row["art"].as_str().map(str::to_owned);
        let size = (row["size"].as_u64().unwrap_or(0) as usize).max(tracks.len());
        records.push(Record { collection, release: release.clone(), songs: tracks.iter().map(|t| t.id.clone()).collect(), size });
        // Singles first: they are what the list of tracks shows.
        let list = if size <= 1 { &mut singles } else { &mut others };
        list.extend(tracks.into_iter().map(|track| Item { track, release: release.clone() }));
    }
    singles.append(&mut others);
    Ok(Catalog { tracks: singles, albums: records })
}

pub fn liked(progress: impl Fn(Vec<Track>)) -> Result<Vec<Track>, String> {
    let rows = page_from(&LIKES, "/collection/tracks".into(), progress)?;
    Ok(tracks_from(&rows["tracks"]))
}

pub fn tracks(id: &str) -> Result<Vec<Track>, String> {
    Ok(tracks_from(&page(list_path(id)?)?["tracks"]))
}

/// The list the user has just opened: at once, and with the first rows on the way.
pub fn open(id: &str, progress: impl Fn(Vec<Track>)) -> Result<Vec<Track>, String> {
    Ok(tracks_from(&page_from(&OPENED, list_path(id)?, progress)?["tracks"]))
}

fn list_path(id: &str) -> Result<String, String> {
    Ok(if id == "likes" { "/collection/tracks".to_owned() } else {
        let (kind, id) = id.strip_prefix("spotify:").and_then(|v| v.split_once(':')).ok_or("Spotify: неверная ссылка")?;
        if !matches!(kind, "album" | "playlist" | "artist") || !id.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err("Spotify: неверная ссылка".into());
        }
        format!("/{kind}/{id}")
    })
}

/// A sign-out invalidates the shared local browser session as well as OAuth.
pub fn sign_out() {
    let _guard = PROFILE_LOCK.lock().unwrap();
    let _ = fs::remove_dir_all(profile());
}

pub fn spawn(emit: impl Fn(u64, Event) + Send + 'static) -> Result<Playback, String> {
    let (commands, pending) = mpsc::channel();
    let (control, stop) = mpsc::channel();
    let id = Playback::next_id();
    let (finished, done) = mpsc::channel();
    thread::spawn(move || {
        let result = Browser::launch(true).and_then(|browser| run(browser, pending, stop, |event| emit(id, event)));
        *SEARCH.lock().unwrap() = None;
        *LIKES.lock().unwrap() = None;
        *OPENED.lock().unwrap() = None;
        *DISCOGRAPHY.lock().unwrap() = None;
        *LIBRARY.lock().unwrap() = None;
        let _ = finished.send(());
        emit(id, Event::Closed { reason: result.err().unwrap_or_else(|| "Веб-плеер закрыт".into()) });
    });
    Ok(Playback { id, commands, control, retiring: false, finished: Some(done) })
}

/// A track on its way from the request to the sound.
struct Load {
    id: String,
    position: u64,
    opened: Option<Instant>,
    clicked: Option<Instant>,
    sought: Option<Instant>,
    /// Since when it has been this track that plays.
    arrived: Option<Instant>,
    /// The page was loaded afresh for it, which helps when it has got stuck.
    reloaded: bool,
    /// Advertisements do not count: they push this forward.
    since: Instant,
}

/// Spotify is stopped this long before the end, or its own next track is heard.
const TAIL: u32 = 600;

fn run(mut browser: Browser, pending: mpsc::Receiver<Value>, stop: mpsc::Receiver<HelperMessage>, emit: impl Fn(Event)) -> Result<(), String> {
    let start = Instant::now();
    let mut generation = 0;
    let mut ready = false;
    let mut volume = 0.7;
    let mut load: Option<Load> = None;
    let mut selected = false;
    let mut shown: Option<Track> = None;
    let mut ad = false;
    let mut remaining = u32::MAX;
    let mut failing: Option<Instant> = None;
    let mut signed_out: Option<Instant> = None;
    let mut kicked: Option<Instant> = None;
    let mut kicks = 0;
    // A page loaded afresh may come up at full volume.
    let mut volume_due = false;
    // Where to, since when, and when last asked: just after a start the page ignores it.
    let mut seeking: Option<(u64, Instant, Instant)> = None;
    // Where a track was started, since when, and corrections made: a jump during the
    // start is shown at first, and a moment later the track is back at its beginning.
    let mut placed: Option<(u64, Instant, u8)> = None;
    let (search, searches) = mpsc::channel();
    let (like, likes) = mpsc::channel();
    let (open, opens) = mpsc::channel::<(String, SearchReply)>();
    let mut opening = None;
    let (disc, discs) = mpsc::channel::<(String, SearchReply)>();
    let mut browsing = None;
    let mut searching = None;
    let mut collecting = None;
    let mut library_checked = Instant::now() - Duration::from_secs(5);
    let mut scanning_library = true;
    let mut next_command = None;
    // The pause or resume Spotify has yet to follow: which, since when, last asked.
    let mut wanted: Option<(bool, Instant, Instant)> = None;
    loop {
        let silence = match stop.try_recv() {
            Ok(HelperMessage::Silence(ack)) => Some(ack),
            Ok(_) | Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            Err(mpsc::TryRecvError::Empty) => None,
        };
        for command in next_command.take().into_iter().chain(pending.try_iter()) {
            generation = command["generation"].as_u64().unwrap_or(generation);
            match command["type"].as_str() {
                Some("warm" | "volume") => {
                    volume = command["volume"].as_f64().unwrap_or(0.7);
                    if ready { let _ = browser.action("volume", json!(volume)); }
                }
                #[cfg(test)]
                Some("deaf") => {
                    browser.evaluate("(addEventListener('click', e => { e.stopImmediatePropagation(); e.preventDefault(); }, true), true)").unwrap();
                }
                Some("select" | "stop") => {
                    load = None;
                    seeking = None;
                    placed = None;
                    wanted = None;
                    selected = false;
                    if ready { let _ = browser.action("pause", json!(true)); }
                }
                Some("load") if ready => {
                    let uri = command["uri"].as_str().unwrap_or_default();
                    let Some(track) = uri.strip_prefix("spotify:track:").filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric())) else { continue };
                    let paused = command["paused"].as_bool().unwrap_or(false);
                    if paused {
                        load = None;
                        selected = false;
                        let _ = browser.action("pause", json!(true));
                        continue;
                    }
                    wanted = None;
                    selected = true;
                    shown = None;
                    seeking = None;
                    placed = None;
                    kicks = 0;
                    load = Some(Load { id: track.into(), position: command["position_ms"].as_u64().unwrap_or(0),
                        opened: None, clicked: None, sought: None, arrived: None, reloaded: false, since: Instant::now() });
                }
                Some("pause") if ready => {
                    let paused = command["paused"].as_bool().unwrap_or(true);
                    if paused && load.take().is_some() { selected = false; }
                    if load.is_none() {
                        let _ = browser.action("pause", json!(paused));
                        wanted = Some((paused, Instant::now(), Instant::now()));
                    }
                }
                Some("seek") if ready && !ad => {
                    let ms = command["position_ms"].as_u64().unwrap_or(0);
                    if let Some(load) = load.as_mut() { load.position = ms; }
                    else {
                        let _ = browser.action("seek", json!(ms));
                        seeking = Some((ms, Instant::now(), Instant::now()));
                        placed = Some((ms, Instant::now(), 0));
                    }
                }
                _ => {}
            }
        }
        if let Some(ack) = silence {
            if !selected && ready {
                browser.action("pause", json!(true))?;
                for _ in 0..5 {
                    if browser.state()?["playing"] == false { break; }
                    thread::sleep(Duration::from_millis(90));
                }
                if browser.state()?["playing"] == true {
                    browser.navigate(HOME)?;
                }
            }
            let _ = ack.send(());
        }
        let state = match browser.state() {
            Ok(state) => {
                failing = None;
                state
            }
            // A page that is busy or being redrawn answers a little later.
            Err(_) if ready && failing.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(12)
                && matches!(browser.child.try_wait(), Ok(None)) => {
                next_command = pending.recv_timeout(Duration::from_millis(250)).ok();
                continue;
            }
            Err(_) if !ready && start.elapsed() < Duration::from_secs(20) => {
                thread::sleep(Duration::from_millis(350)); continue;
            }
            Err(error) => return Err(format!("Spotify Firefox: {error}")),
        };
        if !ready {
            if state["signed_in"] == true && state["ready"] == true {
                ready = true;
                *SEARCH.lock().unwrap() = Some(search.clone());
                *LIKES.lock().unwrap() = Some(like.clone());
                *OPENED.lock().unwrap() = Some(open.clone());
                *DISCOGRAPHY.lock().unwrap() = Some(disc.clone());
                let _ = browser.action("volume", json!(volume));
                emit(Event::Ready { device_id: "spotify-browser".into() });
            } else if start.elapsed() > Duration::from_secs(45) {
                // A slow Firefox startup or a network error is not a logout.
                if state["guest"] == true {
                    let _ = fs::remove_file(marker());
                    return Err("Spotify: восстановите вход в веб-плеер через настройки".into());
                }
                return Err("Spotify: веб-плеер не загрузился".into());
            }
        }
        if ready && state["guest"] == true {
            if signed_out.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(6) {
                let _ = fs::remove_file(marker());
                return Err("Spotify: восстановите вход в веб-плеер через настройки".into());
            }
        } else {
            signed_out = None;
        }
        if ready && load.is_none() && (scanning_library || library_checked.elapsed() >= Duration::from_secs(30)) {
            let data = browser.evaluate(include_str!("spotify_browser_library.js")).unwrap_or_default();
            if data["items"].is_array() {
                scanning_library = data["scanning"] == true;
                if !scanning_library {
                    *LIBRARY.lock().unwrap() = Some(data["items"].clone());
                }
            }
            library_checked = Instant::now();
        }
        if ready && load.is_none() {
            if collecting.is_none() && let Ok(request) = likes.try_recv() {
                browser.likes = browser.list_tab()?;
                browser.show(&browser.likes.clone(), &request.0)?;
                collecting = Some((request.0, request.1, Instant::now()));
            }
            // Only the newest list is still on the screen.
            if let Some((path, reply)) = opens.try_iter().last() {
                if browser.opened.is_empty() { browser.opened = browser.list_tab()?; }
                browser.show(&browser.opened.clone(), &path)?;
                opening = Some((path, reply, Instant::now()));
            }
            if let Some((path, reply)) = discs.try_iter().last() {
                if browser.discography.is_empty() { browser.discography = browser.list_tab()?; }
                browser.show(&browser.discography.clone(), &path)?;
                browsing = Some((path, reply, Instant::now()));
            }
            if searching.is_none() && let Ok((path, reply)) = searches.try_recv() {
                let action = format!("({})('search', {})", include_str!("spotify_browser_controls.js"), json!(path));
                if !browser.evaluate_in(&action, &browser.catalog.clone()).is_ok_and(|v| v == true) {
                    let url = format!("{}{}", HOME.trim_end_matches('/'), path);
                    let _ = browser.call("browsingContext.navigate", json!({"context":browser.catalog,"url":url,"wait":"none"}));
                }
                searching = Some((path, reply, Instant::now()));
            }
            if collecting.is_some() {
                let tab = browser.likes.clone();
                read_page(&mut browser, &mut collecting, &tab);
                if collecting.is_none() {
                    let _ = browser.call("browsingContext.close", json!({"context":browser.likes}));
                    browser.likes.clear();
                }
            }
            let tab = browser.opened.clone();
            read_page(&mut browser, &mut opening, &tab);
            if browsing.is_some() {
                let tab = browser.discography.clone();
                read_page(&mut browser, &mut browsing, &tab);
                if browsing.is_none() {
                    let _ = browser.call("browsingContext.close", json!({"context":tab}));
                    browser.discography.clear();
                }
            }
            let tab = browser.catalog.clone();
            read_page(&mut browser, &mut searching, &tab);
        }
        if volume_due && state["ready"] == true && browser.action("volume", json!(volume)).unwrap_or(false) {
            volume_due = false;
        }
        let advert = state["ad"] == true;
        if advert != ad {
            ad = advert;
            emit(Event::Ad { generation, active: ad && selected });
        }
        let playing = state["playing"] == true;
        let position_ms = state["position"].as_u64().unwrap_or(0) as u32;
        let duration_ms = state["duration"].as_u64().unwrap_or(0) as u32;
        remaining = if selected && load.is_none() && playing { duration_ms.saturating_sub(position_ms) } else { u32::MAX };
        // An advertisement is left to run out: it is silent, and stopped halfway it
        // would stand before the next track. What plays elsewhere is not ours to stop.
        if !selected && ready && playing && !ad && state["local"] == true {
            // A click may finish buffering after the user has cancelled it.
            let _ = browser.action("pause", json!(true));
        }
        if let Some((paused, since, asked)) = wanted.as_mut() {
            // A press while the sound is only starting can be lost.
            if playing != *paused || since.elapsed() > Duration::from_secs(5) {
                wanted = None;
            } else if asked.elapsed() > Duration::from_millis(600) {
                *asked = Instant::now();
                let _ = browser.action("pause", json!(*paused));
            }
        }
        if let Some(request) = load.as_mut() {
            if ad {
                // Spotify Free: the track waits for the advertisement and follows it.
                if playing {
                    request.since = Instant::now();
                    request.clicked = request.clicked.map(|_| Instant::now());
                } else if request.sought.is_none_or(|at| at.elapsed() > Duration::from_millis(1200)) {
                    request.sought = Some(Instant::now());
                    let _ = browser.action("pause", json!(false));
                }
                if request.since.elapsed() > Duration::from_secs(20) {
                    load = None;
                    selected = false;
                    emit(Event::Failed { generation: Some(generation), message: "Spotify не начал воспроизведение. Попробуйте ещё раз или выберите другой трек".into() });
                }
            } else if advance(&mut browser, request, &state) {
                placed = (request.position > 2500).then(|| (request.position, Instant::now(), 0));
                load = None;
            } else if !request.reloaded && (request.since.elapsed() > Duration::from_secs(9)
                // The track is there and does not start: the page has died, as it does after a long pause.
                || !playing && request.arrived.is_some_and(|at| at.elapsed() > Duration::from_millis(3500))) {
                let url = format!("{HOME}track/{}", request.id);
                let position = request.position;
                *request = Load { id: std::mem::take(&mut request.id), position, opened: Some(Instant::now()), clicked: None,
                    sought: None, arrived: None, reloaded: true, since: Instant::now() };
                volume_due = true;
                browser.navigate(&url)?;
                continue;
            } else if request.since.elapsed() > Duration::from_secs(20) {
                load = None;
                selected = false;
                let _ = browser.action("pause", json!(true));
                emit(Event::Failed { generation: Some(generation), message: "Spotify не начал воспроизведение. Попробуйте ещё раз или выберите другой трек".into() });
            }
        }
        if selected && load.is_none() && !ad && seeking.is_none() && state["moved"] != true && let Some((target, since, times)) = placed.as_mut() {
            if since.elapsed() > Duration::from_secs(4) || *times == 4 {
                placed = None;
            } else if position_ms as u64 + 3000 < *target {
                *since = Instant::now();
                *times += 1;
                let _ = browser.action("seek", json!(*target));
                seeking = Some((*target, Instant::now(), Instant::now()));
            }
        }
        if let Some((target, since, asked)) = seeking.as_mut() {
            if (position_ms as u64).abs_diff(*target) < 3000 || since.elapsed() > Duration::from_secs(5) {
                seeking = None;
            } else if asked.elapsed() > Duration::from_millis(500) {
                *asked = Instant::now();
                let _ = browser.action("seek", json!(*target));
            }
        }
        // Wait for the browser to acknowledge a pause or a jump before reporting state.
        if selected && wanted.is_none() && !ad && load.is_none() && seeking.is_none() {
            let over = duration_ms > 0 && position_ms > 0 && position_ms + TAIL >= duration_ms;
            if state["moved"] == true || playing && over {
                let _ = browser.action("pause", json!(true));
                selected = false;
                remaining = u32::MAX;
                emit(Event::Ended { generation });
            } else if let Some(track_id) = state["id"].as_str() {
                let track = Track { source: Source::Spotify, id: track_id.into(),
                    url: format!("spotify:track:{track_id}"), title: state["title"].as_str().unwrap_or_default().into(),
                    artist: state["artist"].as_str().unwrap_or_default().into(),
                    art: state["art"].as_str().map(str::to_owned), duration: duration_ms as f64 / 1000.0 };
                let changed = shown.as_ref().is_none_or(|old| old.id != track.id || old.art != track.art);
                emit(Event::State { generation, position_ms, duration_ms, paused: !playing, track: changed.then(|| track.clone()) });
                shown = Some(track);
                // Sound that stopped by itself: nudge it, then start over.
                if state["still"].as_u64().unwrap_or(0) < 3000 {
                    kicks = 0;
                } else if state["still"].as_u64().unwrap_or(0) > 9000 && kicked.is_none_or(|at| at.elapsed() > Duration::from_secs(9)) {
                    if kicks == 2 { return Err("Spotify: поток остановился".into()); }
                    kicks += 1;
                    kicked = Some(Instant::now());
                    let _ = browser.action("seek", json!(position_ms));
                }
            }
        }
        let delay = if load.is_some() || seeking.is_some() || wanted.is_some() || remaining < 1500 { 50 } else if searching.is_some() || collecting.is_some() || opening.is_some() || browsing.is_some() { 130 } else if selected { 200 } else { 500 };
        next_command = pending.recv_timeout(Duration::from_millis(delay)).ok();
    }
}


/// Moves a request one step on. True once its track is heard from the right place.
fn advance(browser: &mut Browser, request: &mut Load, state: &Value) -> bool {
    let ago = |at: Option<Instant>, ms: u64| at.is_none_or(|at| at.elapsed() > Duration::from_millis(ms));
    if state["id"] != request.id {
        if state["page"] != format!("/track/{}", request.id) {
            if ago(request.opened, if request.reloaded { 4000 } else { 900 }) {
                request.opened = Some(Instant::now());
                let _ = browser.action("open", json!(request.id));
            }
        } else if (request.clicked.is_none()
            || state["playing"] == false && ago(request.clicked, 1500)
            // Something else came up: its own next track after the last one ended.
            || state["moved"] == true && ago(request.clicked, 700)
            || ago(request.clicked, 4000))
            && browser.action("play_page", json!(null)).unwrap_or(false)
        {
            // A press that led nowhere is repeated.
            request.clicked = Some(Instant::now());
        }
        return false;
    }
    let arrived = *request.arrived.get_or_insert_with(Instant::now);
    let position = state["position"].as_u64().unwrap_or(0);
    let away = position.abs_diff(request.position) > 2500;
    if state["playing"] != true {
        // Standing at its end, it would go straight on to another track.
        if away && arrived.elapsed() < Duration::from_secs(2) {
            if ago(request.sought, 400) {
                request.sought = Some(Instant::now());
                let _ = browser.action("seek", json!(request.position));
            }
        } else if ago(request.clicked, 700) {
            request.clicked = Some(Instant::now());
            let _ = browser.action("pause", json!(false));
        }
        return false;
    }
    if away && arrived.elapsed() < Duration::from_secs(8) {
        if ago(request.sought, 600) {
            request.sought = Some(Instant::now());
            let _ = browser.action("seek", json!(request.position));
        }
        return false;
    }
    position > 0
}

fn read_page(browser: &mut Browser, request: &mut Option<(String, SearchReply, Instant)>, tab: &str) {
    let Some((path, reply, start)) = request.as_ref() else { return };
    let full = path == "/collection/tracks" || path.starts_with("/playlist/") || path.starts_with("/album/");
    let artist = path.starts_with("/artist/");
    let limit = if full { 240 } else if artist { 45 } else { 15 };
    if start.elapsed() > Duration::from_secs(limit) {
        let _ = reply.send(Err("Spotify: страница не загрузилась полностью".into()));
        *request = None;
        return;
    }
    if start.elapsed() < Duration::from_millis(if full { 600 } else { 200 }) { return; }
    let expression = if artist {
        format!("({})({})", include_str!("spotify_browser_artist.js"), json!(path))
    } else {
        format!("({})({}, {})", include_str!("spotify_browser_search.js"), json!(path), full)
    };
    if let Ok(rows) = browser.evaluate_in(&expression, tab) {
        let complete = rows["complete"] == true;
        if complete || rows["tracks"].is_array() {
            if reply.send(Ok(rows)).is_err() || complete { *request = None; }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Marks a playing track as an advertisement: it must go silent and fast, and
    /// come back to normal afterwards.
    #[test]
    #[ignore = "network, Firefox and a signed-in profile; HOME should be a copy"]
    fn live_ads_are_skipped() {
        let mut browser = Browser::launch(true).unwrap();
        let until = |browser: &mut Browser, what: &str, script: &str| {
            let since = Instant::now();
            while since.elapsed() < Duration::from_secs(25) {
                if browser.evaluate(script).is_ok_and(|v| v == true) { println!("PROBE {what}: {:.2?}", since.elapsed()); return; }
                thread::sleep(Duration::from_millis(60));
            }
            panic!("{what}");
        };
        until(&mut browser, "ready", "!!document.querySelector('[data-testid=user-widget-link]')");
        let _ = browser.action("volume", json!(0.02));
        let mut request = Load { id: "3n3Ppam7vgaVa1iaRUc9Lp".into(), position: 0, opened: None, clicked: None, sought: None, arrived: None, reloaded: false, since: Instant::now() };
        while request.since.elapsed() < Duration::from_secs(25) {
            let state = browser.state().unwrap_or_default();
            if advance(&mut browser, &mut request, &state) { break; }
            thread::sleep(Duration::from_millis(60));
        }
        const NOW: &str = "[...window.__monoMedia].filter(m => !m.paused && m.duration > 60).map(m => [m.currentTime, m.playbackRate, m.muted, performance.now()])[0]";
        until(&mut browser, "sound", "[...window.__monoMedia].some(m => !m.paused && m.duration > 60 && m.currentTime > 0.5)");
        let speed = |browser: &mut Browser| {
            let a = browser.evaluate(NOW).unwrap();
            thread::sleep(Duration::from_millis(900));
            let b = browser.evaluate(NOW).unwrap();
            println!("PROBE {a} -> {b}");
            ((b[0].as_f64().unwrap() - a[0].as_f64().unwrap()) * 1000.0 / (b[3].as_f64().unwrap() - a[3].as_f64().unwrap()), b[2] == true)
        };
        let usual = speed(&mut browser);
        browser.evaluate("(document.querySelector('[data-testid=now-playing-bar]').setAttribute('data-testadtype', 'ad-type-audio'), true)").unwrap();
        thread::sleep(Duration::from_millis(200));
        let skipped = speed(&mut browser);
        browser.evaluate("(document.querySelector('[data-testid=now-playing-bar]').setAttribute('data-testadtype', 'ad-type-none'), true)").unwrap();
        thread::sleep(Duration::from_millis(300));
        let after = speed(&mut browser);
        let _ = browser.action("pause", json!(true));
        println!("PROBE usual {usual:?}, ad {skipped:?}, after {after:?}");
        assert!(usual.0 < 1.5 && !usual.1 && skipped.0 > 5.0 && skipped.1 && after.0 < 1.5 && !after.1);
    }

    /// Reads lists only, so it does not take the sound from another player.
    #[test]
    #[ignore = "network, Firefox and a signed-in profile; HOME should be a copy"]
    fn live_lists() {
        let (send, events) = mpsc::channel();
        let player = spawn(move |_, event| { let _ = send.send(event); }).unwrap();
        player.send(json!({"type":"warm","volume":0.0,"generation":0})).unwrap();
        assert!(matches!(events.recv_timeout(Duration::from_secs(60)), Ok(Event::Ready { .. })));
        let started = Instant::now();
        let likes = thread::spawn(move || {
            let list = liked(|t| println!("PROBE likes: {} so far, {:.2?}", t.len(), started.elapsed()));
            println!("PROBE likes: {:?} in {:.2?}", list.as_ref().map(|t| t.len()), started.elapsed());
            list
        });
        let library = library().unwrap();
        println!("PROBE library: {} in {:.2?}", library.len(), started.elapsed());
        for c in library.iter().filter(|c| c.id.starts_with("spotify:playlist:") || c.id.starts_with("spotify:album:")).take(6) {
            let since = Instant::now();
            let first = std::cell::Cell::new(None);
            let list = open(&c.id, |t| { if first.get().is_none() { first.set(Some((t.len(), since.elapsed()))); } });
            println!("PROBE open {:?}: first {:.2?}, all {:?} in {:.2?}", c.id.split(':').nth(1), first.get(), list.map(|t| t.len()), since.elapsed());
        }
        let ids = |query: &str| search(query).unwrap_or_default().into_iter().map(|t| t.id).collect::<Vec<_>>();
        let (one, two) = (ids("daft punk"), ids("metallica"));
        println!("PROBE searches: {} and {}, shared {}", one.len(), two.len(), one.iter().filter(|id| two.contains(id)).count());
        assert!(!one.is_empty() && !two.is_empty() && !one.iter().any(|id| two.contains(id)));
        let list = likes.join().unwrap().unwrap();
        assert!(list.iter().all(|t| !t.artist.is_empty() && t.duration > 0.0));
        player.close();
    }

    /// Artist cards, whole. Also asks for artists right after a search for others.
    #[test]
    #[ignore = "network, Firefox and a signed-in profile; HOME should be a copy"]
    fn live_artists() {
        let (send, events) = mpsc::channel();
        let player = spawn(move |_, event| { let _ = send.send(event); }).unwrap();
        player.send(json!({"type":"warm","volume":0.0,"generation":0})).unwrap();
        assert!(matches!(events.recv_timeout(Duration::from_secs(60)), Ok(Event::Ready { .. })));
        assert!(!search("metallica").unwrap().is_empty());
        for name in ["Rammstein", "Adele", "Eminem"] {
            let since = Instant::now();
            let found = search_collections(name, true).unwrap();
            println!("PROBE artist {name}: {} in {:.2?}", found[0].title, since.elapsed());
            assert_eq!(found[0].title, name);
        }
        for name in ["Rammstein", "Кино", "Morgenshtern", "Eminem"] {
            let since = Instant::now();
            let side = artist(name).unwrap();
            println!("PROBE card {name}: {} {:?}, top {}, banner {}, art {}, {:.2?}", side.name, side.stat, side.tracks.len(), side.banner.is_some(), side.art.is_some(), since.elapsed());
            let first = side.tracks.first().map(|t| (t.title.clone(), t.artist.clone(), t.duration, t.art.is_some()));
            let since = Instant::now();
            let all = catalog(&side.key).unwrap();
            let short = all.albums.iter().filter(|a| a.songs.len() < a.size).count();
            println!("PROBE    first {first:?}; {} releases ({short} not whole), {} tracks, {:.2?}", all.albums.len(), all.tracks.len(), since.elapsed());
            assert!(side.stat.is_some() && side.tracks.len() >= 5 && !all.albums.is_empty() && !all.tracks.is_empty());
        }
        player.close();
    }

    /// The whole hidden player on a signed-in profile, with the time of every step.
    #[test]
    #[ignore = "network, Firefox and a signed-in profile; HOME should be a copy"]
    fn live_hidden_player() {
        let started = Instant::now();
        let (send, events) = mpsc::channel();
        let player = spawn(move |_, event| { let _ = send.send(event); }).unwrap();
        let wait = |what: &str, limit: u64, check: &dyn Fn(&Event) -> bool| {
            let since = Instant::now();
            loop {
                let left = Duration::from_secs(limit).saturating_sub(since.elapsed());
                match events.recv_timeout(left) {
                    Ok(Event::Failed { message, .. }) => { println!("PROBE {what}: FAILED {message}"); return false; }
                    Ok(Event::Closed { reason }) => panic!("PROBE {what}: closed, {reason}"),
                    Ok(event) if check(&event) => { println!("PROBE {what}: {:.2?}", since.elapsed()); return true; }
                    Ok(_) => {}
                    Err(_) => { println!("PROBE {what}: TIMEOUT"); return false; }
                }
            }
        };
        player.send(json!({"type":"warm","volume":0.0,"generation":0})).unwrap();
        assert!(wait("ready", 60, &|e| matches!(e, Event::Ready { .. })));
        let tracks = [("4cOdK2wGLETKBW3PvgPWqT", "Never Gonna Give You Up"), ("3n3Ppam7vgaVa1iaRUc9Lp", "Mr. Brightside"),
            ("7qiZfU4dY1lWllzX7mPBI3", "Shape of You"), ("0VjIjW4GlUZAMYd2vXMi3b", "Blinding Lights")];
        let load = |generation: u64, index: usize, position: u64| {
            let (id, title) = tracks[index];
            player.send(json!({"type":"load","generation":generation,"uri":format!("spotify:track:{id}"),"title":title,"position_ms":position,"paused":false})).unwrap();
        };
        let plays = |generation: u64| move |e: &Event| matches!(e, Event::State { generation: g, paused: false, position_ms, .. } if *g == generation && *position_ms > 0);
        load(1, 0, 0);
        wait("first track plays", 40, &plays(1));
        player.send(json!({"type":"pause","generation":1,"paused":true})).unwrap();
        wait("pause", 10, &|e| matches!(e, Event::State { paused: true, .. }));
        player.send(json!({"type":"pause","generation":1,"paused":false})).unwrap();
        wait("resume", 10, &|e| matches!(e, Event::State { paused: false, .. }));
        player.send(json!({"type":"seek","generation":1,"position_ms":90_000})).unwrap();
        wait("seek", 10, &|e| matches!(e, Event::State { position_ms, .. } if (89_000..95_000).contains(position_ms)));
        load(2, 1, 0);
        wait("second track plays", 40, &plays(2));
        load(3, 2, 0);
        thread::sleep(Duration::from_millis(250));
        load(4, 3, 60_000);
        wait("two quick skips, from 1:00", 40, &|e| matches!(e, Event::State { generation: 4, paused: false, position_ms, .. } if *position_ms > 59_000));
        player.send(json!({"type":"seek","generation":4,"position_ms":196_000})).unwrap();
        wait("track ends", 25, &|e| matches!(e, Event::Ended { generation: 4 }));
        load(5, 0, 0);
        wait("next after the end", 40, &plays(5));
        for generation in 5..8 {
            player.send(json!({"type":"seek","generation":generation,"position_ms":211_000})).unwrap();
            wait("it ends too", 15, &|e| matches!(e, Event::Ended { .. }));
            load(generation + 1, 0, 0);
            wait("the same track again, from the start", 30, &|e| matches!(e, Event::State { generation: g, paused: false, position_ms, .. } if *g == generation + 1 && (1..6000).contains(position_ms)));
        }
        let since = Instant::now();
        println!("PROBE search: {:?} in {:.2?}", search("daft punk").map(|t| t.len()), since.elapsed());
        let since = Instant::now();
        println!("PROBE library: {:?} in {:.2?}", library().map(|t| t.len()), since.elapsed());
        println!("PROBE total {:.2?}", started.elapsed());
        player.close();
    }
}
