use crate::{model::{Source, Track}, names};
use std::collections::{HashMap, HashSet};

#[derive(Eq, Hash, PartialEq)]
struct Recording {
    title: String,
    artists: Vec<String>,
}

fn words(text: &str) -> String {
    text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Recording {
    fn of(track: &Track) -> Option<Self> {
        let mut title = words(&track.title);
        if track.source == Source::YouTube {
            for suffix in [" (official audio)", " (official video)", " (official music video)", " (lyric video)"] {
                if title.ends_with(suffix) {
                    title.truncate(title.len() - suffix.len());
                    break;
                }
            }
        }
        let credit = track.artist.to_lowercase();
        let mut artists: Vec<_> = names::split(&credit).into_iter().map(words).collect();
        artists.sort_unstable();
        artists.dedup();
        (!title.is_empty() && !artists.is_empty() && track.duration.is_finite() && track.duration > 0.0)
            .then_some(Self { title, artists })
    }
}

fn duration_matches(a: &Track, b: &Track) -> bool {
    (a.duration - b.duration).abs() <= 3.0
}

pub fn same_item(a: &Track, b: &Track) -> bool {
    a.source == b.source && ((!a.id.is_empty() && a.id == b.id)
        || (a.source == Source::SoundCloud && !a.url.is_empty() && a.url == b.url))
}

pub fn same_recording(a: &Track, b: &Track) -> bool {
    same_item(a, b) || (a.source != Source::SoundCloud && b.source != Source::SoundCloud
        && matches_recording(a, b))
}

pub fn matches_recording(a: &Track, b: &Track) -> bool {
    duration_matches(a, b) && Recording::of(a).is_some_and(|key| Recording::of(b) == Some(key))
}

pub fn search_query(track: &Track) -> String {
    let title = Recording::of(track).map_or_else(|| track.title.clone(), |recording| recording.title);
    format!("{} {title}", track.artist)
}

pub struct Likes {
    pub tracks: Vec<Track>,
    pub services: Vec<Vec<Source>>,
}

pub fn group<'a>(
    tracks: impl Iterator<Item = &'a Track>,
    remote: impl Iterator<Item = &'a Track>,
) -> Likes {
    let mut list = Vec::<Track>::new();
    let mut items = HashSet::new();
    let mut uploads = HashSet::new();
    let mut rows = HashMap::<Recording, Vec<usize>>::new();
    for track in tracks {
        if (!track.id.is_empty() && !items.insert((track.source, track.id.as_str())))
            || (track.source == Source::SoundCloud && !track.url.is_empty() && !uploads.insert(track.url.as_str()))
        {
            continue;
        }
        if track.source != Source::SoundCloud {
            if let Some(key) = Recording::of(track) {
                let group = rows.entry(key).or_default();
                if group.iter().any(|&i| duration_matches(&list[i], track)) {
                    continue;
                }
                group.push(list.len());
            }
        }
        list.push(track.clone());
    }

    let mut services = vec![Vec::new(); list.len()];
    let index: HashMap<_, _> = list.iter().enumerate()
        .filter(|(_, track)| !track.id.is_empty())
        .map(|(i, track)| ((track.source, track.id.as_str()), i)).collect();
    let uploads: HashMap<_, _> = list.iter().enumerate()
        .filter(|(_, track)| track.source == Source::SoundCloud && !track.url.is_empty())
        .map(|(i, track)| (track.url.as_str(), i)).collect();
    for track in remote {
        if let Some(&i) = index.get(&(track.source, track.id.as_str())).or_else(|| {
            (track.source == Source::SoundCloud).then(|| uploads.get(track.url.as_str())).flatten()
        }) {
            add_service(&mut services[i], track.source);
        } else if track.source != Source::SoundCloud {
            if let Some(group) = Recording::of(track).and_then(|key| rows.get(&key)) {
                if let Some(&i) = group.iter().find(|&&i| duration_matches(&list[i], track)) {
                    add_service(&mut services[i], track.source);
                }
            }
        }
    }
    for badges in &mut services {
        badges.sort_by_key(|source| Source::ACCOUNTS.iter().position(|s| s == source));
    }
    Likes { tracks: list, services }
}

fn add_service(badges: &mut Vec<Source>, source: Source) {
    if !badges.contains(&source) {
        badges.push(source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_recordings_and_keeps_each_soundcloud_upload_and_version() {
        let track = |source, id: &str, title: &str, duration| Track {
            source, id: id.into(), title: title.into(), artist: "Artist".into(), duration,
            art: None, url: if source == Source::SoundCloud { format!("https://soundcloud.com/artist/{id}") } else { String::new() },
        };
        let spotify = track(Source::Spotify, "s", "Song", 180.0);
        let yandex = track(Source::Yandex, "y", "song", 182.0);
        let video = track(Source::YouTube, "v", "Song (Official Audio)", 181.0);
        let live = track(Source::Spotify, "l", "Song (Live)", 180.0);
        let longer = track(Source::Spotify, "long", "Song", 190.0);
        let sc1 = track(Source::SoundCloud, "1", "Song", 180.0);
        let sc2 = track(Source::SoundCloud, "2", "Song", 180.0);
        let tracks = [&video, &spotify, &yandex, &live, &longer, &sc1, &sc2, &sc1];
        let result = group(tracks.into_iter(), [&spotify, &yandex, &sc1].into_iter());
        assert_eq!(result.tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["v", "l", "long", "1", "2"]);
        assert_eq!(result.services[0], [Source::Yandex, Source::Spotify]);
        assert_eq!(result.services[3], [Source::SoundCloud]);
        assert!(result.services[4].is_empty());
        let filtered = group([&yandex].into_iter(), [&spotify, &yandex, &sc1].into_iter());
        assert_eq!(filtered.services[0], [Source::Yandex, Source::Spotify]);
    }
}
