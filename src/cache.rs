//! Likes and playlists are kept on disk: they show at once on start, and a
//! quiet background check then brings them up to date.

use crate::{
    app::{App, Load, View},
    likes::{self, Likes},
    model::{Collection, Source, Track},
    sources,
    store::{self, Config},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    thread,
    time::Duration,
};

const LIBRARY: &str = "cache/library.json";
const LIKED: &str = "cache/liked.json";
const PLAYLISTS: &str = "cache/playlists.json";
const FRESH: &str = "cache/fresh.json";

/// What a service lists before the first track already known: likes made
/// since the last look. Services list the newest first.
fn newly(found: &[Track], old: &[Track]) -> Vec<Track> {
    if old.is_empty() {
        return Vec::new();
    }
    let known: HashSet<&str> = old.iter().map(|t| t.id.as_str()).collect();
    let fresh: Vec<Track> = found.iter().take_while(|t| !known.contains(t.id.as_str())).cloned().collect();
    // Nothing in common means another account, not a burst of likes.
    if fresh.len() == found.len() { Vec::new() } else { fresh }
}

pub type Job = Box<dyn FnOnce(&mut App) + Send>;

pub fn load_fresh() -> Vec<Track> {
    store::load_json(FRESH)
}

/// What the merged list of likes was built from.
pub type LikesStamp = (u64, Vec<Source>);

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Cached {
    /// The service's summary ("Треков: 12"); a change means refetch.
    pub stamp: String,
    pub tracks: Vec<Track>,
}

pub fn key(c: &Collection) -> String {
    format!("{:?}:{}", c.source, c.id)
}

/// Searches and feeds are always fresh; the rest is worth keeping.
fn keeps(c: &Collection) -> bool {
    !(c.id.starts_with("artist:") || c.id == "stream")
}

fn ready<T>(stored: HashMap<Source, T>) -> HashMap<Source, Load<T>> {
    stored.into_iter().map(|(s, v)| (s, Load::Ready(v))).collect()
}

fn only_ready<T>(map: &HashMap<Source, Load<T>>) -> HashMap<Source, &T> {
    map.iter()
        .filter_map(|(s, l)| match l {
            Load::Ready(v) => Some((*s, v)),
            _ => None,
        })
        .collect()
}

pub fn load_library() -> HashMap<Source, Load<Vec<Collection>>> {
    ready(store::load_json(LIBRARY))
}

pub fn load_liked() -> HashMap<Source, Load<Vec<Track>>> {
    ready(store::load_json(LIKED))
}

pub fn load_playlists() -> HashMap<String, Cached> {
    store::load_json(PLAYLISTS)
}

impl App {
    fn save_library(&self) {
        let _ = store::save_json(LIBRARY, &only_ready(&self.libraries));
    }

    fn save_liked(&self) {
        let _ = store::save_json(LIKED, &only_ready(&self.liked));
    }

    /// Takes in a fresh list of a service's likes.
    pub fn keep_liked(&mut self, source: Source, found: Vec<Track>) {
        let old = match self.liked.get(&source) {
            Some(Load::Ready(old)) => old.as_slice(),
            _ => &[],
        };
        // The same list again: nothing to redraw or rewrite.
        if matches!(self.liked.get(&source), Some(Load::Ready(_)))
            && old == found.as_slice()
        {
            if source == Source::Spotify && self.config.spotify_browser { self.save_liked(); }
            return;
        }
        let new = newly(&found, old);
        self.fresh.retain(|t| !new.iter().any(|n| n.same(t)) && (t.source != source || found.iter().any(|f| f.same(t))));
        self.fresh.splice(0..0, new);
        self.fresh.truncate(200);
        let _ = store::save_json(FRESH, &self.fresh);
        self.liked.insert(source, Load::Ready(found));
        self.likes_changed += 1;
        self.save_liked();
        self.refresh_vibe_order();
        if !self.recommend_loading && !self.home.iter().any(|row| row.title == crate::recs::TITLE) {
            self.recommend();
        }
    }

