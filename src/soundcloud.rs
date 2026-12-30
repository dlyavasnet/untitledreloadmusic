//! SoundCloud web API: personal library and the home selections.

use crate::{
    http::{self, Result, list, text},
    model::{Collection, Source, Track},
};
use serde_json::Value;
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const NAME: &str = "SoundCloud";
const API: &str = "https://api-v2.soundcloud.com";

/// The public web client id, read from the site's own scripts.
fn client_id() -> Result<String> {
    static CACHE: Mutex<Option<String>> = Mutex::new(None);
    if let Some(id) = CACHE.lock().unwrap().clone() {
        return Ok(id);
    }
    let fetch = |url: &str| {
        http::agent()
            .get(url)
            .call()
            .and_then(|mut r| r.body_mut().with_config().limit(20_000_000).read_to_string())
            .map_err(|e| format!("{NAME}: нет связи ({e})"))
    };
    let page = fetch("https://soundcloud.com/")?;
    let scripts: Vec<&str> = page
        .split('"')
        .filter(|s| s.starts_with("https://a-v2.sndcdn.com/assets/") && s.ends_with(".js"))
        .collect();
    for url in scripts.iter().rev() {
        if let Some(id) = find_client_id(&fetch(url)?) {
            *CACHE.lock().unwrap() = Some(id.clone());
            return Ok(id);
        }
    }
    Err("SoundCloud: не удалось получить ключ веб-клиента".into())
}

