//! Yandex Music, with the signed in user's own account and subscription.

use crate::{
    http::{self, Result, list, text},
    model::{Collection, Source, Track},
};
use serde_json::{Value, json};
use std::{sync::{Arc, mpsc}, thread, time::Instant};

const NAME: &str = "Яндекс Музыка";
const API: &str = "https://api.music.yandex.net";

fn get(url: &str, token: &str) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
    let req = http::agent().get(url);
    if token.is_empty() { req } else { req.header("Authorization", format!("OAuth {}", token.trim())) }
}

fn call(path: &str, token: &str) -> Result<Value> {
    Ok(http::json(get(&format!("{API}{path}"), token).call(), NAME)?["result"].take())
}

fn cover(uri: &Value) -> Option<String> {
    uri.as_str().map(|c| format!("https://{}", c.replace("%%", "400x400")))
}

fn names(artists: &Value) -> String {
    list(artists).iter().map(|a| text(&a["name"])).collect::<Vec<_>>().join(", ")
}

fn track(t: &Value) -> Track {
    Track {
        source: Source::Yandex,
        id: text(&t["id"]),
        title: text(&t["title"]),
        artist: names(&t["artists"]),
        duration: t["durationMs"].as_f64().unwrap_or(0.0) / 1000.0,
        art: cover(&t["coverUri"]),
        url: String::new(),
    }
}

/// The plain text of a track's lyrics, if the service has it.
fn words(id: &str, token: &str) -> Option<String> {
    let found = call(&format!("/tracks/{id}/supplement"), token).ok()?;
    found["lyrics"]["fullLyrics"].as_str().map(str::to_string).filter(|t| !t.trim().is_empty())
}

/// Lyrics without timing for a track of any service: Yandex tracks by id,
/// others by finding the same title and artist here.
pub fn lyrics(track: &Track, token: &str) -> Option<String> {
    require(token).ok()?;
    if track.source == Source::Yandex {
        return words(&track.id, token);
    }
    let plain = |s: &str| s.to_lowercase().replace('ё', "е").chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let artist = plain(track.artist.split(',').next().unwrap_or_default());
    let title = plain(&track.title);
    let found = search(&format!("{} {}", track.artist, track.title), token).ok()?;
    let same = found.iter().find(|f| {
        plain(&f.title) == title
            && plain(&f.artist).contains(&artist)
            && (track.duration <= 0.0 || (f.duration - track.duration).abs() <= 6.0)
    })?;
    words(&same.id, token)
}

/// The artist card: listeners of the last month and the most played tracks.
pub fn artist(name: &str, token: &str) -> Result<crate::artist::Side> {
    let req = get(&format!("{API}/search"), token).query("text", name).query("type", "artist").query("page", "0");
    let json = http::json(req.call(), NAME)?;
    let found = list(&json["result"]["artists"]["results"])
        .iter()
        .find(|a| crate::artist::same(&text(&a["name"]), name))
        .ok_or(format!("{NAME}: артиста нет"))?;
    let key = text(&found["id"]);
    let info = call(&format!("/artists/{key}/brief-info"), token).unwrap_or_default();
    let (art, fallback_art) = artist_portraits(found, &info);
    Ok(crate::artist::Side {
        name: text(&found["name"]),
        art,
        fallback_art,
        banner: None,
        stat: info["stats"]["lastMonthListeners"].as_u64().map(|n| (n, crate::artist::MONTHLY)),
        tracks: list(&info["popularTracks"]).iter().take(10).map(track).collect(),
        key,
    })
}

fn artist_portraits(found: &Value, info: &Value) -> (Option<String>, Option<String>) {
    let profile = &info["artist"];
    let candidates = [&profile["cover"], &found["cover"]].into_iter().chain(list(&info["allCovers"]));
    let album_art = list(&info["popularTracks"]).iter()
        .flat_map(|t| std::iter::once(&t["coverUri"]).chain(list(&t["albums"]).iter().map(|album| &album["coverUri"])))
        .filter_map(Value::as_str).collect::<Vec<_>>();
    let portrait = candidates.clone().filter(|image| image["type"] == "from-artist-photos")
        .map(|image| &image["uri"])
        .filter(|uri| uri.as_str().is_some_and(|uri| {
            !album_art.iter().any(|album| crate::artist::same_image(album, uri))
        }))
        .find_map(cover);
    let fallback = candidates.filter_map(|image| cover(&image["uri"]))
        .chain([cover(&profile["ogImage"]), cover(&found["ogImage"])].into_iter().flatten())
        .find(|url| portrait.as_ref().is_none_or(|photo| !crate::artist::same_image(photo, url)));
    (portrait, fallback)
}