    /// The liked tracks under a filter, rebuilt only when something changed.
    /// Together: new likes first, then Untitled, Spotify, SoundCloud, Yandex.
    pub fn likes(&mut self, filter: Option<Option<Source>>) -> Arc<Likes> {
        let enabled: Vec<Source> = [Source::Spotify, Source::SoundCloud, Source::Yandex]
            .into_iter()
            .filter(|s| self.enabled(*s))
            .collect();
        let stamp = (self.likes_changed, enabled);
        if let Some((known, list)) = self.likes_lists.get(&filter) {
            if *known == stamp {
                return list.clone();
            }
        }
        let of = |source: Source| match self.liked.get(&source).filter(|_| stamp.1.contains(&source)) {
            Some(Load::Ready(tracks)) => tracks.as_slice(),
            _ => &[],
        };
        let mut lists: Vec<&[Track]> = Vec::new();
        match filter {
            None => {
                lists.push(&self.favorites);
                lists.extend(stamp.1.iter().map(|s| of(*s)));
            }
            Some(None) => lists.push(&self.favorites),
            Some(Some(source)) => lists.push(of(source)),
        }
        let list = Arc::new(likes::group(
            self.fresh.iter().filter(|t| filter.is_none() && stamp.1.contains(&t.source)).chain(lists.into_iter().flatten()),
            stamp.1.iter().flat_map(|&source| of(source)),
        ));
        self.likes_lists.insert(filter, (stamp, list.clone()));
        list
    }

    pub fn remote_like(&self, track: &Track, source: Source) -> Option<&Track> {
        let Some(Load::Ready(tracks)) = self.liked.get(&source) else { return None };
        if let Some(exact) = tracks.iter().find(|saved| likes::same_item(saved, track)) {
            return Some(exact);
        }
        if track.source == source && source == Source::SoundCloud {
            return None;
        }
        let mut matches = tracks.iter().filter(|saved| likes::matches_recording(saved, track));
        let first = matches.next()?;
        (source != Source::SoundCloud || matches.next().is_none()).then_some(first)
    }

    pub fn like_revision(&self, source: Source) -> u64 {
        self.like_revisions.get(&source).copied().unwrap_or_default()
    }

    fn bump_like_revision(&mut self, source: Source) -> u64 {
        if source == Source::Spotify { self.spotify_reloading = false; }
        let revision = self.like_revisions.entry(source).or_default();
        *revision += 1;
        *revision
    }

    pub fn receive_likes(&mut self, source: Source, revision: u64, result: crate::http::Result<Vec<Track>>) {
        if self.like_revision(source) != revision || self.pending_likes.contains(&source) {
            return;
        }
        match result {
            Ok(found) => self.keep_liked(source, found),
            Err(error) if matches!(self.liked.get(&source), Some(Load::Loading)) => {
                self.liked.insert(source, Load::Failed(error));
            }
            Err(_) => {}
        }
    }

    pub fn set_remote_like(&mut self, track: Track, source: Source) {
        if !self.pending_likes.insert(source) {
            return;
        }
        let existing = self.remote_like(&track, source).cloned();
        let liked = existing.is_none();
        let revision = self.bump_like_revision(source);
        let config = self.config.clone();
        self.task(move || {
            let result = sources::set_like(&track, source, existing, liked, &config);
            Box::new(move |app| {
                if app.like_revision(source) != revision {
                    return;
                }
                app.bump_like_revision(source);
                app.pending_likes.remove(&source);
                let partial = !matches!(app.liked.get(&source), Some(Load::Ready(_)));
                match result {
                    Ok(track) => {
                        let mut tracks = match app.liked.remove(&source) {
                            Some(Load::Ready(tracks)) => tracks,
                            _ => Vec::new(),
                        };
                        tracks.retain(|saved| !likes::same_item(saved, &track));
                        app.fresh.retain(|saved| !likes::same_item(saved, &track));
                        if liked {
                            tracks.insert(0, track.clone());
                            app.fresh.insert(0, track);
                            app.fresh.truncate(200);
                        }
                        app.liked.insert(source, Load::Ready(tracks));
                        app.likes_changed += 1;
                        app.save_liked();
                        let _ = store::save_json(FRESH, &app.fresh);
                        app.refresh_vibe_order();
                        app.notify(crate::toast::Kind::Success, format!("{} · {}", source.name(), if liked { "Лайк поставлен" } else { "Лайк снят" }));
                    }
                    Err(error) => {
                        if matches!(app.liked.get(&source), Some(Load::Loading)) {
                            app.liked.remove(&source);
                        }
                        app.notify(crate::toast::Kind::Error, error);
                    }
                }
                if partial {
                    app.sync(vec![source]);
                }
            })
        });
    }

    /// Stores a freshly fetched playlist and shows it if it is open.
    fn keep(&mut self, c: &Collection, tracks: Vec<Track>) {
        if let Some((open, state)) = &mut self.collection {
            if open.id == c.id && open.source == c.source {
                *state = Load::Ready(tracks.clone());
            }
        }
        if keeps(c) {
            self.cached.insert(key(c), Cached { stamp: c.subtitle.clone(), tracks });
            let _ = store::save_json(PLAYLISTS, &self.cached);
        }
    }