fn find_client_id(js: &str) -> Option<String> {
    js.split("client_id:\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .find(|id| id.len() == 32 && id.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(str::to_string)
}

fn call(path: &str, token: &str, query: &[(&str, &str)]) -> Result<Value> {
    let mut req = http::agent().get(format!("{API}{path}")).query("client_id", client_id()?);
    for (k, v) in query {
        req = req.query(*k, *v);
    }
    // The web API no longer takes the official sign-in token, and everything
    // it is used for (search, streams, curated lists) works without one.
    let _ = token;
    http::json(req.call(), NAME)
}

/// A direct audio address for a track page, asked for the way the web player
/// does it: two short requests instead of a yt-dlp run. Protected (DRM) and
/// preview-only tracks are left to the fallback.
pub fn stream(page: &str, token: &str) -> Result<String> {
    let t = call("/resolve", token, &[("url", page)])?;
    if t["policy"].as_str() == Some("SNIP") {
        return Err(format!("{NAME}: доступен только отрывок"));
    }
    let transcoding = pick(&t["media"]["transcodings"]).ok_or(format!("{NAME}: нет открытого потока"))?;
    let mut req = http::agent().get(transcoding).query("client_id", client_id()?);
    if let Some(auth) = t["track_authorization"].as_str() {
        req = req.query("track_authorization", auth);
    }
    let url = text(&http::json(req.call(), NAME)?["url"]);
    if url.is_empty() {
        return Err(format!("{NAME}: нет открытого потока"));
    }
    Ok(url)
}

pub fn account_stream(id: &str) -> Result<String> {
    if id.is_empty() || !id.bytes().all(|c| c.is_ascii_digit()) {
        return Err(format!("{NAME}: неизвестный идентификатор трека"));
    }
    let access = access()?;
    let authorization = format!("OAuth {access}");
    let agent = http::agent();
    let streams = agent.get(format!("{OFFICIAL}/tracks/soundcloud:tracks:{id}/streams"))
        .header("Authorization", &authorization)
        .config().timeout_global(Some(Duration::from_secs(4))).build().call();
    let streams = http::json(streams, NAME)?;
    let candidates = ["hls_aac_160_url", "hls_aac_96_url"];
    for key in candidates {
        let Some(address) = streams[key].as_str().and_then(|url| url::Url::parse(url).ok()) else { continue };
        if address.scheme() != "https" {
            continue;
        }
        if address.host_str() != Some("api.soundcloud.com") {
            return Ok(address.into());
        }
        // The API redirects to a signed media URL. mpv receives that URL and
        // has no access to the user's OAuth token.
        let response = agent.get(address.as_str()).header("Authorization", &authorization)
            .config().max_redirects(0).timeout_global(Some(Duration::from_secs(4))).build().call();
        if let Ok(response) = response {
            if response.status().is_redirection() {
                if let Some(location) = response.headers().get("Location").and_then(|h| h.to_str().ok())
                    .and_then(|path| address.join(path).ok())
                    .filter(|url| url.scheme() == "https" && url.host_str() != Some("api.soundcloud.com"))
                {
                    return Ok(location.into());
                }
            }
        }
    }
    Err(format!("{NAME}: нет полного потока для аккаунта"))
}

/// A whole file starts fastest; then AAC over HLS, then any plain HLS.
fn pick(transcodings: &Value) -> Option<&str> {
    transcodings
        .as_array()?
        .iter()
        .filter(|t| t["snipped"].as_bool() != Some(true))
        .filter_map(|t| {
            let rank = match t["format"]["protocol"].as_str()? {
                "progressive" => 0,
                "hls" if t["preset"].as_str().is_some_and(|p| p.starts_with("aac")) => 1,
                "hls" => 2,
                // Encrypted variants are not for third party players.
                _ => return None,
            };
            Some((rank, t["url"].as_str()?))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, url)| url)
}

/// The artist card. SoundCloud has no monthly audience: followers instead.
pub fn artist(name: &str) -> Result<crate::artist::Side> {
    let found = call("/search/users", "", &[("q", name), ("limit", "10")])?;
    let user = list(&found["collection"])
        .iter()
        .filter(|u| crate::artist::same(&text(&u["username"]), name))
        .max_by_key(|u| u["followers_count"].as_u64().unwrap_or(0))
        .ok_or(format!("{NAME}: артиста нет"))?;
    let key = text(&user["id"]);
    let top = call(&format!("/users/{key}/toptracks"), "", &[("limit", "20")])?;
    let mut played: Vec<&Value> = list(&top["collection"]).iter().collect();
    let portrait = art(&user["avatar_url"]).filter(|url| {
        let path = url.to_ascii_lowercase();
        !path.contains("default_avatar") && !path.contains("default-avatar")
            && !played.iter().filter_map(|track| art(&track["artwork_url"]))
                .any(|cover| crate::artist::same_image(&cover, url))
    });
    played.sort_by_key(|t| std::cmp::Reverse(t["playback_count"].as_u64()));
    let mut tracks: Vec<Track> = Vec::new();
    for t in played.into_iter().filter(|t| !preview(t)).filter_map(track) {
        if tracks.len() < 10 && !tracks.iter().any(|k| k.id == t.id) {
            tracks.push(t);
        }
    }
    Ok(crate::artist::Side {
        name: text(&user["username"]),
        art: portrait,
        fallback_art: None,
        banner: user["visuals"]["visuals"][0]["visual_url"].as_str().map(str::to_string),
        stat: user["followers_count"].as_u64().map(|n| (n, crate::artist::FOLLOWERS)),
        tracks,
        key,
    })
}

fn preview(t: &Value) -> bool {
    t["policy"].as_str() == Some("SNIP")
}

pub fn release(t: &Value) -> crate::artist::Release {
    let date = [&t["release_date"], &t["display_date"], &t["created_at"]]
        .into_iter()
        .find_map(|d| d.as_str().filter(|s| !s.is_empty()))
        .unwrap_or_default();
    crate::artist::Release {
        date: date.chars().take(10).collect(),
        label: String::new(),
        about: text(&t["description"]).trim().to_string(),
    }
}

pub fn catalog(user: &str) -> Result<crate::artist::Catalog> {
    let mut tracks = Vec::new();
    let path = format!("/users/{user}/tracks");
    let mut offset = String::new();
    for _ in 0..2 {
        let mut query = vec![("limit", "200"), ("linked_partitioning", "1")];
        if !offset.is_empty() {
            query.push(("offset", offset.as_str()));
        }
        let page = call(&path, "", &query)?;
        tracks.extend(
            list(&page["collection"])
                .iter()
                .filter(|t| !preview(t))
                .filter_map(|t| Some(crate::artist::Item { track: track(t)?, release: release(t) })),
        );
        // The next page is named by an offset in a full address; only that is taken.
        let next = text(&page["next_href"]);
        let Some(found) = next.split(['?', '&']).find_map(|p| p.strip_prefix("offset=")) else { break };
        offset = found.replace("%2C", ",").replace("%3A", ":");
    }
    let found = call(&format!("/users/{user}/albums"), "", &[("limit", "50")])?;
    let albums = list(&found["collection"])
        .iter()
        .filter_map(|p| {
            let songs: Vec<String> = list(&p["tracks"]).iter().map(|t| text(&t["id"])).collect();
            let size = p["track_count"].as_u64().map_or(songs.len(), |n| n as usize);
            Some(crate::artist::Record { collection: playlist(p)?, release: release(p), songs, size })
        })
        .collect();
    Ok(crate::artist::Catalog { tracks, albums })
}

pub fn related(id: &str) -> Result<Vec<Track>> {
    let found = call(&format!("/tracks/{id}/related"), "", &[("limit", "20")])?;
    Ok(list(&found["collection"]).iter().filter(|t| !preview(t)).filter_map(track).collect())
}

pub fn search(query: &str, token: &str) -> Result<Vec<Track>> {
    let found = call("/search/tracks", token, &[("q", query), ("limit", "25")])?;
    Ok(list(&found["collection"]).iter().filter_map(track).collect())
}

pub fn search_collections(query: &str, token: &str, artists: bool) -> Result<Vec<Collection>> {
    let params = [("q", query), ("limit", "25")];
    if artists {
        let found = call("/search/users", token, &params)?;
        return Ok(list(&found["collection"]).iter().filter_map(|user| {
            let id = text(&user["id"]);
            if id.is_empty() { return None; }
            let mut c = Collection::new(Source::SoundCloud, format!("artist:{id}"), user["username"].as_str()?);
            c.art = art(&user["avatar_url"]).filter(|url| !url.to_ascii_lowercase().contains("default_avatar")
                && !url.to_ascii_lowercase().contains("default-avatar"));
            Some(c)
        }).collect());
    }
    if let Ok(found) = call("/search/albums", token, &params) {
        return Ok(list(&found["collection"]).iter().filter_map(playlist).collect());
    }
    let found = call("/search/playlists", token, &params)?;
    Ok(list(&found["collection"]).iter()
        .filter(|item| item["is_album"].as_bool().unwrap_or(false)
            || matches!(item["set_type"].as_str(), Some("album" | "ep" | "single" | "compilation")))
        .filter_map(playlist).collect())
}

fn art(url: &Value) -> Option<String> {
    url.as_str().map(|u| u.replace("-large.", "-t300x300."))
}

fn track(t: &Value) -> Option<Track> {
    if t["title"].as_str().is_none() || t["permalink_url"].as_str().is_none() {
        return None;
    }
    let id = t["urn"].as_str().and_then(|urn| urn.strip_prefix("soundcloud:tracks:"))
        .filter(|id| !id.is_empty()).map(str::to_owned).unwrap_or_else(|| text(&t["id"]));
    if id.is_empty() {
        return None;
    }
    let artist = text(&t["metadata_artist"]);
    let artist = if artist.is_empty() { text(&t["publisher_metadata"]["artist"]) } else { artist };
    Some(Track {
        source: Source::SoundCloud,
        id,
        title: text(&t["title"]),
        artist: if artist.is_empty() { text(&t["user"]["username"]) } else { artist },
        duration: t["duration"].as_f64().unwrap_or(0.0) / 1000.0,
        art: art(&t["artwork_url"]).or_else(|| art(&t["user"]["avatar_url"])),
        url: text(&t["permalink_url"]),
    })
}

fn playlist(p: &Value) -> Option<Collection> {
    let id = match p["urn"].as_str() {
        Some(urn) if urn.contains("system-playlists") => format!("sys:{urn}"),
        _ => format!("pl:{}", p["id"].as_u64()?),
    };
    let mut c = Collection::new(Source::SoundCloud, id, text(&p["title"]));
    c.subtitle = text(&p["user"]["username"]);
    c.art = art(&p["artwork_url"])
        .or_else(|| art(&p["calculated_artwork_url"]))
        .or_else(|| art(&p["tracks"][0]["artwork_url"]));
    Some(c)
}

/// Items of an official API answer, paged or plain.
fn items(v: &Value) -> &[Value] {
    if v.is_array() { list(v) } else { list(&v["collection"]) }
}

pub fn library(_token: &str) -> Result<Vec<Collection>> {
    let mut out = vec![Collection::new(Source::SoundCloud, "likes", "Мне нравится")];
    for path in ["/me/playlists", "/me/likes/playlists"] {
        let json = official(path, &[("limit", "50"), ("linked_partitioning", "true")])?;
        out.extend(items(&json).iter().filter_map(playlist));
    }
    Ok(out)
}

/// Curated selections shown on the home screen.
pub fn selections(token: &str) -> Result<Vec<(String, Vec<Collection>)>> {
    let json = call("/mixed-selections", token, &[("limit", "6")])?;
    Ok(list(&json["collection"])
        .iter()
        .map(|s| {
            let items = list(&s["items"]["collection"]).iter().filter_map(playlist).collect();
            (text(&s["title"]), items)
        })
        .filter(|(_, items): &(String, Vec<Collection>)| !items.is_empty())
        .take(3)
        .collect())
}

pub fn tracks(id: &str, token: &str) -> Result<Vec<Track>> {
    if id == "likes" {
        let mut json = official("/me/likes/tracks", &[("limit", "200"), ("linked_partitioning", "true")])?;
        let mut tracks: Vec<Track> = Vec::new();
        loop {
            tracks.extend(items(&json).iter().filter_map(track));
            // Only a next page on the API itself is followed: it gets the token.
            let next = text(&json["next_href"]);
            let Some(path) = next.strip_prefix(OFFICIAL).filter(|p| p.starts_with('/')) else { break };
            if tracks.len() >= 1_000_000 {
                break;
            }
            json = official(path, &[])?;
        }
        return Ok(tracks);
    }
    let path = match id.split_once(':') {
        Some(("sys", urn)) => format!("/system-playlists/{urn}"),
        Some(("pl", id)) => format!("/playlists/{id}"),
        _ => return Err("SoundCloud: неизвестный плейлист".into()),
    };
    // Own and private playlists need the account; public ones also open without it.
    let json = match id.split_once(':') {
        Some(("pl", n)) => official(&format!("/playlists/{n}"), &[("show_tracks", "true")])
            .or_else(|_| call(&path, token, &[]))?,
        _ => call(&path, token, &[])?,
    };
    // Long playlists carry bare ids after the first few tracks.
    let entries: Vec<&Value> = list(&json["tracks"]).iter().take(200).collect();
    let missing: Vec<String> =
        entries.iter().filter(|t| t["title"].is_null()).map(|t| text(&t["id"])).collect();
    let mut full = Vec::new();
    for chunk in missing.chunks(50) {
        let json = call("/tracks", token, &[("ids", &chunk.join(","))])?;
        full.extend(list(&json).iter().filter_map(track));
    }
    Ok(entries
        .iter()
        .filter_map(|t| track(t).or_else(|| full.iter().find(|f| f.id == text(&t["id"])).cloned()))
        .collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn client_id_is_found() {
        let js = r#"a={client_id:"short",b:1},c={client_id:"abcdefghij0123456789ABCDEFGHIJ12"}"#;
        assert_eq!(super::find_client_id(js).unwrap(), "abcdefghij0123456789ABCDEFGHIJ12");
    }

    #[test]
    #[ignore = "network"]
    fn live_selections() {
        let found = super::selections("").unwrap();
        println!("{:?}", found.iter().map(|(t, i)| (t, i.len())).collect::<Vec<_>>());
        let tracks = super::tracks(&found[0].1[0].id, "").unwrap();
        println!("tracks: {} {:?}", tracks.len(), tracks.first());
        assert!(!tracks.is_empty());
    }
}

/// Full data of a track by its page address.
pub fn resolve(url: &str, token: &str) -> Result<Value> {
    call("/resolve", token, &[("url", url)])
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    /// Times the quick way on the cached likes.
    #[test]
    #[ignore = "network and cache"]
    fn live_stream() {
        let liked: std::collections::HashMap<Source, Vec<Track>> = crate::store::load_json("cache/liked.json");
        let token = crate::store::load_config().soundcloud_token;
        let mut quick = 0;
        for t in liked[&Source::SoundCloud].iter().take(12) {
            let started = std::time::Instant::now();
            let found = stream(&t.url, &token);
            quick += found.is_ok() as u32;
            println!("{:?} {}", started.elapsed(), found.map_or_else(|e| e, |_| "ok".into()));
        }
        assert!(quick > 0);
    }
}

// Account: the official OAuth 2 sign-in of a SoundCloud app registered by the user.

/// Where SoundCloud sends the browser back to; register exactly this address.
pub const REDIRECT: &str = "http://127.0.0.1:8976/callback";
const AUTH: &str = "https://secure.soundcloud.com";
const OFFICIAL: &str = "https://api.soundcloud.com";

#[derive(Default, Serialize, Deserialize)]
struct Keys {
    client_id: String,
    client_secret: String,
    /// Optional: the address registered in the app, if it differs from `REDIRECT`.
    #[serde(default)]
    redirect: String,
}

impl Keys {
    fn redirect(&self) -> &str {
        if self.redirect.is_empty() { REDIRECT } else { &self.redirect }
    }
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

#[derive(Default, Serialize, Deserialize)]
struct Grant {
    access: String,
    refresh: String,
    expires: u64,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn keys() -> Result<Keys> {
    // Keys of the user's own come before those of the build.
    let mut k: Keys = crate::store::load_json("soundcloud_app.json");
    if k.client_id.is_empty() || k.client_secret.is_empty() {
        k = Keys { client_id: crate::keys::SOUNDCLOUD.into(), client_secret: crate::keys::SOUNDCLOUD_SECRET.into(), redirect: String::new() };
    }
    if k.client_id.is_empty() || k.client_secret.is_empty() {
        return Err(format!("{NAME}: нет ключей приложения (файл soundcloud_app.json)"));
    }
    Ok(k)
}

fn exchange(form: &[(&str, &str)]) -> Result<Grant> {
    let k = keys()?;
    let mut all = vec![("client_id", k.client_id.as_str()), ("client_secret", k.client_secret.as_str())];
    all.extend_from_slice(form);
    let res = http::agent().post(format!("{AUTH}/oauth/token")).header("Accept", "application/json").send_form(all);
    let json = http::json(res, NAME)?;
    let access = text(&json["access_token"]);
    if access.is_empty() {
        return Err(format!("{NAME}: вход не удался"));
    }
    Ok(Grant {
        access,
        refresh: text(&json["refresh_token"]),
        expires: now() + json["expires_in"].as_u64().unwrap_or(3600),
    })
}

fn save(g: &Grant) {
    let _ = crate::store::save_json("soundcloud_oauth.json", g);
}

/// A token that is still valid, renewed when it is about to run out.
pub fn access() -> Result<String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap();
    let g: Grant = crate::store::load_json("soundcloud_oauth.json");
    if g.access.is_empty() {
        return Err("Войдите в SoundCloud".into());
    }
    if g.expires > now() + 60 {
        return Ok(g.access);
    }
    let renewed = exchange(&[("grant_type", "refresh_token"), ("refresh_token", &g.refresh)])
        .map_err(|_| format!("{NAME}: сессия истекла, войдите в аккаунт заново"))?;
    save(&renewed);
    Ok(renewed.access)
}

fn official(path: &str, query: &[(&str, &str)]) -> Result<Value> {
    let mut req = http::agent()
        .get(format!("{OFFICIAL}{path}"))
        .header("Accept", "application/json")
        .header("Authorization", format!("Bearer {}", access()?));
    for (k, v) in query {
        req = req.query(*k, *v);
    }
    http::json(req.call(), NAME)
}

pub fn search_for_like(query: &str, access: &str) -> Result<Vec<Track>> {
    let reply = http::agent().get(format!("{OFFICIAL}/tracks"))
        .header("Authorization", format!("OAuth {access}"))
        .query("q", query).query("limit", "25").query("linked_partitioning", "true").call();
    Ok(items(&http::json(reply, NAME)?).iter().filter_map(track).collect())
}

pub fn set_like(track: &Track, liked: bool, access: &str) -> Result<()> {
    let urn = format!("soundcloud:tracks:{}", track.id);
    let url = format!("{OFFICIAL}/likes/tracks/{urn}");
    let authorization = format!("OAuth {access}");
    let agent = http::agent();
    let response = if liked {
        agent.post(url).header("Authorization", &authorization).send_empty()
    } else {
        agent.delete(url).header("Authorization", &authorization).call()
    };
    http::checked(response, NAME).map(|_| ())
}

fn param(request: &str, name: &str) -> Option<String> {
    let line = request.lines().next()?;
    let query = line.split_whitespace().nth(1)?.split_once('?')?.1;
    query.split('&').find_map(|kv| kv.strip_prefix(name)?.strip_prefix('=')).map(str::to_string)
}

/// Opens the browser, waits for the redirect on the local port and trades the
/// code for tokens. Returns the access token.
pub fn sign_in() -> Result<String> {
    let k = keys()?;
    let redirect = k.redirect().to_string();
    let hostport = redirect.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or("127.0.0.1:8976");
    let hostport = if hostport.contains(':') { hostport.to_string() } else { format!("{hostport}:80") };
    let hostport = hostport.replace("localhost", "127.0.0.1");
    let listener = TcpListener::bind(&hostport).map_err(|e| format!("{NAME}: порт занят ({hostport}: {e})"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let state = crate::spotify_web_auth::random()?;
    // SoundCloud takes a code only together with the secret its request was signed with.
    let (verifier, challenge) = crate::spotify_web_auth::pkce()?;
    let url = format!(
        "{AUTH}/authorize?client_id={}&redirect_uri={}&response_type=code&state={state}&code_challenge={challenge}&code_challenge_method=S256",
        k.client_id,
        encode(&redirect)
    );
    let mut window = crate::auth::oauth_window(&url)?;
    let deadline = Instant::now() + Duration::from_secs(180);
    let code = loop {
        if let Some(child) = window.as_mut() {
            if child.try_wait().map_err(|e| e.to_string())?.is_some() { return Err("Вход отменён".into()); }
        }
        if Instant::now() > deadline {
            if let Some(child) = window.as_mut() { let _ = child.kill(); let _ = child.wait(); }
            return Err(format!("{NAME}: время на вход вышло"));
        }
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).unwrap_or(0);
        let request = String::from_utf8_lossy(&buf[..n]).to_string();
        let found = param(&request, "code").filter(|_| param(&request, "state").as_deref() == Some(&state));
        let denied = param(&request, "error").is_some();
        let page = if found.is_some() { trf!("Готово. Вернитесь в {}.", crate::APP_NAME) } else { crate::i18n::tr("Вход не выполнен.").into() };
        let body = format!("<!doctype html><meta charset=utf-8><body style=\"font:16px system-ui;background:#000;color:#fff;display:grid;place-items:center;height:100vh\">{page}");
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        if (denied || found.is_some()) && let Some(child) = window.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if denied {
            return Err("Вход отменён".into());
        }
        if let Some(code) = found {
            break code;
        }
    };
    let g = exchange(&[
        ("grant_type", "authorization_code"),
        ("redirect_uri", &redirect),
        ("code", &code),
        ("code_verifier", &verifier),
    ])?;
    save(&g);
    Ok(g.access)
}

pub fn sign_out() {
    save(&Grant::default());
}

#[cfg(test)]
mod oauth_tests {
    #[test]
    fn keys_without_a_redirect_are_read() {
        let keys: super::Keys = serde_json::from_str(r#"{"client_id":"a","client_secret":"b"}"#).unwrap();
        assert_eq!((keys.client_id.as_str(), keys.redirect()), ("a", super::REDIRECT));
    }

    #[test]
    fn redirect_query_is_read() {
        let req = "GET /callback?code=abc&state=xyz HTTP/1.1\r\nHost: x\r\n";
        assert_eq!(super::param(req, "code").unwrap(), "abc");
        assert_eq!(super::param(req, "state").unwrap(), "xyz");
        assert!(super::param("GET /favicon.ico HTTP/1.1", "code").is_none());
    }
}
