//! What the track panel shows: statistics, description, tags and lyrics.

use crate::{
    artist::Release,
    http::{Result, list, text},
    lrclib,
    model::{Source, Track},
    soundcloud, spotify,
    store::Config,
    tools, yandex,
};
use serde_json::Value;

#[derive(Default, Clone)]
pub struct Info {
    /// (value, caption) pairs of the statistics strip.
    pub stats: Vec<(String, &'static str)>,
    pub description: String,
    pub tags: Vec<String>,
    pub meta: Vec<(&'static str, String)>,
    pub credits: Vec<(String, Vec<String>)>,
}

#[derive(Clone)]
pub struct Lyrics {
    pub synced: bool,
    /// Where the text came from, for the badge.
    pub source: &'static str,
    /// (start in seconds, line). Starts are zero when not synced.
    pub lines: Vec<(f64, String)>,
}

impl Lyrics {
    pub fn active(&self, position: f64) -> Option<usize> {
        if !self.synced {
            return None;
        }
        self.lines.partition_point(|(start, _)| *start <= position + 0.2).checked_sub(1)
    }

    /// How much of line `i` has been sung, 0 to 1. LRC only has line starts, so
    /// the length is estimated from the words, capped by the next line.
    pub fn progress(&self, i: usize, position: f64) -> f32 {
        let Some((start, words)) = self.lines.get(i) else { return 0.0 };
        let sung = 1.2 + words.chars().count() as f64 * 0.09;
        let gap = self.lines.get(i + 1).map_or(sung, |(next, _)| next - start);
        let length = gap.min(sung).max(0.3);
        ((position - start) / length).clamp(0.0, 1.0) as f32
    }
}

pub fn link(track: &Track) -> String {
    match track.source {
        Source::Yandex => format!("https://music.yandex.ru/track/{}", track.id),
        Source::Spotify => format!("https://open.spotify.com/track/{}", track.id),
        _ => track.url.clone(),
    }
}

fn compact(v: &Value) -> Option<String> {
    let n = v.as_u64()?;
    Some(match n {
        1_000_000.. => format!("{:.1}M", n as f64 / 1e6),
        1_000.. => format!("{:.1}K", n as f64 / 1e3),
        _ => n.to_string(),
    })
}

fn stats(pairs: [(&Value, &'static str); 3]) -> Vec<(String, &'static str)> {
    pairs.into_iter().filter_map(|(v, name)| compact(v).map(|v| (v, name))).collect()
}

fn push(meta: &mut Vec<(&'static str, String)>, name: &'static str, value: String) {
    if !value.is_empty() {
        meta.push((name, value));
    }
}

pub fn info(track: &Track, cfg: &Config) -> Result<Info> {
    let mut out = Info::default();
    match track.source {
        Source::SoundCloud => {
            let t = soundcloud::resolve(&track.url, &cfg.soundcloud_token)?;
            out.stats = stats([(&t["playback_count"], "plays"), (&t["likes_count"], "likes"), (&t["reposts_count"], "reposts")]);
            out.description = text(&t["description"]);
            out.tags = split_tags(&text(&t["tag_list"]));
            push(&mut out.meta, "Жанр", text(&t["genre"]));
            push(&mut out.meta, "Дата", text(&t["created_at"]).chars().take(10).collect());
            push(&mut out.meta, "Лицензия", text(&t["license"]).replace('-', " "));
            push(&mut out.meta, "Источник", track.source.name().to_string());
        }
        Source::YouTube => {
            out.credits = youtube_credits(&text(&youtube_metadata(&track.url)?["description"]));
        }
        Source::Yandex => {
            let data = yandex::track_credits(&track.id, &cfg.yandex_token)?;
            for entry in list(&data["credits"]) {
                add_credit(&mut out.credits, &text(&entry["title"]), &text(&entry["value"]));
            }
        }
        Source::Spotify => {
            out.credits = spotify::credits(&track.url)?;
        }
    }
    out.credits.sort_by_key(|(role, _)| match role.as_str() {
        "Композитор" | "Автор музыки" | "Музыка и текст" => 0,
        "Автор текста" | "Автор песни" => 1,
        "Исполнитель" | "Вокал" => 2,
        "Продюсер" => 3,
        _ => 4,
    });
    Ok(out)
}

pub fn add_credit(rows: &mut Vec<(String, Vec<String>)>, role: &str, name: &str) {
    let (role, name) = (role.trim(), name.trim());
    if role.is_empty() || name.is_empty() {
        return;
    }
    if let Some((_, names)) = rows.iter_mut().find(|(known, _)| known == role) {
        if !names.iter().any(|known| known == name) {
            names.push(name.into());
        }
    } else {
        rows.push((role.into(), vec![name.into()]));
    }
}

fn credit_role(role: &str) -> Option<&'static str> {
    Some(match role.trim().to_ascii_lowercase().as_str() {
        "composer" | "composers" => "Композитор",
        "lyricist" | "lyricists" | "lyrics by" => "Автор текста",
        "writer" | "writers" | "songwriter" | "songwriters" | "written by" => "Автор песни",
        "composer lyricist" | "composer/lyricist" => "Музыка и текст",
        "producer" | "producers" => "Продюсер",
        "performer" | "performers" | "associated performer" => "Исполнитель",
        "vocalist" | "vocals" => "Вокал",
        "arranger" => "Аранжировщик",
        "mix engineer" | "mixing engineer" => "Сведение",
        "mastering engineer" => "Мастеринг",
        "recording engineer" => "Звукозапись",
        "conductor" => "Дирижёр",
        _ => return None,
    })
}

pub fn spotify_credits(value: &Value) -> Vec<(String, Vec<String>)> {
    let mut rows = Vec::new();
    for group in list(&value["roleCredits"]) {
        let title = text(&group["roleTitle"]);
        for artist in list(&group["artists"]) {
            add_credit(&mut rows, credit_role(&title).unwrap_or(&title), &text(&artist["name"]));
        }
    }
    rows
}

fn youtube_credits(description: &str) -> Vec<(String, Vec<String>)> {
    let mut rows = Vec::new();
    for line in description.lines() {
        let Some((roles, name)) = line.split_once(':') else { continue };
        if name.contains("://") {
            continue;
        }
        for role in roles.split(',').filter_map(credit_role) {
            add_credit(&mut rows, role, name);
        }
    }
    rows
}

fn youtube_metadata(url: &str) -> Result<Value> {
    let bin = tools::need("yt-dlp")?;
    let run = crate::sys::command(bin)
        .env("PATH", tools::path_env())
        .args(["--no-warnings", "--no-playlist", "--ignore-no-formats-error", "--socket-timeout", "6", "--retries", "0",
            "--extractor-retries", "0", "--print", "%(.{description,upload_date})j", "--", url])
        .output()
        .map_err(|e| e.to_string())?;
    serde_json::from_slice(&run.stdout).map_err(|_| "Нет данных о видео".into())
}

/// When a track came out, on which label, and what was written about it.
pub fn release(track: &Track, cfg: &Config) -> Result<Release> {
    match track.source {
        Source::Yandex => yandex::release_of(&track.id, &cfg.yandex_token),
        Source::Spotify => spotify::release(&track.url),
        Source::SoundCloud => Ok(soundcloud::release(&soundcloud::resolve(&track.url, &cfg.soundcloud_token)?)),
        Source::YouTube => {
            let t = youtube_metadata(&track.url)?;
            Ok(youtube_release(&text(&t["description"]), &text(&t["upload_date"])))
        }
    }
}

/// Official uploads say «Provided to YouTube by Label» and «Released on: …».
fn youtube_release(description: &str, uploaded: &str) -> Release {
    let after = |mark: &str| {
        description.lines().find_map(|l| l.trim().strip_prefix(mark)).unwrap_or_default().trim().to_string()
    };
    let mut date = after("Released on:");
    if date.is_empty() && uploaded.len() == 8 && uploaded.is_ascii() {
        date = format!("{}-{}-{}", &uploaded[..4], &uploaded[4..6], &uploaded[6..]);
    }
    Release { date, label: after("Provided to YouTube by"), about: String::new() }
}

/// SoundCloud tag lists are space separated, with quotes around phrases.
fn split_tags(raw: &str) -> Vec<String> {
    raw.split('"')
        .enumerate()
        .flat_map(|(i, part)| {
            if i % 2 == 1 {
                vec![part.to_string()]
            } else {
                part.split_whitespace().map(str::to_string).collect()
            }
        })
        .filter(|t| !t.is_empty())
        .collect()
}

/// Synced lyrics from lrclib.net when it has them, otherwise plain text.
pub fn lyrics(track: &Track, yandex_token: &str) -> Option<Lyrics> {
    let found = lrclib::find(track);
    if let Some(lines) = found.synced.as_deref().map(parse_lrc) {
        if !lines.is_empty() {
            return Some(Lyrics { synced: true, source: "LRCLIB", lines });
        }
    }
    let (plain, source) = found
        .plain
        .map(|t| (t, "LRCLIB"))
        .or_else(|| {
            let spotify = (track.source == Source::Spotify).then(|| spotify::lyrics(&track.id));
            spotify.flatten().map(|t| (t, "SPOTIFY"))
        })
        .or_else(|| yandex::lyrics(track, yandex_token).map(|t| (t, "ЯНДЕКС")))?;
    Some(Lyrics { synced: false, source, lines: plain.lines().map(|l| (0.0, l.to_string())).collect() })
}

fn parse_lrc(raw: &str) -> Vec<(f64, String)> {
    raw.lines()
        .filter_map(|l| {
            let (stamp, words) = l.strip_prefix('[')?.split_once(']')?;
            let (minutes, seconds) = stamp.split_once(':')?;
            let at = minutes.parse::<f64>().ok()? * 60.0 + seconds.parse::<f64>().ok()?;
            Some((at, words.trim().to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_reads_explicit_roles_without_description_prose() {
        let rows = youtube_credits("Watch the official video\nProducer, Composer Lyricist: Jamie Doe\nComposer: Casey Example\nLyricist: Alex Example\nProducer: Jamie Doe\nReleased on: 2020-12-01\nLinks: https://example.com");
        assert_eq!(rows.iter().map(|(role, names)| (role.as_str(), names[0].as_str())).collect::<Vec<_>>(),
            [("Продюсер", "Jamie Doe"), ("Музыка и текст", "Jamie Doe"), ("Композитор", "Casey Example"), ("Автор текста", "Alex Example")]);
        assert_eq!(rows[0].1.len(), 1);
        assert!(youtube_credits("Description with https://example.com").is_empty());
    }

    #[test]
    fn spotify_keeps_writers_distinct_from_explicit_lyricists() {
        let rows = spotify_credits(&serde_json::json!({"roleCredits":[
            {"roleTitle":"Writers","artists":[{"name":"Jamie Doe"},{"name":"Jamie Doe"}]},
            {"roleTitle":"Lyricists","artists":[{"name":"Casey Example"}]}
        ]}));
        assert_eq!(rows, vec![("Автор песни".into(), vec!["Jamie Doe".into()]),
            ("Автор текста".into(), vec!["Casey Example".into()])]);
    }

    #[test]
    #[ignore = "network and configured Spotify/Yandex accounts"]
    fn live_panel_credits() {
        fn track(source: Source, id: &str, url: &str) -> Track {
            Track { source, id: id.into(), url: url.into(), duration: 0.0, art: None,
                title: String::new(), artist: String::new() }
        }
        let cfg = crate::store::load_config();
        let yandex = crate::store::load_json::<std::collections::HashMap<Source, Vec<Track>>>("cache/liked.json");
        let fixtures = [
            track(Source::YouTube, "JIKMjWf6Iq4", "https://www.youtube.com/watch?v=JIKMjWf6Iq4"),
            yandex[&Source::Yandex][0].clone(),
            track(Source::Spotify, "4cOdK2wGLETKBW3PvgPWqT", "spotify:track:4cOdK2wGLETKBW3PvgPWqT"),
        ];
        for track in fixtures {
            let result = info(&track, &cfg).unwrap();
            let roles = result.credits.iter().map(|(role, _)| role.as_str()).collect::<Vec<_>>();
            println!("{:?}: {roles:?}", track.source);
            assert!(result.description.is_empty() && !roles.is_empty(), "{:?}", track.source);
        }
    }

    #[test]
    fn lrc_lines_follow_position() {
        let lines = parse_lrc("[ar:x]\n[00:01.50] one\n[01:02.00]two");
        assert_eq!(lines, [(1.5, "one".to_string()), (62.0, "two".to_string())]);
        let lyrics = Lyrics { synced: true, source: "", lines };
        assert_eq!(lyrics.active(0.0), None);
        assert_eq!(lyrics.active(30.0), Some(0));
        assert_eq!(lyrics.active(70.0), Some(1));
        assert_eq!(lyrics.progress(0, 0.0), 0.0);
        assert_eq!(lyrics.progress(0, 40.0), 1.0);
        let half = lyrics.progress(0, 1.5 + (1.2 + 3.0 * 0.09) / 2.0);
        assert!((half - 0.5).abs() < 0.01, "{half}");
    }

    #[test]
    fn youtube_names_the_label() {
        let r = youtube_release("Provided to YouTube by Columbia\n\nSong\n\nReleased on: 2013-05-17", "20140101");
        assert_eq!((r.date.as_str(), r.label.as_str()), ("2013-05-17", "Columbia"));
        assert_eq!(youtube_release("clip", "20140101").date, "2014-01-01");
    }

    #[test]
    fn quoted_tags() {
        assert_eq!(split_tags(r#"rap "hip hop" lofi"#), ["rap", "hip hop", "lofi"]);
    }
}
