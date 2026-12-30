//! One entry point over all services.

use crate::{
    http::{Result, list, text},
    model::{Collection, Source, Track},
    soundcloud, spotify,
    store::Config,
    tools, yandex, ytmusic,
};
use serde_json::Value;

pub fn search(source: Source, query: &str, cfg: &Config) -> Result<Vec<Track>> {
    match source {
        Source::YouTube => ytmusic::search(query),
        // The web API is far quicker; yt-dlp is the way when it fails.
        Source::SoundCloud => {
            soundcloud::search(query, &cfg.soundcloud_token).or_else(|_| ytdlp(source, &format!("scsearch25:{query}")))
        }
        Source::Yandex => yandex::search(query, &cfg.yandex_token),
        Source::Spotify if cfg.spotify_browser && crate::spotify_browser::configured() => {
            if crate::spotify_web_auth::signed_in() {
                spotify::search(query).or_else(|_| crate::spotify_browser::search(query))
            } else {
                crate::spotify_browser::search(query)
            }
        }
        Source::Spotify => spotify::search(query),
    }
}

pub fn search_collections(source: Source, query: &str, cfg: &Config, artists: bool) -> Result<Vec<Collection>> {
    let mut found = match source {
        Source::Yandex => yandex::search_collections(query, &cfg.yandex_token, artists),
        Source::Spotify if cfg.spotify_browser && crate::spotify_browser::configured() =>
            crate::spotify_browser::search_collections(query, artists),
        Source::Spotify => spotify::search_collections(query, artists),
        Source::SoundCloud => soundcloud::search_collections(query, &cfg.soundcloud_token, artists),
        Source::YouTube => ytmusic::search_collections(query, artists),
    }?;
    let mut seen = std::collections::HashSet::new();
    found.retain(|c| !c.title.trim().is_empty() && seen.insert(c.id.clone()));
    Ok(found)
}

pub fn signed_in(source: Source, cfg: &Config) -> bool {
    match source {
        Source::Yandex => !cfg.yandex_token.is_empty(),
        Source::SoundCloud => !cfg.soundcloud_token.is_empty(),
        Source::Spotify if cfg.spotify_browser => crate::spotify_browser::configured(),
        Source::Spotify => crate::spotify_web_auth::signed_in(),
        Source::YouTube => false,
    }
}

pub fn likes_signed_in(source: Source, cfg: &Config) -> bool {
    match source {
        Source::Spotify if cfg.spotify_browser => crate::spotify_browser::configured(),
        Source::Spotify => spotify::signed_in(),
        _ => signed_in(source, cfg),
    }
}

pub fn set_like(track: &Track, destination: Source, existing: Option<Track>, liked: bool, cfg: &Config) -> Result<Track> {
    let token = match destination {
        Source::Spotify => crate::spotify_web_auth::access_token(false)?,
        Source::SoundCloud => soundcloud::access()?,
        Source::Yandex => cfg.yandex_token.clone(),
        Source::YouTube => return Err("Лайки YouTube доступны в Untitled".into()),
    };
    let track = match existing {
        Some(track) => track,
        None if track.source == destination => track.clone(),
        None => {
            let query = crate::likes::search_query(track);
            let found = match destination {
                Source::Spotify => spotify::search_for_like(&query, &token)?,
                Source::SoundCloud => soundcloud::search_for_like(&query, &token)?,
                _ => search(destination, &query, cfg)?,
            };
            let mut matches = found.into_iter().filter(|candidate| crate::likes::matches_recording(track, candidate));
            let candidate = matches.next().ok_or_else(|| format!(
                "{}: совпадающая запись не найдена. Найди нужную версию на площадке и поставь лайк из её строки.",
                destination.name()
            ))?;
            if destination == Source::SoundCloud && matches.any(|other| !crate::likes::same_item(&candidate, &other)) {
                return Err("SoundCloud: найдено несколько загрузок. Выбери нужную версию в поиске и поставь лайк из её строки.".into());
            }
            candidate
        }
    };
    if track.id.is_empty() || !track.id.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!("{}: у записи нет подходящего идентификатора", destination.name()));
    }
    match destination {
        Source::Spotify => spotify::set_like(&track, liked, &token)?,
        Source::Yandex => yandex::set_like(&track, &token, liked)?,
        Source::SoundCloud => soundcloud::set_like(&track, liked, &token)?,
        Source::YouTube => return Err("Лайки YouTube доступны в Untitled".into()),
    }
    Ok(track)
}

