//! The Spotify account and library through librespot.

use crate::{
    http::{self, Result, list},
    model::{Collection, Source, Track},
    spotify_web_auth, store,
};
use librespot_core::{
    Session, SessionConfig, SpotifyId, SpotifyUri, authentication::Credentials, cache::Cache,
};
use librespot_metadata::{Album, Metadata, Playlist, Track as Meta};
use librespot_protocol::playlist4_external::SelectedListContent;
use protobuf::Message;
use std::{
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::runtime::Runtime;

const PREMIUM_REQUIRED: &str = "Spotify: для подключения медиатеки нужен аккаунт Premium";
static CONNECTING: Mutex<()> = Mutex::new(());

pub fn runtime() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| Runtime::new().expect("tokio runtime"))
}

fn cache() -> Result<Cache> {
    let dir = store::dir().join("spotify");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let _ = crate::sys::private_folder(&dir);
    Cache::new(Some(dir), None, None, None).map_err(|e| e.to_string())
}

pub struct Link {
    session: Session,
}

static LINK: Mutex<Option<Arc<Link>>> = Mutex::new(None);

pub fn signed_in() -> bool {
    spotify_web_auth::signed_in() || has_saved_session()
}

fn has_saved_session() -> bool {
    cache().ok().and_then(|cache| cache.credentials()).is_some()
}

pub fn disconnect_session() {
    let _one = CONNECTING.lock().unwrap();
    if let Some(link) = LINK.lock().unwrap().take() {
        link.session.shutdown();
    }
}

pub fn sign_out() {
    disconnect_session();
    let _ = std::fs::remove_dir_all(store::dir().join("spotify"));
}

/// One browser authorization supplies both the built-in player and the library.
pub fn sign_in() -> Result<()> {
    spotify_web_auth::authorize()?;
    if let Some(saved) = cache().ok().and_then(|cache| cache.credentials()) {
        let current = spotify_web_auth::account_id();
        if current.ok().as_deref() != saved.username.as_deref() || saved.username.is_none() {
            sign_out();
        }
    }
    Ok(())
}

fn open(credentials: Credentials) -> Result<Arc<Link>> {
    let _guard = runtime().enter();
    let mut config = SessionConfig::default();
    config.proxy = crate::network::http_proxy().and_then(|url| url::Url::parse(&url).ok());
    let session = Session::new(config, Some(cache()?));
    runtime()
        .block_on(session.connect(credentials, true))
        .map_err(|e| format!("Spotify: не удалось подключиться ({e})"))?;
    let link = Arc::new(Link { session });
    *LINK.lock().unwrap() = Some(link.clone());
    check_account(&link.session)?;
    Ok(link)
}

fn check_account(session: &Session) -> Result<()> {
    match session.get_user_attribute("type").as_deref() {
        Some(account) if account != "premium" => Err(PREMIUM_REQUIRED.into()),
        _ => Ok(()),
    }
}

/// The live connection, reconnecting with saved credentials if needed.
pub fn link() -> Result<Arc<Link>> {
    let _one = CONNECTING.lock().unwrap();
    if let Some(link) = LINK.lock().unwrap().clone() {
        check_account(&link.session)?;
        if !link.session.is_invalid() {
            return Ok(link);
        }
    }
    let credentials = cache()?.credentials().ok_or_else(|| {
        if spotify_web_auth::signed_in() {
            "Spotify: эти данные недоступны через текущее подключение"
        } else {
            "Войдите в Spotify"
        }
    })?;
    open(credentials)
}

pub fn uri(src: &str) -> Result<SpotifyUri> {
    SpotifyUri::from_uri(src).map_err(|e| format!("Spotify: {e}"))
}

fn convert(m: Meta, source_uri: &str) -> Track {
    Track {
        source: Source::Spotify,
        id: source_uri.rsplit(':').next().unwrap_or_default().to_string(),
        title: m.name,
        artist: m.artists.0.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
        duration: m.duration as f64 / 1000.0,
        art: m
            .album
            .covers
            .0
            .iter()
            .max_by_key(|i| i.width)
            .map(|i| format!("https://i.scdn.co/image/{}", i.id.to_base16().unwrap_or_default())),
        url: source_uri.to_string(),
    }
}