    /// Shows the stored copy at once, then asks the service for changes.
    pub fn open_collection(&mut self, c: Collection) {
        if c.id == "likes" {
            self.likes_filter = Some(Some(c.source));
            self.open(View::Favorites);
            self.load_likes();
            return;
        }
        let stored = self.cached.get(&key(&c)).map(|s| s.tracks.clone());
        let had_copy = stored.is_some();
        self.collection = Some((c.clone(), stored.map_or(Load::Loading, Load::Ready)));
        self.open(View::Collection);
        let config = self.config.clone();
        let (jobs, ctx) = (self.jobs.clone(), self.ctx.clone());
        self.task(move || {
            let part = c.clone();
            // A long list shows its first tracks while the rest is on the way.
            let found = sources::open(&c, &config, move |tracks| {
                if had_copy || tracks.is_empty() { return; }
                let c = part.clone();
                let _ = jobs.send(Box::new(move |app: &mut App| {
                    if let Some((open, state)) = &mut app.collection {
                        if open.id == c.id && open.source == c.source {
                            *state = Load::Ready(tracks);
                        }
                    }
                }));
                ctx.request_repaint();
            });
            Box::new(move |app| match found {
                Ok(tracks) => app.keep(&c, tracks),
                // The stored copy is better than an error.
                Err(e) if !had_copy => {
                    if let Some((open, state)) = &mut app.collection {
                        if open.id == c.id && open.source == c.source {
                            *state = Load::Failed(e);
                        }
                    }
                }
                Err(_) => {}
            })
        });
    }

    /// Forgets what was stored for an account that signed out.
    pub fn forget(&mut self, source: Source) {
        self.libraries.remove(&source);
        self.forget_likes(source);
        let prefix = format!("{source:?}:");
        self.cached.retain(|k, _| !k.starts_with(&prefix));
        self.save_library();
        let _ = store::save_json(PLAYLISTS, &self.cached);
    }

    pub fn forget_likes(&mut self, source: Source) {
        self.bump_like_revision(source);
        self.pending_likes.remove(&source);
        self.liked.remove(&source);
        self.fresh.retain(|t| t.source != source);
        let _ = store::save_json(FRESH, &self.fresh);
        self.likes_changed += 1;
        self.save_liked();
    }

    /// Search the saved copies before the network response arrives.
    pub fn search_saved_spotify(&self, query: &str) -> Vec<Track> {
        let query = query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let liked = match self.liked.get(&Source::Spotify) {
            Some(Load::Ready(tracks)) => tracks.as_slice(),
            _ => &[],
        };
        let playlists = self.cached.iter().filter(|(key, _)| key.starts_with("Spotify:"));
        let mut ids = HashSet::new();
        let mut matches = Vec::new();
        for track in liked.iter().chain(playlists.flat_map(|(_, c)| &c.tracks)) {
            if track.source != Source::Spotify || !ids.insert(&track.id) { continue; }
            let title = track.title.to_lowercase();
            let artist = track.artist.to_lowercase();
            if words.iter().all(|word| title.contains(word) || artist.contains(word)) {
                matches.push((title != query, !title.starts_with(&query), track));
            }
        }
        matches.sort_by_key(|&(exact, prefix, _)| (exact, prefix));
        matches.into_iter().take(30).map(|(_, _, track)| track.clone()).collect()
    }

    pub fn reload_spotify(&mut self) {
        let source = Source::Spotify;
        if self.spotify_reloading || self.pending_likes.contains(&source) || !self.enabled(source)
            || !sources::likes_signed_in(source, &self.config) { return; }
        let revision = self.bump_like_revision(source);
        self.spotify_reloading = true;
        let previous = self.player.reload_spotify();
        self.task(move || {
            if let Some(playback) = previous { playback.close(); }
            Box::new(move |app| {
                if app.like_revision(source) != revision { return; }
                app.player.warm_spotify();
                app.sync_accounts(vec![source], true);
            })
        });
    }

    pub fn sync(&mut self, accounts: Vec<Source>) {
        self.sync_accounts(accounts, false);
    }

