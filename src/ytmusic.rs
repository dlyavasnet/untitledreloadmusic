//! YouTube Music: search through the site's own interface, which answers in
//! about half a second, and audio addresses from yt-dlp, remembered for a while.

use crate::{
    http::{self, Result, list, text},
    model::{Collection, Source, Track},
    tools,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    process::Stdio,
    sync::{Arc, LazyLock, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const NAME: &str = "YT Music";
/// The «songs» tab of the search.
/// The «artists» tab of the search.
const ARTISTS: &str = "EgWKAQIgAWoKEAkQBRAKEAMQBA%3D%3D";
const SONGS: &str = "EgWKAQIIAWoKEAkQBRAKEAMQBA%3D%3D";
/// Audio addresses stay valid for hours; ask again well before that.
const FRESH: Duration = Duration::from_secs(20 * 60);

pub fn search(query: &str) -> Result<Vec<Track>> {
    let body = json!({
        "context": { "client": { "clientName": "WEB_REMIX", "clientVersion": "1.20260101.01.00", "hl": "ru" } },
        "query": query,
        "params": SONGS,
    });
    let res = http::agent()
        .post("https://music.youtube.com/youtubei/v1/search?prettyPrint=false")
        .header("Origin", "https://music.youtube.com")
        .send_json(body);
    let found = http::json(res, NAME)?;
    let mut rows = Vec::new();
    collect(&found, &mut rows);
    Ok(rows.into_iter().filter_map(track).collect())
}

pub fn search_collections(query: &str, artists: bool) -> Result<Vec<Collection>> {
    const ALBUMS: &str = "EgWKAQIYAWoKEAkQBRAKEAMQBA%3D%3D";
    let found = post("search", json!({ "query": query, "params": if artists { ARTISTS } else { ALBUMS } }))?;
    let mut rows = Vec::new();
    collect(&found, &mut rows);
    Ok(rows.into_iter().filter_map(|row| {
        let id = row["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str()?;
        if artists && !id.starts_with("UC") || !artists && !id.starts_with("MPRE") {
            return None;
        }
        let kind = if artists { "artist" } else { "album" };
        let mut c = Collection::new(Source::YouTube, format!("{kind}:{id}"), column(row, 0));
        c.art = picture(&row["thumbnail"]);
        if !artists { c.subtitle = column(row, 1); }
        Some(c)
    }).collect())
}

fn post(path: &str, body: Value) -> Result<Value> {
    let mut body = body;
    body["context"] = json!({ "client": { "clientName": "WEB_REMIX", "clientVersion": "1.20260101.01.00", "hl": "en" } });
    let res = http::agent()
        .post(format!("https://music.youtube.com/youtubei/v1/{path}?prettyPrint=false"))
        .header("Origin", "https://music.youtube.com")
        .send_json(body);
    http::json(res, NAME)
}

fn first<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(map) => map.get(key).or_else(|| map.values().find_map(|v| first(v, key))),
        Value::Array(items) => items.iter().find_map(|v| first(v, key)),
        _ => None,
    }
}

fn songs(v: &Value, artist: &str) -> Vec<Track> {
    let mut rows = Vec::new();
    collect(v, &mut rows);
    let mut tracks: Vec<Track> = rows.into_iter().filter_map(track).collect();
    for t in &mut tracks {
        if t.artist.is_empty() {
            t.artist = artist.to_string();
        }
    }
    tracks
}

/// The full list behind the top songs of a channel page, with its rows.
fn all_songs(page: &Value) -> Option<Value> {
    let browse = &first(page, "musicShelfRenderer")?["bottomEndpoint"]["browseEndpoint"];
    browse["browseId"].as_str()?;
    post("browse", browse_body(browse)).ok()
}

fn browse_body(endpoint: &Value) -> Value {
    let mut body = json!({ "browseId": endpoint["browseId"] });
    if endpoint["params"].is_string() {
        body["params"] = endpoint["params"].clone();
    }
    body
}

fn picture(v: &Value) -> Option<String> {
    let found = first(v, "thumbnails")?;
    list(found).last().map(|t| text(&t["url"]))
}

fn runs(v: &Value) -> String {
    list(&v["runs"]).iter().map(|r| text(&r["text"])).collect()
}

/// The artist card: monthly audience and the top songs of the channel.
pub fn artist(name: &str) -> Result<crate::artist::Side> {
    let found = post("search", json!({ "query": name, "params": ARTISTS }))?;
    let mut rows = Vec::new();
    collect(&found, &mut rows);
    let row = rows
        .into_iter()
        .find(|r| crate::artist::same(&column(r, 0), name) && r["navigationEndpoint"]["browseEndpoint"].is_object())
        .ok_or(format!("{NAME}: артиста нет"))?;
    let key = text(&row["navigationEndpoint"]["browseEndpoint"]["browseId"]);
    let page = post("browse", json!({ "browseId": key }))?;
    let full = all_songs(&page);
    let shelf = full.as_ref().or_else(|| first(&page, "musicShelfRenderer"));
    let mut tracks = shelf.map(|v| songs(v, &column(row, 0))).unwrap_or_default();
    tracks.truncate(10);
    let mut releases = Vec::new();
    tiles(&page, &mut releases);
    let covers = releases.into_iter().filter(|release| {
        release["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str()
            .is_some_and(|id| id.starts_with("MPRE"))
    }).filter_map(|release| picture(&release["thumbnailRenderer"])).collect::<Vec<_>>();
    let is_portrait = |url: &String| !tracks.iter().filter_map(|track| track.art.as_deref())
        .chain(covers.iter().map(String::as_str))
        .any(|cover| crate::artist::same_image(cover, url));
    let portrait = first(&page["header"], "thumbnail").and_then(picture).filter(is_portrait)
        .or_else(|| picture(&row["thumbnail"]).filter(is_portrait));
    Ok(crate::artist::Side {
        name: column(row, 0),
        art: portrait,
        fallback_art: None,
        banner: None,
        stat: crate::artist::count(&column(row, 1)).map(|n| (n, crate::artist::MONTHLY)),
        tracks,
        key,
    })
}

/// The tiles of a shelf or a grid: albums and singles with their year.
fn tiles<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(map) => match map.get("musicTwoRowItemRenderer") {
            Some(tile) => out.push(tile),
            None => map.values().for_each(|v| tiles(v, out)),
        },
        Value::Array(items) => items.iter().for_each(|v| tiles(v, out)),
        _ => {}
    }
}