/// Spotify throttles bursts of metadata requests; wait and ask again.
async fn patiently<T, F>(mut request: impl FnMut() -> F) -> std::result::Result<T, librespot_core::Error>
where
    F: std::future::Future<Output = std::result::Result<T, librespot_core::Error>>,
{
    let mut pause = Duration::from_millis(700);
    for _ in 0..4 {
        match request().await {
            Err(e) if matches!(e.kind, librespot_core::error::ErrorKind::ResourceExhausted) => {
                tokio::time::sleep(pause).await;
                pause *= 2;
            }
            other => return other,
        }
    }
    request().await
}

/// An empty result for a non empty request means Spotify refused, not that
/// the list is empty.
async fn resolve_all(session: &Session, uris: Vec<String>) -> Result<Vec<Track>> {
    let wanted = uris.len();
    let found = resolve(session, uris).await;
    if found.is_empty() && wanted > 0 {
        return Err("Spotify временно ограничил запросы, попробуйте через минуту".into());
    }
    Ok(found)
}

/// A long list in portions, so that what was fetched is kept even if Spotify
/// starts refusing; the refused ones are asked for once more. A list with holes
/// in it is an error: the stored copy is better.
async fn all_of(session: &Session, uris: Vec<String>) -> Result<Vec<Track>> {
    for part in uris.chunks(100) {
        resolve(session, part.to_vec()).await;
    }
    let mut found = resolve(session, uris.clone()).await;
    if found.len() < uris.len() {
        tokio::time::sleep(Duration::from_secs(8)).await;
        found = resolve(session, uris.clone()).await;
    }
    if found.len() * 100 < uris.len() * 97 {
        return Err("Spotify временно ограничил запросы, лайки догрузятся в следующий раз".into());
    }
    Ok(found)
}

/// Metadata is one request per track, so they are fetched a few at a time.
async fn resolve(session: &Session, uris: Vec<String>) -> Vec<Track> {
    let missing: Vec<String> = {
        let known = known().lock().unwrap();
        uris.iter().filter(|u| !known.contains_key(*u)).cloned().collect()
    };
    for chunk in missing.chunks(10) {
        let jobs: Vec<_> = chunk
            .iter()
            .map(|u| {
                let (session, u) = (session.clone(), u.clone());
                tokio::spawn(async move {
                    let id = SpotifyUri::from_uri(&u).ok()?;
                    patiently(|| Meta::get(&session, &id)).await.ok().map(|m| (u.clone(), convert(m, &u)))
                })
            })
            .collect();
        for job in jobs {
            if let Some((uri, track)) = job.await.ok().flatten() {
                known().lock().unwrap().insert(uri, track);
            }
        }
    }
    let known = known().lock().unwrap();
    if !missing.is_empty() {
        let _ = crate::store::save_json(TRACKS, &*known);
    }
    uris.iter().filter_map(|u| known.get(u).cloned()).collect()
}

async fn context_uris(session: &Session, uri: &str, limit: usize) -> Result<Vec<String>> {
    let context = session.spclient().get_context(uri).await.map_err(|e| format!("Spotify: {e}"))?;
    Ok(context
        .pages
        .iter()
        .flat_map(|p| p.tracks.iter())
        .filter_map(|t| t.uri.clone())
        .filter(|u| u.starts_with("spotify:track:"))
        .take(limit)
        .collect())
}

fn context_tracks(context: &str, limit: usize) -> Result<Vec<Track>> {
    let link = link()?;
    runtime().block_on(async {
        let uris = context_uris(&link.session, context, limit).await?;
        resolve_all(&link.session, uris).await
    })
}