fn release(album: &Value) -> crate::artist::Release {
    let mut date: String = text(&album["releaseDate"]).chars().take(10).collect();
    if date.is_empty() {
        date = text(&album["year"]);
    }
    let labels: Vec<String> = list(&album["labels"])
        .iter()
        .map(|l| if l.is_object() { text(&l["name"]) } else { text(l) })
        .collect();
    crate::artist::Release { date, label: labels.join(", "), about: String::new() }
}

pub fn release_of(track: &str, token: &str) -> Result<crate::artist::Release> {
    let info = track_info(track, token)?;
    let mut found = release(&info["albums"][0]);
    // The short album entry of a track may leave the labels out.
    if found.label.is_empty() {
        let id = text(&info["albums"][0]["id"]);
        if !id.is_empty() {
            found.label = release(&call(&format!("/albums/{id}"), token)?).label;
        }
    }
    Ok(found)
}

pub fn catalog(artist: &str, token: &str) -> Result<crate::artist::Catalog> {
    let found = call(&format!("/artists/{artist}/tracks?page=0&page-size=300"), token)?;
    let found_tracks = found["tracks"].clone();
    let tracks = list(&found_tracks)
        .iter()
        .map(|t| crate::artist::Item { track: track(t), release: release(&t["albums"][0]) })
        .collect();
    let found = call(&format!("/artists/{artist}/direct-albums?page=0&page-size=100&sort-by=year"), token)?;
    let albums = list(&found["albums"])
        .iter()
        .map(|a| {
            let mut c = Collection::new(Source::Yandex, format!("album:{}", text(&a["id"])), text(&a["title"]));
            c.art = cover(&a["coverUri"]);
            let id = text(&a["id"]);
            let songs = list(&found_tracks)
                .iter()
                .filter(|t| list(&t["albums"]).iter().any(|of| text(&of["id"]) == id))
                .map(|t| text(&t["id"]))
                .collect();
            let size = a["trackCount"].as_u64().unwrap_or(2) as usize;
            crate::artist::Record { collection: c, release: release(a), songs, size }
        })
        .collect();
    Ok(crate::artist::Catalog { tracks, albums })
}

pub fn similar(track: &str, token: &str) -> Result<Vec<Track>> {
    let found = call(&format!("/tracks/{track}/similar"), token)?;
    Ok(list(&found["similarTracks"]).iter().map(self::track).collect())
}

pub fn search(query: &str, token: &str) -> Result<Vec<Track>> {
    let req = get(&format!("{API}/search"), token)
        .query("text", query)
        .query("type", "track")
        .query("page", "0");
    let json = http::json(req.call(), NAME)?;
    Ok(list(&json["result"]["tracks"]["results"]).iter().map(track).collect())
}

pub fn search_collections(query: &str, token: &str, artists: bool) -> Result<Vec<Collection>> {
    let (kind, group) = if artists { ("artist", "artists") } else { ("album", "albums") };
    let req = get(&format!("{API}/search"), token)
        .query("text", query).query("type", kind).query("page", "0");
    let found = http::json(req.call(), NAME)?;
    Ok(list(&found["result"][group]["results"]).iter().filter_map(|item| {
        let id = text(&item["id"]);
        if id.is_empty() { return None; }
        let mut c = Collection::new(Source::Yandex, format!("{kind}:{id}"),
            text(&item[if artists { "name" } else { "title" }]));
        if artists {
            c.art = artist_portraits(item, &Value::Null).0;
        } else {
            c.art = cover(&item["coverUri"]);
            c.subtitle = names(&item["artists"]);
        }
        Some(c)
    }).collect())
}

fn require(token: &str) -> Result<()> {
    if token.trim().is_empty() { Err("Войдите в Яндекс Музыку".into()) } else { Ok(()) }
}

