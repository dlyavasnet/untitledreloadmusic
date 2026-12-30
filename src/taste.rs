//! Local listening feedback used by the personal Vibe mix.
use crate::{model::{Source, Track}, names, store};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const FILE: &str = "vibe-taste.json";
const MAX_EVENTS: usize = 2000;
const DAY: f64 = 86_400.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum Outcome {
    Completed,
    Listened,
    Skipped,
}

#[derive(Clone, Copy)]
pub enum End {
    Finished,
    Switched,
    Interrupted,
}

#[derive(Clone, Serialize, Deserialize)]
struct Feedback {
    track: Track,
    outcome: Outcome,
    seconds: f64,
    duration: f64,
    at: u64,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Taste {
    events: Vec<Feedback>,
    #[serde(default)]
    disliked: Vec<Track>,
}

/// A playback observation measures advancement of the actual audio clock.
pub struct Listening {
    pub track: Track,
    heard: f64,
    duration: f64,
    last: Option<(f64, Instant)>,
}

impl Listening {
    pub fn new(track: Track) -> Self {
        Self::resume(track, 0.0)
    }

    pub fn resume(track: Track, heard: f64) -> Self {
        Self { duration: track.duration.max(0.0), track, heard: heard.max(0.0), last: None }
    }

    pub fn seconds(&self) -> f64 {
        self.heard
    }

    /// Long enough to go into the listening history.
    pub fn played(&self) -> bool {
        crate::plays::counts(self.heard, self.duration)
    }

    pub fn discontinuity(&mut self) {
        self.last = None;
    }

    pub fn sample(&mut self, position: f64, duration: f64, playing: bool, now: Instant) {
        if duration.is_finite() && duration > 0.0 {
            self.duration = duration;
        }
        if !playing || !position.is_finite() || position < 0.0 {
            self.last = None;
            return;
        }
        if let Some((previous, at)) = self.last {
            let passed = now.saturating_duration_since(at).as_secs_f64();
            let delta = position - previous;
            // Keep the old timestamp while the backend still reports the same
            // position. Spotify updates its clock less often than our UI.
            if delta.abs() < 0.001 && passed < 8.0 {
                return;
            }
            // A jump in position is a seek, not time spent listening.
            if delta > 0.0 && delta <= passed * 1.25 + 1.0 {
                self.heard += delta;
            }
        }
        self.last = Some((position, now));
    }