    fn sync_accounts(&mut self, accounts: Vec<Source>, reload: bool) {
        let accounts: Vec<_> =
            accounts.into_iter().filter(|s| self.enabled(*s) && sources::likes_signed_in(*s, &self.config))
                .filter(|s| reload || *s != Source::Spotify || !self.spotify_reloading)
                .map(|s| (s, self.like_revision(s))).collect();
        if accounts.is_empty() {
            if reload { self.spotify_reloading = false; }
            return;
        }
        let (jobs, ctx, config) = (self.jobs.clone(), self.ctx.clone(), self.config.clone());
        let stamps: HashMap<String, String> =
            self.cached.iter().map(|(k, c)| (k.clone(), c.stamp.clone())).collect();
        for account in accounts {
            let (jobs, ctx, config, stamps) = (jobs.clone(), ctx.clone(), config.clone(), stamps.clone());
            // A large browser library is scanned in the background. Its progress
            // should not keep the global loading indicator on for minutes.
            let show_progress = account.0 != Source::Spotify || !config.spotify_browser;
            if show_progress {
                if self.syncing == 0 { self.sync_started = std::time::Instant::now(); }
                self.syncing += 1;
            }
            thread::spawn(move || {
                let send = |job: Job| {
                    let _ = jobs.send(job);
                    ctx.request_repaint();
                };
                let playlists = check(account, &config, &send, reload);
                if show_progress {
                    send(Box::new(|app| app.syncing = app.syncing.saturating_sub(1)));
                }
                // Cache playlist contents after the visible sync has finished.
                for c in playlists {
                    if c.source == Source::Spotify && config.spotify_browser {
                        if !reload || !c.id.starts_with("spotify:playlist:") { continue; }
                        // A sign-out or a new refresh cancels the rest of the batch.
                        let (reply, current) = std::sync::mpsc::channel();
                        send(Box::new(move |app| {
                            let _ = reply.send(app.like_revision(account.0) == account.1);
                        }));
                        if current.recv() != Ok(true) { break; }
                    }
                    if !reload && stamps.get(&key(&c)) == Some(&c.subtitle) { continue; }
                    if let Ok(tracks) = sources::tracks(&c, &config) {
                        send(Box::new(move |app| {
                            if app.like_revision(account.0) == account.1 { app.keep(&c, tracks); }
                        }));
                    }
                    thread::sleep(Duration::from_millis(600));
                }
            });
        }
    }
}

fn check((source, revision): (Source, u64), config: &Config, send: &dyn Fn(Job), reload: bool) -> Vec<Collection> {
    let mut playlists = Vec::new();
    if let Ok(found) = sources::library(source, config) {
        playlists.extend(found.iter().filter(|c| c.id != "likes").cloned());
        send(Box::new(move |app| {
            if app.like_revision(source) != revision { return; }
            if let Some((open, _)) = &mut app.collection {
                if open.source == source {
                    if let Some(fresh) = found.iter().find(|c| c.id == open.id) {
                        open.art.clone_from(&fresh.art);
                    }
                }
            }
            app.libraries.insert(source, Load::Ready(found));
            app.save_library();
        }));
    }
    let found = if source == Source::Spotify && config.spotify_browser {
        crate::spotify_browser::liked(|tracks| {
            send(Box::new(move |app| {
                if app.like_revision(source) != revision || !app.config.spotify_browser { return; }
                let existing = match app.liked.get(&source) {
                    Some(Load::Ready(list)) => list.len(),
                    _ => 0,
                };
                if tracks.len() > existing {
                    app.liked.insert(source, Load::Ready(tracks));
                    app.likes_changed += 1;
                }
            }));
        })
    } else {
        sources::tracks(&Collection::new(source, "likes", ""), config)
    };
    send(Box::new(move |app| {
        if app.like_revision(source) != revision { return; }
        if reload {
            app.spotify_reloading = false;
            match &found {
                Ok(tracks) => app.notify(crate::toast::Kind::Success, format!("Spotify · {} {}", tracks.len(), crate::i18n::tr("треков сохранено"))),
                Err(error) => app.notify(crate::toast::Kind::Error, error.clone()),
            }
        }
        app.receive_likes(source, revision, found);
    }));
    playlists
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_likes_are_the_ones_on_top() {
        let t = |id: &str| Track {
            source: Source::Spotify,
            id: id.into(),
            title: String::new(),
            artist: String::new(),
            duration: 0.0,
            art: None,
            url: String::new(),
        };
        let ids = |v: Vec<Track>| v.into_iter().map(|t| t.id).collect::<Vec<_>>();
        // A longer list than before adds older likes at the end: not new.
        assert_eq!(ids(newly(&[t("n"), t("a"), t("b"), t("old")], &[t("a"), t("b")])), ["n"]);
        assert!(newly(&[t("a")], &[]).is_empty());
        assert!(newly(&[t("x"), t("y")], &[t("a")]).is_empty());
    }
}