/// The artist card: monthly listeners and the most played tracks.
pub fn artist(name: &str) -> Result<crate::artist::Side> {
    let link = link()?;
    runtime().block_on(async {
        let uris = context_uris(&link.session, &format!("spotify:search:{}", plus(name)), 10).await?;
        let mut found = None;
        'look: for uri in uris {
            let Ok(id) = SpotifyUri::from_uri(&uri) else { continue };
            let Ok(meta) = patiently(|| Meta::get(&link.session, &id)).await else { continue };
            for a in &meta.artists.0 {
                if crate::artist::same(&a.name, name) {
                    found = a.id.to_uri().ok();
                    break 'look;
                }
            }
        }
        let uri = found.ok_or("Spotify: артиста нет")?;
        let bare = uri.rsplit(':').next().unwrap_or_default().to_string();
        let path = format!("/artistview/v1/artist/{bare}?format=json&locale=en");
        let body = link
            .session
            .spclient()
            .request(&wry::http::Method::GET, &path, None, None)
            .await
            .map_err(|e| format!("Spotify: {e}"))?;
        let view: serde_json::Value = serde_json::from_slice(&body).map_err(|e| format!("Spotify: {e}"))?;
        let profile_id = SpotifyUri::from_uri(&uri).map_err(|error| error.to_string())?;
        let profile = librespot_metadata::Artist::get(&link.session, &profile_id).await.ok();
        let uris = context_uris(&link.session, &uri, 10).await.unwrap_or_default();
        let tracks = resolve_all(&link.session, uris).await.unwrap_or_default();
        let portrait = profile.as_ref().filter(|profile| !profile.is_portrait_album_cover).and_then(|profile| {
            profile.portrait_group.0.iter().chain(&profile.portraits.0)
                .max_by_key(|image| image.width)
                .and_then(|image| image.id.to_base16().ok())
                .and_then(|id| artwork_url(&format!("spotify:image:{id}")))
                .filter(|url| !tracks.iter().filter_map(|track| track.art.as_deref())
                    .any(|cover| crate::artist::same_image(cover, url)))
        });
        Ok(crate::artist::Side {
            name: name.to_string(),
            art: portrait,
            fallback_art: None,
            banner: None,
            stat: view["header"]["text"]["accessory"]
                .as_str()
                .and_then(crate::artist::count)
                .map(|n| (n, crate::artist::MONTHLY)),
            tracks,
            key: uri,
        })
    })
}

/// When a track came out and on which label.
pub fn release(track_uri: &str) -> Result<crate::artist::Release> {
    let link = link()?;
    runtime().block_on(async {
        let track = uri(track_uri)?;
        let meta = patiently(|| Meta::get(&link.session, &track)).await.map_err(|e| format!("Spotify: {e}"))?;
        let album = patiently(|| Album::get(&link.session, &meta.album.id)).await.map_err(|e| format!("Spotify: {e}"))?;
        let day = album.date.0;
        Ok(crate::artist::Release {
            date: format!("{:04}-{:02}-{:02}", day.year(), u8::from(day.month()), day.day()),
            label: album.label,
            about: String::new(),
        })
    })
}

/// Albums and singles, newest groups first, and the tracks on them. Each is a
/// request of its own, so both are capped.
pub fn catalog(artist: &str) -> Result<crate::artist::Catalog> {
    use crate::artist::{Catalog, Item, Record, Release};
    let link = link()?;
    runtime().block_on(async {
        let id = uri(artist)?;
        let meta = patiently(|| librespot_metadata::Artist::get(&link.session, &id))
            .await
            .map_err(|e| format!("Spotify: {e}"))?;
        let wanted: Vec<SpotifyUri> = meta
            .albums
            .current_releases()
            .take(25)
            .chain(meta.singles.current_releases().take(25))
            .cloned()
            .collect();
        let mut records = Vec::new();
        for chunk in wanted.chunks(8) {
            let jobs: Vec<_> = chunk
                .iter()
                .map(|u| {
                    let (session, u) = (link.session.clone(), u.clone());
                    tokio::spawn(async move { patiently(|| Album::get(&session, &u)).await.ok() })
                })
                .collect();
            for job in jobs {
                let Some(album) = job.await.ok().flatten() else { continue };
                let Ok(address) = album.id.to_uri() else { continue };
                let day = album.date.0;
                let release = Release {
                    date: format!("{:04}-{:02}-{:02}", day.year(), u8::from(day.month()), day.day()),
                    label: album.label.clone(),
                    about: String::new(),
                };
                let mut c = Collection::new(Source::Spotify, address, album.name.clone());
                c.art = album
                    .covers
                    .0
                    .iter()
                    .max_by_key(|i| i.width)
                    .map(|i| format!("https://i.scdn.co/image/{}", i.id.to_base16().unwrap_or_default()));
                let songs: Vec<String> = album.tracks().filter_map(|u| u.to_uri().ok()).collect();
                records.push(Record { collection: c, release, size: songs.len(), songs });
            }
        }
        records.sort_by(|a, b| b.release.date.cmp(&a.release.date));
        // Singles first: they are what the list of tracks shows.
        let (singles, albums): (Vec<&Record>, Vec<&Record>) = records.iter().partition(|r| r.size <= 1);
        let all: Vec<String> = singles.iter().chain(&albums).flat_map(|r| r.songs.iter().cloned()).take(150).collect();
        let tracks = resolve(&link.session, all)
            .await
            .into_iter()
            .map(|track| {
                let release = records.iter().find(|r| r.songs.contains(&track.url)).map(|r| r.release.clone());
                Item { track, release: release.unwrap_or_default() }
            })
            .collect();
        Ok(Catalog { tracks, albums: records })
    })
}

