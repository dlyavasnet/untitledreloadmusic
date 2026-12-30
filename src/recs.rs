//! The player's own recommendations: what is heard most, asked about on the
//! service it came from, and mixed together.

use std::{
    collections::{HashMap, HashSet},
    thread,
};

use crate::{
    model::{Source, Track},
    names,
    store::{self, Config},
};

pub const TITLE: &str = "Рекомендации для вас";
const CACHE: &str = "cache/recs.json";
const SEEDS: usize = 6;

pub fn stored() -> Vec<Track> {
    store::load_json(CACHE)
}

pub fn keep(tracks: &Vec<Track>) {
    let _ = store::save_json(CACHE, tracks);
}

fn main_artist(t: &Track) -> String {
    names::split(&t.artist).into_iter().next().unwrap_or_default().to_lowercase()
}

/// One recent track for each of the artists heard most. A recent play weighs
/// more than an old one, and a like adds to it.
pub fn seeds(recent: &[Track], liked: &[Track]) -> Vec<Track> {
    let mut weight: HashMap<String, f32> = HashMap::new();
    for (i, t) in recent.iter().enumerate() {
        *weight.entry(main_artist(t)).or_default() += 2.0 / (1.0 + i as f32 / 20.0);
    }
    for (i, t) in liked.iter().enumerate() {
        *weight.entry(main_artist(t)).or_default() += 0.6 / (1.0 + i as f32 / 80.0);
    }
    let mut seen = HashSet::new();
    let mut picked: Vec<&Track> = recent.iter().chain(liked).filter(|t| {
        !main_artist(t).is_empty() && seen.insert((t.source, main_artist(t)))
    }).collect();
    picked.sort_by(|a, b| {
        let of = |t: &Track| weight.get(&main_artist(t)).copied().unwrap_or_default();
        of(b).total_cmp(&of(a))
    });
    let mut selected = Vec::new();
    let mut platforms = HashSet::new();
    let mut artists = HashSet::new();
    // Give each represented library a seed before adding the strongest remaining artists.
    for track in &picked {
        if platforms.insert(track.source) {
            artists.insert(main_artist(track));
            selected.push((*track).clone());
        }
    }
    for track in picked {
        if selected.len() >= SEEDS { break; }
        if artists.insert(main_artist(track)) {
            selected.push(track.clone());
        }
    }
    selected
}

fn similar(seed: &Track, config: &Config) -> Vec<Track> {
    let found = match seed.source {
        Source::Spotify => crate::spotify::station(&seed.id),
        Source::Yandex => crate::yandex::similar(&seed.id, &config.yandex_token),
        Source::SoundCloud => crate::soundcloud::related(&seed.id),
        Source::YouTube => crate::sources::youtube_mix(&seed.id),
    };
    found.unwrap_or_default()
}

/// Takes from each list in turn, leaving out what is already known and never
/// letting one artist fill the shelf.
pub fn mix(lists: Vec<Vec<Track>>, known: &[Track], limit: usize) -> Vec<Track> {
    let name = |t: &Track| format!("{}|{}", main_artist(t), t.title.to_lowercase());
    let mut seen: HashSet<String> = known.iter().map(name).collect();
    let mut by_artist: HashMap<String, usize> = HashMap::new();
    let mut lists: Vec<_> = lists.into_iter().map(Vec::into_iter).collect();
    let mut out = Vec::new();
    loop {
        let mut any = false;
        for list in &mut lists {
            let next = list.find(|t| {
                let count = by_artist.get(&main_artist(t)).copied().unwrap_or_default();
                count < 2 && seen.insert(name(t))
            });
            if let Some(t) = next {
                any = true;
                *by_artist.entry(main_artist(&t)).or_default() += 1;
                out.push(t);
                if out.len() == limit {
                    return out;
                }
            }
        }
        if !any {
            return out;
        }
    }
}