pub fn library(source: Source, cfg: &Config) -> Result<Vec<Collection>> {
    match source {
        Source::Yandex => yandex::library(&cfg.yandex_token),
        Source::SoundCloud => soundcloud::library(&cfg.soundcloud_token),
        Source::Spotify if cfg.spotify_browser && crate::spotify_browser::configured() => crate::spotify_browser::library(),
        Source::Spotify => spotify::library(),
        Source::YouTube => Ok(Vec::new()),
    }
}

/// The tracks of a list the user has just opened, ahead of any background work.
pub fn open(c: &Collection, cfg: &Config, progress: impl Fn(Vec<Track>)) -> Result<Vec<Track>> {
    if c.source == Source::Spotify && c.id.starts_with("spotify:") && cfg.spotify_browser && crate::spotify_browser::configured() {
        return crate::spotify_browser::open(&c.id, progress);
    }
    tracks(c, cfg)
}

pub fn tracks(c: &Collection, cfg: &Config) -> Result<Vec<Track>> {
    if let Some(name) = c.id.strip_prefix("artist:") {
        return artist(c.source, name, cfg);
    }
    match c.source {
        Source::Yandex => yandex::tracks(&c.id, &cfg.yandex_token),
        Source::SoundCloud => soundcloud::tracks(&c.id, &cfg.soundcloud_token),
        Source::Spotify if cfg.spotify_browser && crate::spotify_browser::configured() => crate::spotify_browser::tracks(&c.id),
        Source::Spotify => spotify::tracks(&c.id),
        Source::YouTube => match c.id.strip_prefix("album:") {
            Some(album) => ytmusic::album(album),
            None => youtube_mix(&c.id),
        },
    }
}

/// YouTube's automatic mix around a video.
pub fn youtube_mix(video_id: &str) -> Result<Vec<Track>> {
    ytdlp(Source::YouTube, &format!("https://www.youtube.com/watch?v={video_id}&list=RD{video_id}"))
}

/// The same recording on another service, for when Spotify refuses to play it.
/// An artist page is the service's search narrowed to that name.
pub fn artist(source: Source, name: &str, cfg: &Config) -> Result<Vec<Track>> {
    let wanted = name.to_lowercase();
    let mut found = search(source, name, cfg)?;
    found.retain(|t| t.artist.to_lowercase().contains(&wanted));
    Ok(found)
}

fn ytdlp(source: Source, target: &str) -> Result<Vec<Track>> {
    let bin = tools::need("yt-dlp")?;
    let out = tools::media_command(bin)
        .env("PATH", tools::path_env())
        .args(["--flat-playlist", "-J", "--no-warnings", "--socket-timeout", "15", "--playlist-end", "30", "--"])
        .arg(target)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.lines().last().unwrap_or("yt-dlp завершился с ошибкой").to_string());
    }
    let json: Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    Ok(parse(source, &json))
}

fn parse(source: Source, json: &Value) -> Vec<Track> {
    list(&json["entries"])
        .iter()
        .filter_map(|e| {
            let url = if source == Source::SoundCloud && e["webpage_url"].is_string() {
                text(&e["webpage_url"])
            } else {
                text(&e["url"])
            };
            let title = text(&e["title"]);
            if url.is_empty() || title.is_empty() {
                return None;
            }
            let mut artist = text(&e["uploader"]);
            if artist.is_empty() {
                artist = text(&e["channel"]);
            }
            let thumbs = e["thumbnails"].as_array();
            let art = match source {
                Source::SoundCloud => thumbs.and_then(|t| {
                    t.iter().find(|x| x["id"] == "t300x300").or_else(|| t.last())
                }),
                _ => thumbs.and_then(|t| t.last()),
            }
            .map(|t| text(&t["url"]));
            Some(Track {
                source,
                id: text(&e["id"]),
                title,
                artist: artist.trim_end_matches(" - Topic").to_string(),
                duration: e["duration"].as_f64().unwrap_or(0.0),
                art,
                url,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "network"]
    fn live_search() {
        for s in [Source::YouTube, Source::SoundCloud] {
            let found = search(s, "daft punk", &Config::default()).unwrap();
            assert!(!found.is_empty(), "{s:?}");
        }
    }
}