/// One stretch of the personal AI DJ, and where the next one is. The DJ's own
/// speech is made for Spotify's apps only; this is the music it picks.
pub fn dj(next: Option<&str>) -> Result<Option<(String, Vec<Track>)>> {
    const START: &str = "/lexicon-session-provider/context-resolve/v2/session?contextUri=spotify:playlist:37i9dQZF1EYkqdzj48dyYq&reason=interactive";
    if !has_saved_session() {
        return Ok(None);
    }
    let link = link()?;
    runtime().block_on(async {
        let mut path = next.unwrap_or(START).to_string();
        // The first answer only says where the music is.
        for _ in 0..4 {
            let response = link
                .session
                .spclient()
                .request(&wry::http::Method::GET, &path, None, None)
                .await;
            let body = match response {
                Ok(body) => body,
                Err(error) if matches!(error.kind, librespot_core::error::ErrorKind::NotFound) => return Ok(None),
                Err(error) => return Err(format!("Spotify DJ: {error}")),
            };
            let answer: serde_json::Value = serde_json::from_slice(&body).map_err(|e| format!("Spotify DJ: {e}"))?;
            let pages = match answer["pages"].as_array() {
                Some(pages) => pages.clone(),
                None => vec![answer],
            };
            let mut uris = Vec::new();
            let mut after = String::new();
            for page in &pages {
                uris.extend(
                    list(&page["tracks"])
                        .iter()
                        .filter_map(|t| t["uri"].as_str())
                        .filter(|u| u.starts_with("spotify:track:"))
                        .map(str::to_string),
                );
                if let Some(url) = page["next_page_url"].as_str().and_then(|u| u.strip_prefix("hm://")) {
                    after = format!("/{url}");
                }
            }
            if !uris.is_empty() {
                return Ok(Some((after, resolve_all(&link.session, uris).await?)));
            }
            if after.is_empty() {
                break;
            }
            path = after;
        }
        Ok(None)
    })
}

#[cfg(test)]
pub fn fallback_mix(mut candidates: Vec<Track>, queued: &[Track]) -> Vec<Track> {
    candidates = mix_tracks(candidates, queued);
    if candidates.len() < 12 {
        if let Ok((tracks, _, _)) = web_likes_page(0) {
            candidates.extend(tracks);
            candidates = mix_tracks(candidates, queued);
        }
    }
    candidates
}

#[cfg(test)]
fn mix_tracks(candidates: Vec<Track>, queued: &[Track]) -> Vec<Track> {
    let mut ids: std::collections::HashSet<String> = queued.iter()
        .filter(|track| track.source == Source::Spotify).map(|track| track.id.clone()).collect();
    candidates.into_iter().filter(|track| {
        track.source == Source::Spotify
            && matches!(uri(&track.url), Ok(SpotifyUri::Track { .. }))
            && ids.insert(track.id.clone())
    }).take(30).collect()
}

fn plus(query: &str) -> String {
    let words: Vec<String> = query
        .split_whitespace()
        .map(|w| w.bytes().map(|b| {
            if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }
        }).collect())
        .collect();
    words.join("+")
}

pub fn search(query: &str) -> Result<Vec<Track>> {
    if has_saved_session() || !spotify_web_auth::signed_in() {
        let result = context_tracks(&format!("spotify:search:{}", plus(query)), 30);
        if result.is_ok() || !spotify_web_auth::signed_in() {
            return result;
        }
    }
    let token = spotify_web_auth::access_token(false)?;
    search_for_like(query, &token)
}

const TRACKS: &str = "cache/spotify-tracks.json";

fn known() -> &'static Mutex<std::collections::HashMap<String, Track>> {
    static KNOWN: std::sync::OnceLock<Mutex<std::collections::HashMap<String, Track>>> = std::sync::OnceLock::new();
    KNOWN.get_or_init(|| Mutex::new(crate::store::load_json(TRACKS)))
}