pub fn build(seeds: Vec<Track>, known: &[Track], config: &Config) -> Vec<Track> {
    let queries: Vec<String> = seeds.iter().filter_map(|seed| names::split(&seed.artist).into_iter().next().map(str::to_owned)).collect();
    let jobs: Vec<_> = seeds.into_iter().map(|seed| {
        let config = config.clone();
        let known = known.to_vec();
        thread::spawn(move || {
            let mut found = similar(&seed, &config);
            let fresh = mix(vec![found.clone()], &known, 30);
            if fresh.len() < 5 {
                // Some station endpoints are unavailable to a signed-in account.
                // Search the artist's catalog for additional releases.
                let artist = names::split(&seed.artist).into_iter().next().unwrap_or_default();
                if !artist.is_empty() {
                    found.extend(crate::sources::search(seed.source, artist, &config).unwrap_or_default());
                }
            }
            found
        })
    }).collect();
    let mut lists: Vec<_> = jobs.into_iter().filter_map(|j| j.join().ok()).collect();
    let initial = mix(lists.clone(), known, 30);
    if initial.len() >= 12 || queries.is_empty() { return initial; }
    let jobs: Vec<_> = Source::ALL.into_iter().filter(|source| {
        !config.disabled.contains(source) && (!Source::ACCOUNTS.contains(source) || *source == Source::SoundCloud
            || crate::sources::signed_in(*source, config))
    }).enumerate().map(|(i, source)| {
        let config = config.clone();
        let query = queries[i % queries.len()].clone();
        thread::spawn(move || crate::sources::search(source, &query, &config).unwrap_or_default())
    }).collect();
    lists.extend(jobs.into_iter().filter_map(|job| job.join().ok()));
    mix(lists, known, 30)
}

/// Pick a catalog seed with a preference-weighted lottery, retaining some
/// exploration. A rejected track has zero weight.
fn choose_seed<'a>(pool: &'a [Track], profile: &crate::taste::Profile, entropy: u64) -> Option<&'a Track> {
    let weights: Vec<f64> = pool.iter().map(|track| profile.weight(track)).collect();
    let sum: f64 = weights.iter().sum();
    if sum <= 0.0 { return None; }
    let fraction = (entropy >> 11) as f64 / (1_u64 << 53) as f64;
    let mut target = fraction * sum;
    for (track, weight) in pool.iter().zip(weights) {
        if weight > 0.0 && target < weight { return Some(track); }
        target -= weight;
    }
    pool.iter().rev().find(|track| profile.weight(track) > 0.0)
}

pub fn vibe(mut pool: Vec<Track>, excluded: &[Track], profile: &crate::taste::Profile, config: &Config) -> Vec<Track> {
    let mut random = [0; 8];
    let entropy = if getrandom::fill(&mut random).is_ok() {
        u64::from_ne_bytes(random)
    } else {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64
    };
    pool.retain(|track| !profile.avoid(track));
    profile.rank(&mut pool);
    let mut seen = HashSet::new();
    let artists: Vec<_> = pool.iter().filter(|track| {
        let artist = main_artist(track);
        !artist.is_empty() && seen.insert(artist)
    }).take(48).cloned().collect();

    let available = Source::ALL.into_iter().filter(|source| {
        !config.disabled.contains(source) && match source {
            Source::Yandex | Source::Spotify => crate::sources::signed_in(*source, config),
            Source::SoundCloud | Source::YouTube => true,
        }
    });
    let jobs: Vec<_> = available.enumerate().map(|(i, source)| {
        let draw = entropy.rotate_left((i * 13) as u32);
        let mut seen = HashSet::new();
        let seeds: Vec<_> = pool.iter().filter(|track| track.source == source
            && !track.id.is_empty() && seen.insert(main_artist(track)))
            .take(32).cloned().collect();
        let seed = choose_seed(&seeds, profile, draw).cloned();
        let global = choose_seed(&artists, profile, draw.rotate_left(21));
        let query = seed.as_ref().or(global)
            .and_then(|track| names::split(&track.artist).into_iter().next())
            .unwrap_or("popular music").to_owned();
        let other: Vec<_> = artists.iter().filter(|track| main_artist(track) != query.to_lowercase()).cloned().collect();
        let next_query = choose_seed(&other, profile, draw.rotate_left(39))
            .and_then(|track| names::split(&track.artist).into_iter().next())
            .unwrap_or(&query).to_owned();
        let config = config.clone();
        let profile = profile.clone();
        let excluded = excluded.to_vec();
        thread::spawn(move || {
            let mut tracks = seed.as_ref().filter(|seed| seed.source != Source::YouTube)
                .map(|seed| similar(seed, &config)).unwrap_or_default();
            let available = |track: &Track| track.source == source && !profile.avoid(track)
                && !excluded.iter().any(|old| crate::likes::same_recording(old, track));
            tracks.retain(available);
            if tracks.len() < 9 {
                tracks.extend(crate::sources::search(source, &query, &config).unwrap_or_default());
                if next_query != query {
                    tracks.extend(crate::sources::search(source, &next_query, &config).unwrap_or_default());
                }
            }
            tracks.retain(available);
            profile.rank(&mut tracks);
            tracks
        })
    }).collect();
    let mut lists: Vec<_> = jobs.into_iter().filter_map(|job| job.join().ok()).collect();
    if !lists.is_empty() {
        let shift = entropy as usize % lists.len();
        lists.rotate_left(shift);
    }
    balance_sources(lists, excluded)
}