    fn outcome(&self, end: End) -> Option<Outcome> {
        let fraction = if self.duration > 0.0 { self.heard / self.duration } else { 0.0 };
        if matches!(end, End::Finished) && (fraction >= 0.70 || self.duration == 0.0 && self.heard >= 30.0) {
            Some(Outcome::Completed)
        } else if matches!(end, End::Switched) && self.heard >= 0.75
            && if self.duration > 0.0 { fraction < 0.5 } else { self.heard < 30.0 }
        {
            Some(Outcome::Skipped)
        } else if self.heard >= 20.0 || fraction >= 0.5 && self.heard >= 5.0 {
            Some(Outcome::Listened)
        } else {
            None
        }
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn words(text: &str) -> String {
    text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn artist(track: &Track) -> String {
    words(names::split(&track.artist).first().copied().unwrap_or_default())
}

fn recording(track: &Track) -> String {
    if track.source == Source::SoundCloud {
        return format!("soundcloud:{}", if track.id.is_empty() { &track.url } else { &track.id });
    }
    let mut title = words(&track.title);
    if track.source == Source::YouTube {
        for suffix in [" (official audio)", " (official video)", " (official music video)", " (lyric video)"] {
            if title.ends_with(suffix) {
                title.truncate(title.len() - suffix.len());
                break;
            }
        }
    }
    let mut artists: Vec<_> = names::split(&track.artist).into_iter().map(words).collect();
    artists.sort_unstable();
    artists.dedup();
    format!("{}|{title}", artists.join(","))
}

fn blocked(disliked: &[Track], track: &Track) -> bool {
    disliked.iter().any(|old| crate::likes::same_item(old, track)
        || recording(old) == recording(track)
        || crate::likes::matches_recording(old, track))
}

#[derive(Default, Clone)]
pub struct Profile {
    artists: HashMap<String, f64>,
    tracks: HashMap<String, f64>,
    disliked: Vec<Track>,
}

impl Profile {
    fn add(&mut self, track: &Track, song: f64, style: f64) {
        let name = artist(track);
        if !name.is_empty() {
            let score = self.artists.entry(name).or_default();
            *score = (*score + style).clamp(-8.0, 8.0);
        }
        let score = self.tracks.entry(recording(track)).or_default();
        *score = (*score + song).clamp(-8.0, 8.0);
    }

    pub fn score(&self, track: &Track) -> f64 {
        let artist_score = self.artists.get(&artist(track)).copied().unwrap_or_default().clamp(-8.0, 8.0);
        let track_score = self.tracks.get(&recording(track)).copied().unwrap_or_default().clamp(-8.0, 8.0);
        artist_score + track_score
    }

    pub fn avoid(&self, track: &Track) -> bool {
        blocked(&self.disliked, track)
            || self.tracks.get(&recording(track)).is_some_and(|score| *score <= -3.0)
    }

    /// Positive signals increase the chance of picking a seed; exploration
    /// keeps a small chance for unfamiliar artists.
    pub fn weight(&self, track: &Track) -> f64 {
        if self.avoid(track) { 0.0 } else { (self.score(track) * 0.24).exp().clamp(0.08, 12.0) }
    }

    pub fn rank(&self, tracks: &mut [Track]) {
        tracks.sort_by_cached_key(|track| std::cmp::Reverse((self.score(track) * 1000.0).round() as i32));
    }

    /// Reorder the remaining automatic selections without moving tracks the
    /// listener explicitly queued or changing the mix's platform distribution.
    pub fn reorder(&self, remaining: &mut [Track], preceding: &[Track], pinned: &HashSet<(Source, String)>) {
        let pinned = |track: &Track| pinned.contains(&(track.source, track.id.clone()));
        let mut platforms: HashMap<Source, Vec<Track>> = HashMap::new();
        for track in remaining.iter().filter(|track| !pinned(track)) {
            platforms.entry(track.source).or_default().push(track.clone());
        }
        for tracks in platforms.values_mut() {
            self.rank(tracks);
        }
        let mut last: std::collections::VecDeque<_> = preceding.iter().rev().take(2).map(artist).collect();
        for slot in remaining {
            if !pinned(slot) {
                let tracks = platforms.get_mut(&slot.source).unwrap();
                let index = tracks.iter().position(|track| !last.contains(&artist(track))).unwrap_or(0);
                *slot = tracks.remove(index);
            }
            last.push_front(artist(slot));
            last.truncate(2);
        }
    }
}

impl Taste {
    pub fn load() -> Self {
        store::load_json(FILE)
    }

    pub fn is_disliked(&self, track: &Track) -> bool {
        blocked(&self.disliked, track)
    }

    pub fn set_disliked(&mut self, track: &Track, disliked: bool) -> std::io::Result<()> {
        if self.is_disliked(track) == disliked {
            return Ok(());
        }
        let previous = self.disliked.clone();
        if disliked {
            self.disliked.push(track.clone());
        } else {
            self.disliked.retain(|old| !blocked(std::slice::from_ref(old), track));
        }
        if let Err(error) = store::save_json(FILE, self) {
            self.disliked = previous;
            return Err(error);
        }
        Ok(())
    }

    pub fn record(&mut self, listening: Listening, end: End) -> bool {
        let Some(outcome) = listening.outcome(end) else { return false };
        self.events.push(Feedback {
            track: listening.track,
            outcome,
            seconds: listening.heard,
            duration: listening.duration,
            at: now(),
        });
        if self.events.len() > MAX_EVENTS {
            self.events.drain(..self.events.len() - MAX_EVENTS);
        }
        let _ = store::save_json(FILE, self);
        true
    }

    pub fn profile(&self, recent: &[Track], liked: &[Track]) -> Profile {
        let mut profile = Profile { disliked: self.disliked.clone(), ..Default::default() };
        for (i, track) in recent.iter().enumerate() {
            profile.add(track, 0.0, 0.15 / (1.0 + i as f64 / 20.0));
        }
        for weight in profile.artists.values_mut() {
            *weight = weight.min(2.0);
        }
        let mut seen = HashSet::new();
        let mut liked_artists: HashMap<String, usize> = HashMap::new();
        for track in liked.iter().filter(|track| seen.insert(recording(track))) {
            profile.add(track, 4.0, 0.0);
            *liked_artists.entry(artist(track)).or_default() += 1;
        }
        for (name, count) in liked_artists {
            let score = profile.artists.entry(name).or_default();
            *score += (0.8 * (count as f64).sqrt()).min(4.0);
        }
        let time = now();
        for event in &self.events {
            let age = time.saturating_sub(event.at) as f64;
            let freshness = 0.5_f64.powf(age / (45.0 * DAY));
            let (song, style) = match event.outcome {
                Outcome::Completed => (3.0, 1.5),
                Outcome::Listened => (0.6, 0.3),
                Outcome::Skipped => {
                    let fraction = if event.duration > 0.0 { (event.seconds / event.duration).clamp(0.0, 1.0) } else { 0.0 };
                    (-3.0 - (1.0 - fraction) * 1.5, -0.6 - (1.0 - fraction) * 0.8)
                }
            };
            profile.add(&event.track, song * freshness, style * freshness);
        }
        for track in &self.disliked {
            profile.add(track, -8.0, -1.0);
        }
        profile
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn track(id: &str, artist: &str) -> Track {
        Track { source: Source::Spotify, id: id.into(), title: id.into(), artist: artist.into(),
            duration: 100.0, art: None, url: String::new() }
    }

    #[test]
    fn explicit_dislike_survives_reload_and_positive_feedback() {
        let rejected = track("disliked", "artist");
        let mut other_platform = rejected.clone();
        other_platform.source = Source::Yandex;
        other_platform.id = "different-id".into();
        let taste = Taste { disliked: vec![rejected.clone()], ..Default::default() };
        let reloaded: Taste = serde_json::from_slice(&serde_json::to_vec(&taste).unwrap()).unwrap();
        let profile = reloaded.profile(&[], &[rejected]);
        assert!(profile.avoid(&other_platform));
        assert_eq!(profile.weight(&other_platform), 0.0);
        assert!(!profile.avoid(&track("another", "artist")));
        let old: Taste = serde_json::from_str(r#"{"events":[]}"#).unwrap();
        assert!(old.disliked.is_empty());
    }

    #[test]
    fn seeks_and_pauses_are_not_counted_as_listening() {
        let mut listen = Listening::new(track("song", "artist"));
        let start = Instant::now();
        listen.sample(0.0, 100.0, true, start);
        listen.sample(5.0, 100.0, true, start + Duration::from_secs(5));
        listen.sample(95.0, 100.0, true, start + Duration::from_secs(6));
        listen.sample(95.0, 100.0, false, start + Duration::from_secs(7));
        listen.sample(99.0, 100.0, true, start + Duration::from_secs(20));
        assert_eq!(listen.heard, 5.0);
        assert_eq!(listen.outcome(End::Finished), None);
        assert_eq!(listen.outcome(End::Switched), Some(Outcome::Skipped));
        assert_eq!(listen.outcome(End::Interrupted), None);
    }

    #[test]
    fn a_completed_track_can_span_multiple_app_sessions() {
        let start = Instant::now();
        let mut listen = Listening::resume(track("song", "artist"), 65.0);
        listen.sample(65.0, 100.0, true, start);
        listen.sample(99.0, 100.0, true, start + Duration::from_secs(34));
        assert_eq!(listen.outcome(End::Finished), Some(Outcome::Completed));
    }

    #[test]
    fn repeated_skips_can_change_an_established_artist_preference() {
        let likes: Vec<_> = (0..100).map(|i| track(&format!("liked-{i}"), "artist")).collect();
        let skipped = track("skipped", "artist");
        let before = Taste::default().profile(&[], &likes);
        let taste = Taste { events: (0..5).map(|_| Feedback {
            track: skipped.clone(), outcome: Outcome::Skipped, seconds: 5.0, duration: 100.0, at: now(),
        }).collect(), ..Default::default() };
        let after = taste.profile(&[], &likes);
        let new_song = track("other", "artist");
        assert!(before.score(&new_song) > 0.0);
        assert!(after.score(&new_song) < 0.0);
        assert!(after.avoid(&skipped));
    }

    #[test]
    fn adaptive_queue_keeps_platform_slots_and_explicit_additions() {
        let favourite = track("good", "preferred");
        let manual = track("manual", "unknown");
        let mut other_service = track("other", "different");
        other_service.source = Source::YouTube;
        let mut queue = vec![track("neutral", "unknown"), other_service.clone(), manual.clone(), favourite.clone()];
        let profile = Taste::default().profile(&[], &[favourite.clone()]);
        let pinned = HashSet::from([(manual.source, manual.id.clone())]);
        profile.reorder(&mut queue, &[], &pinned);
        assert_eq!(queue[0], favourite);
        assert_eq!(queue[1], other_service);
        assert_eq!(queue[2], manual);
    }

    #[test]
    fn completions_and_likes_outrank_skips() {
        let liked = track("liked", "fav");
        let complete = track("complete", "fav");
        let skipped = track("skip", "other");
        let mut listen = Listening::new(complete.clone());
        let start = Instant::now();
        listen.sample(0.0, 100.0, true, start);
        listen.sample(95.0, 100.0, true, start + Duration::from_secs(95));
        assert_eq!(listen.outcome(End::Finished), Some(Outcome::Completed));
        let taste = Taste { events: vec![
            Feedback { track: complete, outcome: Outcome::Completed, seconds: 95.0, duration: 100.0, at: now() },
            Feedback { track: skipped.clone(), outcome: Outcome::Skipped, seconds: 3.0, duration: 100.0, at: now() },
        ], ..Default::default() };
        let profile = taste.profile(&[], &[liked.clone()]);
        assert!(profile.score(&track("new", "fav")) > profile.score(&track("new", "other")));
        assert!(profile.score(&liked) > profile.score(&track("unknown", "unknown")));
        assert!(profile.avoid(&skipped));
        assert_eq!(profile.weight(&skipped), 0.0);
    }
}