fn shelves<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(map) => match map.get("musicCarouselShelfRenderer") {
            Some(shelf) => out.push(shelf),
            None => map.values().for_each(|v| shelves(v, out)),
        },
        Value::Array(items) => items.iter().for_each(|v| shelves(v, out)),
        _ => {}
    }
}

pub fn catalog(channel: &str) -> Result<crate::artist::Catalog> {
    use crate::artist::{Catalog, Item, Record, Release};
    let page = post("browse", json!({ "browseId": channel }))?;
    let artist = runs(first(&page, "title").unwrap_or(&Value::Null));
    let mut albums: Vec<Record> = Vec::new();
    let mut found = Vec::new();
    shelves(&page, &mut found);
    for shelf in found {
        let header = &shelf["header"]["musicCarouselShelfBasicHeaderRenderer"];
        let title = runs(&header["title"]);
        if title != "Albums" && title != "Singles & EPs" && title != "Singles" {
            continue;
        }
        // The page does not say how long a release is: the shelf has to do.
        let size = if title == "Albums" { 2 } else { 1 };
        let more = &header["moreContentButton"]["buttonRenderer"]["navigationEndpoint"]["browseEndpoint"];
        let grid = more["browseId"].as_str().and_then(|_| post("browse", browse_body(more)).ok());
        let mut list_of = Vec::new();
        tiles(grid.as_ref().unwrap_or(shelf), &mut list_of);
        for tile in list_of {
            let id = text(&tile["navigationEndpoint"]["browseEndpoint"]["browseId"]);
            if !id.starts_with("MPRE") {
                continue;
            }
            let year = runs(&tile["subtitle"])
                .split('•')
                .map(str::trim)
                .find(|p| p.len() == 4 && p.chars().all(|c| c.is_ascii_digit()))
                .unwrap_or_default()
                .to_string();
            let mut c = Collection::new(Source::YouTube, format!("album:{id}"), runs(&tile["title"]));
            c.art = picture(&tile["thumbnailRenderer"]);
            albums.push(Record {
                collection: c,
                release: Release { date: year, ..Default::default() },
                songs: Vec::new(),
                size,
            });
        }
    }
    let full = all_songs(&page);
    let shelf = full.as_ref().or_else(|| first(&page, "musicShelfRenderer"));
    let mut rows = Vec::new();
    if let Some(shelf) = shelf {
        collect(shelf, &mut rows);
    }
    let mut on: Vec<(String, String)> = Vec::new();
    let tracks: Vec<Item> = rows
        .into_iter()
        .filter_map(|row| {
            let mut t = track(row)?;
            if t.artist.is_empty() {
                t.artist = artist.clone();
            }
            // The year is known where the row names one of the albums.
            let release = (1..4)
                .find_map(|i| {
                    let name = column(row, i);
                    let found = albums.iter().find(|a| a.collection.title == name)?;
                    on.push((found.collection.id.clone(), t.id.clone()));
                    Some(found.release.clone())
                })
                .unwrap_or_default();
            Some(Item { track: t, release })
        })
        .collect();
    for (album, song) in on {
        if let Some(a) = albums.iter_mut().find(|a| a.collection.id == album) {
            a.songs.push(song);
        }
    }
    Ok(Catalog { tracks, albums })
}