fn uid(token: &str) -> Result<String> {
    require(token)?;
    let uid = text(&call("/account/status", token)?["account"]["uid"]);
    if uid.is_empty() { Err("Яндекс Музыка: вход устарел, войдите заново".into()) } else { Ok(uid) }
}

pub fn set_like(track: &Track, token: &str, liked: bool) -> Result<()> {
    let uid = uid(token)?;
    let action = if liked { "add-multiple" } else { "remove" };
    let response = http::agent().post(format!("{API}/users/{uid}/likes/tracks/{action}"))
        .header("Authorization", format!("OAuth {}", token.trim()))
        .send_form([("track-ids", track.id.as_str())]);
    let result = http::json(response, NAME)?;
    if result["result"]["revision"].is_number() || result["result"]["revision"].is_string() {
        Ok(())
    } else {
        Err(format!("{NAME}: сервис не подтвердил изменение лайка"))
    }
}

/// Short entries (`{id, albumId}`) turned into full tracks.
fn resolve(ids: Vec<String>, token: &str) -> Result<Vec<Track>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let res = http::agent()
        .post(format!("{API}/tracks"))
        .header("Authorization", format!("OAuth {}", token.trim()))
        .send_form([("track-ids", ids.join(",").as_str())]);
    Ok(list(&http::json(res, NAME)?["result"]).iter().map(track).collect())
}

pub fn library(token: &str) -> Result<Vec<Collection>> {
    let uid = uid(token)?;
    let mut out = vec![Collection::new(Source::Yandex, "likes", "Мне нравится")];
    for p in list(&call(&format!("/users/{uid}/playlists/list"), token)?) {
        let mut c = Collection::new(Source::Yandex, format!("{uid}:{}", text(&p["kind"])), text(&p["title"]));
        c.subtitle = format!("Треков: {}", text(&p["trackCount"]));
        c.art = cover(&p["cover"]["uri"]).or_else(|| cover(&p["cover"]["itemsUri"][0]));
        out.push(c);
    }
    Ok(out)
}

pub fn tracks(id: &str, token: &str) -> Result<Vec<Track>> {
    if let Some(album) = id.strip_prefix("album:") {
        let found = call(&format!("/albums/{album}/with-tracks"), token)?;
        return Ok(list(&found["volumes"]).iter().flat_map(|v| list(v)).map(track).collect());
    }
    if id == "chart" {
        let chart = call("/landing3/chart", token)?;
        return Ok(list(&chart["chart"]["tracks"]).iter().map(|e| track(&e["track"])).collect());
    }
    if id == "likes" {
        let uid = uid(token)?;
        let likes = call(&format!("/users/{uid}/likes/tracks"), token)?;
        let ids: Vec<String> = list(&likes["library"]["tracks"])
            .iter()
            .map(|t| match text(&t["albumId"]) {
                album if album.is_empty() => text(&t["id"]),
                album => format!("{}:{album}", text(&t["id"])),
            })
            .collect();
        let mut tracks = Vec::new();
        for part in ids.chunks(300) {
            tracks.extend(resolve(part.to_vec(), token)?);
        }
        return Ok(tracks);
    }
    require(token)?;
    let (uid, kind) = id.split_once(':').ok_or("Яндекс Музыка: неизвестный плейлист")?;
    let playlist = call(&format!("/users/{uid}/playlists/{kind}"), token)?;
    Ok(list(&playlist["tracks"]).iter().map(|e| track(&e["track"])).collect())
}

/// One batch of «Моя волна»: the batch id (for feedback) and its tracks.
pub fn wave(token: &str, after: Option<&str>) -> Result<(String, Vec<Track>)> {
    require(token)?;
    let mut req = get(&format!("{API}/rotor/station/user:onyourwave/tracks"), token).query("settings2", "true");
    if let Some(id) = after {
        req = req.query("queue", id);
    }
    let json = http::json(req.call(), NAME)?;
    let result = &json["result"];
    let tracks = list(&result["sequence"]).iter().map(|e| &e["track"])
        .filter(|t| t["available"] != false || t["availableForPremiumUsers"] == true)
        .map(track).filter(|t| !t.id.is_empty()).collect();
    Ok((text(&result["batchId"]), tracks))
}