fn balance_sources(mut lists: Vec<Vec<Track>>, queued: &[Track]) -> Vec<Track> {
    let mut seen: HashSet<_> = queued.iter().map(|track| (track.source, track.id.clone())).collect();
    let mut out: Vec<Track> = Vec::new();
    while out.len() < 36 {
        let before = out.len();
        for list in &mut lists {
            list.retain(|track| !track.id.is_empty() && !seen.contains(&(track.source, track.id.clone()))
                && !out.iter().chain(queued).any(|old| crate::likes::same_recording(old, track)));
            let last_artists: Vec<_> = out.iter().rev().chain(queued.iter().rev()).take(3).map(main_artist).collect();
            let index = list.iter().position(|track| !last_artists.contains(&main_artist(track)))
                .or_else(|| (!list.is_empty()).then_some(0));
            if let Some(index) = index {
                let track = list.remove(index);
                seen.insert((track.source, track.id.clone()));
                out.push(track);
                if out.len() == 36 { break; }
            }
        }
        if out.len() == before { break; }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(artist: &str, title: &str) -> Track {
        Track {
            source: Source::Spotify,
            id: format!("{artist}-{title}"),
            title: title.into(),
            artist: artist.into(),
            duration: 0.0,
            art: None,
            url: String::new(),
        }
    }

    #[test]
    fn the_most_heard_lead_and_the_known_are_left_out() {
        let recent = [t("b", "1"), t("a", "1"), t("a", "2")];
        assert_eq!(seeds(&recent, &[])[0].artist, "a");
        let got = mix(vec![vec![t("a", "1"), t("x", "1"), t("x", "2"), t("x", "3")], vec![t("y", "1")]], &recent, 10);
        assert_eq!(got.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["x-1", "y-1", "x-2"]);
    }

    #[test]
    fn vibe_interleaves_platforms_and_skips_tracks_already_in_the_queue() {
        let make = |source, title| Track { source, ..t("artist", title) };
        let yandex = make(Source::Yandex, "wave");
        let spotify = make(Source::Spotify, "liked");
        let soundcloud = make(Source::SoundCloud, "upload");
        let youtube = make(Source::YouTube, "mix");
        let queued = [make(Source::Yandex, "already played")];
        let lists = vec![
            vec![queued[0].clone(), yandex.clone(), yandex.clone()],
            vec![spotify.clone()],
            vec![soundcloud.clone()],
            vec![youtube.clone()],
        ];
        assert_eq!(balance_sources(lists, &queued), vec![yandex, spotify, soundcloud, youtube]);
    }

    #[test]
    #[ignore = "uses the saved service connections and makes read-only catalog requests"]
    fn live_vibe() {
        let config = store::load_config();
        let recent = store::load_tracks("recent.json");
        let mut excluded = stored();
        excluded.extend(recent.iter().take(10).cloned());
        let profile = crate::taste::Taste::load().profile(&recent, &store::load_tracks("favorites.json"));
        let tracks = vibe(recent, &excluded, &profile, &config);
        assert!(!tracks.is_empty());
        assert!(tracks.iter().all(|track| !excluded.iter().any(|old| crate::likes::same_recording(old, track))));
        let sources: HashSet<_> = tracks.iter().map(|track| track.source).collect();
        assert!(sources.iter().all(|source| !config.disabled.contains(source)));
        for source in Source::ALL.into_iter().filter(|source| sources.contains(source)) {
            println!("{}", source.name());
        }
    }
}