/// A station seeded from a track the user likes.
pub fn station(seed_id: &str) -> Result<Vec<Track>> {
    context_tracks(&format!("spotify:station:track:{seed_id}"), 30)
}

fn artwork_url(value: &str) -> Option<String> {
    let hex = |id: &str, len| id.len() == len && id.bytes().all(|b| b.is_ascii_hexdigit());
    if let Some(id) = value.strip_prefix("spotify:image:").filter(|id| hex(id, 40)) {
        return Some(format!("https://i.scdn.co/image/{id}"));
    }
    if let Some(ids) = value.strip_prefix("spotify:mosaic:").filter(|ids| hex(ids, 160)) {
        return Some(format!("https://mosaic.scdn.co/640/{ids}"));
    }
    let parsed = url::Url::parse(value).ok()?;
    let host = parsed.host_str()?;
    (parsed.scheme() == "https"
        && (host.ends_with(".scdn.co") || host.ends_with(".spotifycdn.com")))
        .then(|| value.to_owned())
}

fn playlist_picture(playlist: &Playlist) -> Option<String> {
    let attrs = &playlist.attributes;
    attrs.picture_sizes.iter().filter_map(|picture| {
        let size = match picture.target_name.as_str() {
            "xlarge" | "large" => 3,
            "medium" | "default" => 2,
            "small" | "xsmall" => 1,
            name => name.parse().unwrap_or(0),
        };
        artwork_url(&picture.url).map(|url| (size, url))
    }).max_by_key(|(size, _)| *size).map(|(_, url)| url)
        .or_else(|| {
            if let Ok(bytes) = <[u8; 20]>::try_from(attrs.picture.as_slice()) {
                let id = librespot_core::FileId(bytes).to_base16().ok()?;
                return Some(format!("https://i.scdn.co/image/{id}"));
            }
            artwork_url(std::str::from_utf8(&attrs.picture).ok()?)
        })
        .or_else(|| attrs.format_attributes.0.get("image_url").and_then(|url| artwork_url(url)))
}

async fn playlist_mosaic(session: &Session, playlist: &Playlist) -> Option<String> {
    let uris: Vec<_> = playlist.tracks().filter_map(|uri| uri.to_uri().ok()).take(16).collect();
    let mut albums = Vec::new();
    for batch in uris.chunks(4) {
        for track in resolve(session, batch.to_vec()).await {
            let Some(url) = track.art else { continue };
            if !albums.contains(&url) {
                albums.push(url);
            }
        }
        if albums.len() >= 4 {
            let ids = albums.iter().take(4).filter_map(|url| url.strip_prefix("https://i.scdn.co/image/"))
                .collect::<String>();
            if let Some(url) = artwork_url(&format!("spotify:mosaic:{ids}")) {
                return Some(url);
            }
            break;
        }
    }
    albums.into_iter().next()
}

pub fn library() -> Result<Vec<Collection>> {
    if has_saved_session() || !spotify_web_auth::signed_in() {
        let result = native_library();
        if result.is_ok() || !spotify_web_auth::signed_in() {
            return result;
        }
    }
    web_library()
}

fn native_library() -> Result<Vec<Collection>> {
    let link = link()?;
    let mut out = vec![Collection::new(Source::Spotify, "likes", "Любимые треки")];
    runtime().block_on(async {
        let bytes = link
            .session
            .spclient()
            .get_rootlist(0, Some(60))
            .await
            .map_err(|e| format!("Spotify: {e}"))?;
        let root = SelectedListContent::parse_from_bytes(&bytes).map_err(|e| format!("Spotify: {e}"))?;
        for item in root.contents.items.iter() {
            let id = item.uri().to_string();
            if !id.contains(":playlist:") {
                continue;
            }
            let Ok(parsed) = SpotifyUri::from_uri(&id) else { continue };
            if let Ok(p) = Playlist::get(&link.session, &parsed).await {
                let mut c = Collection::new(Source::Spotify, id, p.name());
                c.subtitle = format!("Треков: {}", p.length);
                c.art = playlist_picture(&p);
                if c.art.is_none() {
                    c.art = playlist_mosaic(&link.session, &p).await;
                }
                out.push(c);
            }
        }
        Ok(out)
    })
}