/// Tells the wave what was played or skipped, so it adapts.
pub fn feedback(token: &str, batch: &str, kind: &str, track_id: &str, played: f64) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let mut body = json!({ "type": kind, "timestamp": now, "from": "web-home-rup-radio-default" });
    if !track_id.is_empty() {
        body["trackId"] = json!(track_id);
        if kind != "trackStarted" {
            body["totalPlayedSeconds"] = json!(played);
        }
    }
    let _ = http::agent()
        .post(format!("{API}/rotor/station/user:onyourwave/feedback?batch-id={batch}"))
        .header("Authorization", format!("OAuth {}", token.trim()))
        .send_json(body);
}

#[derive(Clone)]
pub struct Listening {
    track: Arc<str>,
    token: Arc<str>,
    started: time::OffsetDateTime,
    stream: Option<Arc<str>>,
    previous: Option<(Instant, f64)>,
    played: f64,
    position: f64,
}

impl Listening {
    pub fn new(track: &str, token: &str) -> Self {
        Self {
            track: track.into(), token: token.into(), started: time::OffsetDateTime::now_utc(),
            stream: None, previous: None, played: 0.0, position: 0.0,
        }
    }

    pub fn set_stream(&mut self, stream: &str) {
        self.stream = Some(stream.into());
    }

    pub fn is_stream(&self, stream: Option<&str>) -> bool {
        stream.is_some() && self.stream.as_deref() == stream
    }

    pub fn discontinuity(&mut self) {
        self.previous = None;
    }

    pub fn sample(&mut self, now: Instant, position: f64) {
        if let Some((then, previous)) = self.previous.replace((now, position)) {
            let advance = position - previous;
            if advance > 0.0 && advance <= now.duration_since(then).as_secs_f64() + 0.12 {
                self.played += advance;
                self.position = position;
            }
        }
    }

    pub fn submit(self) -> Option<mpsc::Receiver<()>> {
        if self.played < 1.0 {
            return None;
        }
        let (send, received) = mpsc::channel();
        thread::spawn(move || {
            let _ = self.report();
            let _ = send.send(());
        });
        Some(received)
    }

    fn report(self) -> Result<()> {
        let uid = uid(&self.token)?;
        let track = track_info(&self.track, &self.token)?;
        let album = text(&track["albums"][0]["id"]);
        let duration = track["durationMs"].as_f64().unwrap_or_default() / 1000.0;
        let started = self.started.format(&time::format_description::well_known::Rfc3339)
            .map_err(|error| error.to_string())?;
        let play_id = self.started.unix_timestamp_nanos().to_string();
        let played = self.played.min(if duration > 0.0 { duration } else { self.played });
        let params = [
            ("track-id", self.track.as_ref()), ("album-id", &album), ("uid", &uid),
            ("timestamp", &started), ("play-id", &play_id), ("from", "untitled"), ("from-cache", "False"),
            ("track-length-seconds", &duration.to_string()), ("total-played-seconds", &played.to_string()),
            ("end-position-seconds", &self.position.to_string()),
        ];
        let response = http::agent().post(format!("{API}/play-audio"))
            .header("Authorization", format!("OAuth {}", self.token))
            .send_form(params);
        http::checked(response, NAME).map(|_| ())
    }
}

/// Builds a direct MP3 link for a track.
pub fn stream(id: &str, token: &str) -> Result<String> {
    stream_variant(id, token, 0)
}

pub fn stream_variant(id: &str, token: &str, alternative: usize) -> Result<String> {
    require(token)?;
    let timeout = Some(std::time::Duration::from_secs(8));
    let url = format!("{API}/tracks/{id}/download-info");
    let info = http::json(get(&url, token).config().timeout_global(timeout).build().call(), NAME)?;
    let mut options = list(&info["result"])
        .iter()
        .filter(|i| i["codec"] == "mp3" && i["preview"] != true)
        .filter_map(|i| Some((i["bitrateInKbps"].as_u64().unwrap_or_default(), i["downloadInfoUrl"].as_str()?)))
        .collect::<Vec<_>>();
    options.sort_by_key(|(rate, _)| std::cmp::Reverse(*rate));
    let info_url = options.get(alternative).or_else(|| options.first()).map(|(_, url)| *url)
        .ok_or("Яндекс Музыка: полный трек недоступен (нужна подписка Плюс)")?;
    let mut response = http::checked(get(info_url, token).config().timeout_global(timeout).build().call(), NAME)?;
    let xml = response.body_mut().read_to_string().map_err(|e| format!("{NAME}: {e}"))?;
    link(&xml).ok_or_else(|| "Яндекс Музыка: неожиданный ответ сервера".into())
}

