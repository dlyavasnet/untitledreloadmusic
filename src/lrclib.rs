//! Lyrics from lrclib.net. Uploads are named every which way, so several
//! spellings of the same track are tried before giving up.

use crate::{
    http::{self, list},
    model::Track,
};
use serde_json::Value;

#[derive(Default)]
pub struct Found {
    /// LRC text timed to a recording of the same length.
    pub synced: Option<String>,
    pub plain: Option<String>,
}

/// Comparable form: lower case letters and digits.
fn plain(s: &str) -> String {
    s.to_lowercase().replace('ё', "е").chars().filter(|c| c.is_alphanumeric()).collect()
}

/// A title without «(feat. …)», «[prod …]», «- Remastered» and the like.
fn clean(title: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in title.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            c if depth == 0 => out.push(c),
            _ => {}
        }
    }
    // ASCII lowering keeps byte positions, so they can cut the original.
    let lower = out.to_ascii_lowercase();
    let cut = [" feat.", " feat ", " ft.", " prod.", " prod ", " - remaster", " | "]
        .iter()
        .filter_map(|marker| lower.find(marker))
        .min()
        .unwrap_or(out.len());
    out[..cut].trim().to_string()
}

/// (title, artists) spellings to look for, most faithful first.
fn spellings(title: &str, artist: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |title: &str, artist: &str| {
        let pair = (title.trim().to_string(), artist.trim().to_string());
        if !pair.0.is_empty() && !out.contains(&pair) {
            out.push(pair);
        }
    };
    let first = artist.split([',', '&']).next().unwrap_or_default();
    add(title, artist);
    add(title, first);
    // «Artist - Title», as uploads on SoundCloud and YouTube often are.
    let split = title.split_once(" - ").or_else(|| title.split_once(" — "));
    if let Some((left, right)) = split {
        add(&clean(right), &clean(left));
    }
    add(&clean(title), first);
    out
}

/// Whether a result is this track rather than a namesake.
fn matches(e: &Value, title: &str, artist: &str, duration: f64) -> bool {
    let (found_title, wanted_title) = (plain(&clean(e["trackName"].as_str().unwrap_or_default())), plain(&clean(title)));
    if wanted_title.is_empty() || !(found_title.contains(&wanted_title) || wanted_title.contains(&found_title)) {
        return false;
    }
    if found_title.is_empty() {
        return false;
    }
    let found_artist = plain(e["artistName"].as_str().unwrap_or_default());
    let same_artist = artist
        .split([',', '&'])
        .map(plain)
        .any(|a| !a.is_empty() && !found_artist.is_empty() && (found_artist.contains(&a) || a.contains(&found_artist)));
    // Without the artist, only the exact title of the exact length will do.
    same_artist || (found_title == wanted_title && duration > 0.0 && length_fits(e, duration, 2.0))
}

fn length_fits(e: &Value, duration: f64, slack: f64) -> bool {
    duration <= 0.0 || (e["duration"].as_f64().unwrap_or(0.0) - duration).abs() <= slack
}

pub fn find(track: &Track) -> Found {
    let ask = |query: &[(&str, &str)]| {
        let mut req = http::agent().get("https://lrclib.net/api/search");
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        http::json(req.call(), "lrclib").unwrap_or_default()
    };
    let spellings = spellings(&track.title, &track.artist);
    let mut found = Found::default();
    // Fielded queries first, then free text, then the title alone.
    let mut queries: Vec<(String, String, u8)> =
        spellings.iter().map(|(t, a)| (t.clone(), a.clone(), 0)).collect();
    if let Some((t, a)) = spellings.last() {
        queries.push((t.clone(), a.clone(), 1));
        queries.push((t.clone(), a.clone(), 2));
    }
    for (title, artist, kind) in queries {
        let joined = format!("{artist} {title}");
        let answer = match kind {
            0 => ask(&[("track_name", &title), ("artist_name", &artist)]),
            1 => ask(&[("q", &joined)]),
            _ => ask(&[("track_name", &title)]),
        };
        for e in list(&answer).iter().filter(|e| matches(e, &title, &artist, track.duration)) {
            if found.synced.is_none() && length_fits(e, track.duration, 4.0) {
                found.synced = e["syncedLyrics"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
            }
            if found.plain.is_none() {
                found.plain = e["plainLyrics"].as_str().filter(|s| !s.trim().is_empty()).map(str::to_string);
            }
        }
        if found.synced.is_some() {
            break;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn titles_are_cleaned_and_split() {
        assert_eq!(clean("Communication (prod.junoes) [Remix]"), "Communication");
        assert_eq!(clean("Sucker for Pain feat. Logic"), "Sucker for Pain");
        let found = spellings("babypills - Communication (prod. x)", "reuploader");
        assert!(found.contains(&("Communication".into(), "babypills".into())), "{found:?}");
    }

    #[test]
    fn namesakes_are_refused() {
        let e = |t: &str, a: &str, d: f64| json!({"trackName": t, "artistName": a, "duration": d});
        assert!(matches(&e("Believer", "Imagine Dragons", 204.0), "Believer (Official)", "Imagine Dragons", 204.0));
        assert!(!matches(&e("Believer", "Someone", 150.0), "Believer", "Imagine Dragons", 204.0));
        assert!(matches(&e("Believer", "Someone", 205.0), "Believer", "Imagine Dragons", 204.0));
        assert!(!matches(&e("", "Imagine Dragons", 204.0), "Believer", "Imagine Dragons", 204.0));
    }

    /// How many of the cached likes get a text.
    #[test]
    #[ignore = "network and cache"]
    fn live_coverage() {
        use crate::model::Source;
        let liked: std::collections::HashMap<Source, Vec<Track>> = crate::store::load_json("cache/liked.json");
        for (source, tracks) in liked {
            let (mut synced, mut any) = (0, 0);
            for t in tracks.iter().take(15) {
                let found = find(t);
                synced += found.synced.is_some() as u32;
                any += (found.synced.is_some() || found.plain.is_some()) as u32;
            }
            println!("PROBE {source:?}: synced {synced}, any {any} of 15");
        }
    }
}