/// The songs of an album page.
pub fn album(id: &str) -> Result<Vec<Track>> {
    let page = post("browse", json!({ "browseId": id }))?;
    let header = first(&page, "musicResponsiveHeaderRenderer").unwrap_or(&Value::Null);
    let artist = runs(&header["straplineTextOne"]);
    let art = picture(&header["thumbnail"]);
    let mut rows = Vec::new();
    collect(&page, &mut rows);
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let mut t = track(row)?;
            // Album rows carry no cover, no artist of their own and the length aside.
            if t.artist.is_empty() || t.artist.contains("plays") {
                t.artist = artist.clone();
            }
            if t.art.is_none() {
                t.art = art.clone();
            }
            if t.duration <= 0.0 {
                let fixed = &row["fixedColumns"][0]["musicResponsiveListItemFixedColumnRenderer"]["text"];
                t.duration = seconds(&runs(fixed)).unwrap_or(0.0);
            }
            Some(t)
        })
        .collect())
}

fn collect<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(map) => match map.get("musicResponsiveListItemRenderer") {
            Some(row) => out.push(row),
            None => map.values().for_each(|v| collect(v, out)),
        },
        Value::Array(items) => items.iter().for_each(|v| collect(v, out)),
        _ => {}
    }
}

fn column(row: &Value, i: usize) -> String {
    list(&row["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"])
        .iter()
        .map(|r| text(&r["text"]))
        .collect()
}

/// «3:25» or «1:02:03» in seconds.
fn seconds(stamp: &str) -> Option<f64> {
    stamp.contains(':').then_some(())?;
    stamp.split(':').try_fold(0.0, |sum, part| Some(sum * 60.0 + part.trim().parse::<f64>().ok()?))
}

fn track(row: &Value) -> Option<Track> {
    let id = row["playlistItemData"]["videoId"].as_str()?.to_string();
    let title = column(row, 0);
    // «Artist • Album • 3:25»
    let second = column(row, 1);
    let parts: Vec<&str> = second.split('•').map(str::trim).collect();
    let art = list(&row["thumbnail"]["musicThumbnailRenderer"]["thumbnail"]["thumbnails"])
        .last()
        .map(|t| text(&t["url"]).replace("w120-h120", "w480-h480"));
    Some(Track {
        source: Source::YouTube,
        url: format!("https://music.youtube.com/watch?v={id}"),
        id,
        artist: parts.first().copied().unwrap_or_default().to_string(),
        duration: parts.last().copied().and_then(seconds).unwrap_or(0.0),
        title,
        art,
    })
}

#[derive(Clone)]
pub struct Audio {
    pub url: String,
    pub user_agent: Option<String>,
    pub referrer: Option<String>,
}

impl Audio {
    fn valid(&self, now: u64) -> bool {
        url::Url::parse(&self.url).ok().and_then(|url| {
            url.query_pairs().find(|(key, _)| key == "expire")?.1.parse::<u64>().ok()
        }).is_none_or(|expires| expires > now + 60)
    }
}

#[derive(Default)]
struct CachedAudio {
    audio: Option<(Instant, Audio)>,
    prefetch: Option<Instant>,
}

impl CachedAudio {
    fn fresh(&self) -> Option<Audio> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        self.audio.as_ref().filter(|(at, audio)| at.elapsed() < FRESH && audio.valid(now))
            .map(|(_, audio)| audio.clone())
    }
}

type Lookup = Arc<Mutex<CachedAudio>>;
static STREAMS: LazyLock<Mutex<HashMap<String, Lookup>>> = LazyLock::new(Default::default);

fn entry(page: &str) -> Lookup {
    let mut streams = STREAMS.lock().unwrap();
    if streams.len() >= 128 && !streams.contains_key(page) {
        streams.retain(|_, entry| Arc::strong_count(entry) > 1);
    }
    streams.entry(page.to_string()).or_default().clone()
}

pub fn audio(page: &str, retry: bool) -> Result<Audio> {
    let entry = entry(page);
    let mut cache = entry.lock().unwrap();
    if !retry {
        if let Some(audio) = cache.fresh() {
            return Ok(audio);
        }
    }
    cache.audio = None;
    let audio = lookup(page, retry)?;
    cache.audio = Some((Instant::now(), audio.clone()));
    Ok(audio)
}

#[cfg(test)]
pub fn stream(page: &str) -> Result<String> {
    audio(page, false).or_else(|_| audio(page, true)).map(|audio| audio.url)
}