fn link(xml: &str) -> Option<String> {
    let tag = |name: &str| {
        let start = xml.find(&format!("<{name}>"))? + name.len() + 2;
        let end = start + xml[start..].find(&format!("</{name}>"))?;
        Some(&xml[start..end])
    };
    let (host, path, ts, s) = (tag("host")?, tag("path")?, tag("ts")?, tag("s")?);
    let sign = md5::compute(format!("{}{}{s}", crate::keys::YANDEX_SALT, path.strip_prefix('/')?));
    Some(format!("https://{host}/get-mp3/{sign:x}/{ts}{path}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn artist_photo_is_separate_from_yandex_release_fallback() {
        use super::*;
        let album = json!({"cover":{"type":"from-album-cover","uri":"avatars.yandex.net/get-music/cover/%%"}});
        let (portrait, fallback) = artist_portraits(&album, &Value::Null);
        assert!(portrait.is_none());
        assert_eq!(fallback.as_deref(), Some("https://avatars.yandex.net/get-music/cover/400x400"));

        let profile = json!({
            "artist":{"cover":{"type":"from-artist-photos","uri":"avatars.yandex.net/get-music/photo/%%"}},
            "popularTracks":[{"coverUri":"avatars.yandex.net/get-music/cover/200x200"}]
        });
        let (portrait, fallback) = artist_portraits(&album, &profile);
        assert_eq!(portrait.as_deref(), Some("https://avatars.yandex.net/get-music/photo/400x400"));
        assert!(fallback.is_some());

        let mislabeled = json!({
            "cover":{"type":"from-artist-photos","uri":"avatars.yandex.net/get-music/cover/%%"}
        });
        let info = json!({"popularTracks": profile["popularTracks"]});
        let (portrait, fallback) = artist_portraits(&mislabeled, &info);
        assert!(portrait.is_none() && fallback.is_some());
    }

    #[test]
    fn listening_only_counts_continuous_playback() {
        use super::*;
        use std::time::Duration;

        let start = Instant::now();
        let mut listening = Listening::new("10", "token");
        listening.set_stream("https://media.example/10");
        assert!(listening.is_stream(Some("https://media.example/10")));
        assert!(!listening.is_stream(Some("https://media.example/11")));
        listening.sample(start, 0.0);
        listening.sample(start + Duration::from_secs(2), 2.0);
        listening.sample(start + Duration::from_millis(2100), 120.0);
        listening.discontinuity();
        listening.sample(start + Duration::from_secs(60), 120.0);
        listening.sample(start + Duration::from_secs(61), 121.0);
        assert_eq!(listening.played, 3.0);
        assert_eq!(listening.position, 121.0);
    }

    #[test]
    fn link_is_signed() {
        let xml = "<d><host>h.net</host><path>/a/b</path><ts>12</ts><s>zz</s></d>";
        let sign = md5::compute(format!("{}a/bzz", crate::keys::YANDEX_SALT));
        assert_eq!(super::link(xml).unwrap(), format!("https://h.net/get-mp3/{sign:x}/12/a/b"));
    }
}

pub fn track_info(id: &str, token: &str) -> Result<Value> {
    Ok(call(&format!("/tracks/{id}"), token)?[0].take())
}

pub fn track_credits(id: &str, token: &str) -> Result<Value> {
    call(&format!("/tracks/{id}/credits"), token)
}

#[cfg(test)]
mod lyrics_tests {
    use super::*;

    #[test]
    #[ignore = "network and cache"]
    fn live_lyrics() {
        let liked: std::collections::HashMap<Source, Vec<Track>> = crate::store::load_json("cache/liked.json");
        let token = crate::store::load_config().yandex_token;
        let found = liked[&Source::Yandex]
            .iter()
            .take(15)
            .filter(|t| lyrics(t, &token).is_some())
            .count();
        println!("PROBE text for {found} of 15");
    }
}