pub fn tracks(id: &str) -> Result<Vec<Track>> {
    if id == "likes" && spotify_web_auth::library_connected() {
        return web_likes();
    }
    if spotify_web_auth::signed_in() {
        if let Some(playlist_id) = id.strip_prefix("spotify:playlist:") {
            if has_saved_session() {
                return native_tracks(id).or_else(|_| web_playlist_tracks(playlist_id));
            }
            return web_playlist_tracks(playlist_id).or_else(|_| native_tracks(id));
        }
    }
    native_tracks(id)
}

fn native_tracks(id: &str) -> Result<Vec<Track>> {
    let link = link()?;
    if id.starts_with("spotify:album:") {
        return runtime().block_on(async {
            let id = uri(id)?;
            let album = patiently(|| Album::get(&link.session, &id)).await.map_err(|e| format!("Spotify: {e}"))?;
            let uris = album.tracks().filter_map(|u| u.to_uri().ok()).collect();
            resolve_all(&link.session, uris).await
        });
    }
    if id == "likes" {
        let context = format!("spotify:user:{}:collection", link.session.username());
        return runtime().block_on(async {
            let uris = context_uris(&link.session, &context, 1_000_000).await?;
            all_of(&link.session, uris).await
        });
    }
    runtime().block_on(async {
        let id = uri(id)?;
        let playlist = patiently(|| Playlist::get(&link.session, &id))
            .await
            .map_err(|e| format!("Spotify: {e}"))?;
        let uris = playlist.tracks().take(100).filter_map(|u| u.to_uri().ok()).collect();
        resolve_all(&link.session, uris).await
    })
}

fn web_track(value: &serde_json::Value) -> Option<Track> {
    let url = value["linked_from"]["uri"].as_str().or_else(|| value["uri"].as_str())?;
    let id = url.strip_prefix("spotify:track:")?;
    Some(Track {
        source: Source::Spotify,
        id: id.into(),
        url: url.into(),
        title: value["name"].as_str()?.into(),
        artist: list(&value["artists"]).iter().filter_map(|a| a["name"].as_str()).collect::<Vec<_>>().join(", "),
        duration: value["duration_ms"].as_f64().unwrap_or_default() / 1000.0,
        art: value["album"]["images"][0]["url"].as_str().map(str::to_owned),
    })
}

fn web_library() -> Result<Vec<Collection>> {
    let token = spotify_web_auth::access_token(false)?;
    let mut collections = vec![Collection::new(Source::Spotify, "likes", "Любимые треки")];
    let mut offset = 0;
    while offset < 60 {
        let limit = (60 - offset).min(50);
        let response = http::agent().get("https://api.spotify.com/v1/me/playlists")
            .header("Authorization", format!("Bearer {token}"))
            .query("limit", limit.to_string()).query("offset", offset.to_string()).call();
        let page = http::json(response, "Spotify")?;
        let items = page["items"].as_array().ok_or("Spotify: не удалось прочитать плейлисты")?;
        for item in items {
            let (Some(uri), Some(name)) = (item["uri"].as_str(), item["name"].as_str()) else { continue };
            let mut collection = Collection::new(Source::Spotify, uri, name);
            collection.art = item["images"][0]["url"].as_str().map(str::to_owned);
            if let Some(total) = item["items"]["total"].as_u64().or_else(|| item["tracks"]["total"].as_u64()) {
                collection.subtitle = format!("Треков: {total}");
            }
            collections.push(collection);
        }
        offset += items.len();
        if items.is_empty() || page["next"].is_null() {
            break;
        }
    }
    Ok(collections)
}

fn web_playlist_tracks(id: &str) -> Result<Vec<Track>> {
    if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err("Spotify: некорректная ссылка на плейлист".into());
    }
    let token = spotify_web_auth::access_token(false)?;
    let endpoint = format!("https://api.spotify.com/v1/playlists/{id}/items");
    let mut tracks = Vec::new();
    let mut offset = 0;
    while offset < 100 {
        let limit = (100 - offset).min(50);
        let response = http::agent().get(&endpoint)
            .header("Authorization", format!("Bearer {token}"))
            .query("limit", limit.to_string()).query("offset", offset.to_string()).call();
        let page = http::json(response, "Spotify")?;
        let items = page["items"].as_array().ok_or("Spotify: не удалось прочитать треки плейлиста")?;
        tracks.extend(items.iter().filter_map(|item| web_track(&item["item"]).or_else(|| web_track(&item["track"]))));
        offset += items.len();
        if items.is_empty() || page["next"].is_null() {
            break;
        }
    }
    Ok(tracks)
}