#[cfg(test)]
pub fn remember_test_audio(page: &str, url: String) {
    entry(page).lock().unwrap().audio = Some((Instant::now(), Audio { url, user_agent: None, referrer: None }));
}

fn lookup(page: &str, checked: bool) -> Result<Audio> {
    let bin = tools::need("yt-dlp")?;
    let retry_page = checked.then(|| youtube_watch_page(page)).flatten();
    let mut command = tools::media_command(bin);
    command.env("PATH", tools::path_env())
        .args(["-f", "bestaudio/best", "--no-playlist", "--no-progress"])
        .arg(if checked { "--check-formats" } else { "--no-check-formats" });
    if let Some(deno) = tools::find("deno") {
        command.arg("--js-runtimes").arg(format!("deno:{}", deno.display()));
    }
    let retries = if checked { "1" } else { "0" };
    let mut child = command
        .args(["--socket-timeout", "5", "--retries", retries, "--extractor-retries", retries,
            "--print", "%(.{url,http_headers})j", "--", retry_page.as_deref().unwrap_or(page)])
        .stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(match checked {
        // The first start on Windows waits for the antivirus.
        _ if cfg!(windows) => 40,
        true => 22,
        false => 12,
    });
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{NAME}: истекло время получения потока"));
        }
        thread::sleep(Duration::from_millis(30));
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let error = String::from_utf8_lossy(&out.stderr).to_lowercase();
        return Err(if error.contains("drm protected") {
            format!("{NAME}: видео защищено DRM")
        } else if error.contains("sign in") || error.contains("not a bot") {
            format!("{NAME}: YouTube требует вход или подтверждение доступа к видео")
        } else if error.contains("challenge solving failed") {
            format!("{NAME}: yt-dlp не получил доступный формат после проверки YouTube")
        } else {
            format!("{NAME}: не удалось получить доступный аудиопоток")
        });
    }
    let value: Value = serde_json::from_slice(&out.stdout)
        .map_err(|_| format!("{NAME}: не удалось прочитать адрес аудио"))?;
    let url = value["url"].as_str().filter(|url| url.starts_with("https://"))
        .ok_or(format!("{NAME}: нет открытого потока"))?;
    Ok(Audio {
        url: url.into(),
        user_agent: value["http_headers"]["User-Agent"].as_str().map(str::to_owned),
        referrer: value["http_headers"]["Referer"].as_str().map(str::to_owned),
    })
}

fn youtube_watch_page(page: &str) -> Option<String> {
    let mut url = url::Url::parse(page).ok()?;
    if url.host_str() != Some("music.youtube.com") || url.path() != "/watch" {
        return None;
    }
    url.set_host(Some("www.youtube.com")).ok()?;
    Some(url.into())
}

/// Looks the address up ahead of time.
pub fn prepare(track: &Track) {
    if track.source != Source::YouTube {
        return;
    }
    let cached = entry(&track.url);
    let Ok(mut cache) = cached.try_lock() else { return };
    if cache.fresh().is_some() || cache.prefetch.is_some_and(|at| at.elapsed() < Duration::from_secs(45)) {
        return;
    }
    cache.prefetch = Some(Instant::now());
    drop(cache);
    let page = track.url.clone();
    thread::spawn(move || {
        let _keep_entry = cached;
        let _ = audio(&page, false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_preserves_the_video_id_on_the_standard_youtube_page() {
        let music = "https://music.youtube.com/watch?v=aqz-KE-bpKQ";
        assert_eq!(youtube_watch_page(music).as_deref(), Some("https://www.youtube.com/watch?v=aqz-KE-bpKQ"));
        assert_eq!(youtube_watch_page("https://music.youtube.com/playlist?list=x"), None);
    }

    #[test]
    fn signed_audio_expires_before_the_server_deadline() {
        let audio = Audio { url: "https://example.com/song?expire=180".into(), user_agent: None, referrer: None };
        assert!(audio.valid(119));
        assert!(!audio.valid(120));
    }

    #[test]
    fn durations() {
        assert_eq!(seconds("3:25"), Some(205.0));
        assert_eq!(seconds("1:00:01"), Some(3601.0));
        assert_eq!(seconds("Evolve"), None);
    }

    #[test]
    #[ignore = "network"]
    fn live_ytmusic() {
        let started = Instant::now();
        let found = search("imagine dragons believer").unwrap();
        println!("PROBE search {} in {:?}: {:?}", found.len(), started.elapsed(), found.first().map(|t| (&t.artist, t.duration, t.art.is_some())));
        let started = Instant::now();
        assert!(stream(&found[0].url).is_ok());
        println!("PROBE stream in {:?}", started.elapsed());
    }
}