fn web_likes() -> Result<Vec<Track>> {
    let mut tracks = Vec::new();
    let mut offset = 0;
    loop {
        let (page, count, has_more) = web_likes_page(offset)?;
        tracks.extend(page);
        offset += count;
        if !has_more || offset >= 1_000_000 {
            return Ok(tracks);
        }
    }
}

fn web_likes_page(offset: usize) -> Result<(Vec<Track>, usize, bool)> {
    let token = spotify_web_auth::access_token(false)?;
    let response = http::agent().get("https://api.spotify.com/v1/me/tracks")
        .header("Authorization", format!("Bearer {token}"))
        .query("limit", "50").query("offset", offset.to_string()).call();
    let page = http::json(response, "Spotify")?;
    let items = page["items"].as_array().ok_or("Spotify: не удалось прочитать список лайков")?;
    let tracks = items.iter().filter_map(|item| web_track(&item["track"])).collect();
    Ok((tracks, items.len(), !items.is_empty() && !page["next"].is_null()))
}

pub fn search_for_like(query: &str, token: &str) -> Result<Vec<Track>> {
    let response = http::agent().get("https://api.spotify.com/v1/search")
        .header("Authorization", format!("Bearer {token}"))
        .query("type", "track").query("limit", "10").query("q", query).call();
    Ok(list(&http::json(response, "Spotify")?["tracks"]["items"]).iter().filter_map(web_track).collect())
}

pub fn search_collections(query: &str, artists: bool) -> Result<Vec<Collection>> {
    let token = spotify_web_auth::access_token(false)?;
    let (kind, group) = if artists { ("artist", "artists") } else { ("album", "albums") };
    let response = http::agent().get("https://api.spotify.com/v1/search")
        .header("Authorization", format!("Bearer {token}"))
        .query("type", kind).query("limit", "10").query("q", query).call();
    let found = http::json(response, "Spotify")?;
    Ok(list(&found[group]["items"]).iter().filter_map(|item| {
        let mut c = Collection::new(Source::Spotify, item["uri"].as_str()?, item["name"].as_str()?);
        c.art = item["images"][0]["url"].as_str().map(str::to_owned);
        if !artists {
            c.subtitle = list(&item["artists"]).iter().filter_map(|a| a["name"].as_str()).collect::<Vec<_>>().join(", ");
        }
        Some(c)
    }).collect())
}

pub fn set_like(track: &Track, liked: bool, token: &str) -> Result<()> {
    let uri = format!("spotify:track:{}", track.id);
    let authorization = format!("Bearer {token}");
    let endpoint = "https://api.spotify.com/v1/me/library";
    let agent = http::agent();
    let result = if liked {
        agent.put(endpoint).header("Authorization", &authorization).query("uris", &uri).send_empty()
    } else {
        agent.delete(endpoint).header("Authorization", &authorization).query("uris", &uri).call()
    };
    http::checked(result, "Spotify").map(|_| ())
}

pub fn lyrics(track_id: &str) -> Option<String> {
    let link = link().ok()?;
    let id = SpotifyId::from_base62(track_id).ok()?;
    let bytes = runtime().block_on(link.session.spclient().get_lyrics(&id)).ok()?;
    let json: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let lines: Vec<&str> =
        json["lyrics"]["lines"].as_array()?.iter().filter_map(|l| l["words"].as_str()).collect();
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "network and saved Spotify playback grant"]
    fn playback_grant_can_search_and_read_likes() {
        let token = spotify_web_auth::access_token(false).unwrap();
        let tracks = search_for_like("Daft Punk", &token).unwrap();
        assert!(!tracks.is_empty());
        assert!(web_likes().is_ok());
    }

    #[test]
    fn account_rejection_closes_only_the_spotify_session() {
        let _guard = runtime().enter();
        let session = Session::new(SessionConfig::default(), None);
        session.set_user_attribute("type", "premium");
        assert!(check_account(&session).is_ok());
        assert!(!session.is_invalid());

        session.set_user_attributes([("type".to_owned(), "free".to_owned())].into());
        assert!(session.is_invalid());
        assert_eq!(check_account(&session).unwrap_err(), PREMIUM_REQUIRED);
    }

    #[test]
    fn spotify_artwork_addresses() {
        let id = "ab67616d00001e02ff9ca10b55ce82ae553c8228";
        assert_eq!(artwork_url(&format!("spotify:image:{id}")), Some(format!("https://i.scdn.co/image/{id}")));
        let ids = id.repeat(4);
        assert_eq!(artwork_url(&format!("spotify:mosaic:{ids}")), Some(format!("https://mosaic.scdn.co/640/{ids}")));
        assert!(artwork_url("spotify:mosaic:broken").is_none());
    }

    #[test]
    #[ignore = "uses the saved Spotify library and downloads cover previews"]
    fn spotify_playlist_covers_download() {
        let library = library().unwrap();
        let mut count = 0;
        for art in library.iter().filter_map(|playlist| playlist.art.as_deref()) {
            let mut response = crate::http::agent().get(art).call().unwrap();
            assert!(response.status().is_success(), "cover HTTP {}", response.status());
            let bytes = response.body_mut().read_to_vec().unwrap();
            let image = image::load_from_memory(&bytes).unwrap();
            assert!(image.width() > 0 && image.height() > 0);
            count += 1;
        }
        assert!(count > 0);
        println!("Decoded {count} Spotify playlist covers");
    }
}

pub fn credits(track_uri: &str) -> Result<Vec<(String, Vec<String>)>> {
    use librespot_metadata::artist::ArtistRole;

    let parsed = uri(track_uri)?;
    let SpotifyUri::Track { id } = &parsed else { return Err("Spotify: ожидался трек".into()) };
    let id = id.to_base62().map_err(|e| format!("Spotify: {e}"))?;
    let link = link()?;
    let credits = runtime().block_on(async {
        let endpoint = format!("/track-credits-view/v0/experimental/{id}/credits");
        tokio::time::timeout(Duration::from_secs(5), link.session.spclient()
            .request_as_json(&ureq::http::Method::GET, &endpoint, None, None)).await
    });
    if let Ok(Ok(bytes)) = credits {
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
            let rows = crate::details::spotify_credits(&value);
            if !rows.is_empty() {
                return Ok(rows);
            }
        }
    }

    let meta = runtime().block_on(Meta::get(&link.session, &parsed))
        .map_err(|e| format!("Spotify: {e}"))?;
    let mut rows = Vec::new();
    for artist in meta.artists_with_role.0 {
        let role = match artist.role {
            ArtistRole::ARTIST_ROLE_COMPOSER => "Композитор",
            ArtistRole::ARTIST_ROLE_CONDUCTOR => "Дирижёр",
            ArtistRole::ARTIST_ROLE_ORCHESTRA => "Оркестр",
            ArtistRole::ARTIST_ROLE_REMIXER => "Ремикс",
            ArtistRole::ARTIST_ROLE_FEATURED_ARTIST => "Приглашённый исполнитель",
            ArtistRole::ARTIST_ROLE_MAIN_ARTIST => "Исполнитель",
            _ => continue,
        };
        crate::details::add_credit(&mut rows, role, &artist.name);
    }
    Ok(rows)
}

#[cfg(test)]
mod dj_tests {
    use super::*;

    #[test]
    fn mix_uses_only_new_playable_spotify_tracks() {
        let track = |id: &str, source, kind| Track {
            id: id.into(),
            source,
            title: String::new(),
            artist: String::new(),
            url: format!("spotify:{kind}:{id}"),
            art: None,
            duration: 0.0,
        };
        let queued = track("4cOdK2wGLETKBW3PvgPWqT", Source::Spotify, "track");
        let playable = track("3dpz5MgmF2JfHS4cStKMkF", Source::Spotify, "track");
        let wrong_source = track(&playable.id, Source::Yandex, "track");
        let album = track("2noRn2Aes5aoNVsU6iWThc", Source::Spotify, "album");
        let pool = vec![queued.clone(), wrong_source, album, playable.clone(), playable.clone()];
        assert_eq!(mix_tracks(pool, &[queued]), vec![playable]);
    }

    /// Fetches the next DJ batch or verifies the fallback with saved Spotify likes.
    #[test]
    #[ignore = "network and Spotify account"]
    fn live_dj() {
        if let Some((next, first)) = super::dj(None).unwrap() {
            assert!(!first.is_empty());
            if !next.is_empty() {
                let _ = super::dj(Some(&next)).unwrap();
            }
            println!("Spotify DJ returned tracks");
        } else {
            assert!(!super::fallback_mix(Vec::new(), &[]).is_empty());
            println!("Spotify DJ unavailable; fallback returned tracks");
        }
    }
}
