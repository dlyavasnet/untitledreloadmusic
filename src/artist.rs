//! Artist cards: one page per artist, with a tab and a listener count for each
//! service that knows the name.

use std::collections::{HashMap, HashSet};

use crate::{
    app::{App, Load, View},
    model::{Collection, Source, Track},
    store::Config,
};

pub const MONTHLY: &str = "слушателей в месяц";
pub const FOLLOWERS: &str = "подписчиков";

/// How a track or an album came out.
#[derive(Clone, Default)]
pub struct Release {
    /// «2023-11-17», a bare year, or empty.
    pub date: String,
    pub label: String,
    /// What the author wrote about it (SoundCloud).
    pub about: String,
}

#[derive(Clone)]
pub struct Item {
    pub track: Track,
    pub release: Release,
}

#[derive(Clone)]
pub struct Record {
    pub collection: Collection,
    pub release: Release,
    /// Ids or addresses of the known songs, and how many there are in all.
    pub songs: Vec<String>,
    pub size: usize,
}

/// Everything a service has of an artist.
#[derive(Clone, Default)]
pub struct Catalog {
    pub tracks: Vec<Item>,
    pub albums: Vec<Record>,
}

impl Catalog {
    /// A song that is on an album is not listed a second time on its own, and
    /// a release of one song is not listed as an album.
    pub fn tidy(mut self) -> Self {
        let on_album: HashSet<&str> =
            self.albums.iter().filter(|a| a.size > 1).flat_map(|a| a.songs.iter().map(String::as_str)).collect();
        let held = |i: &Item| on_album.contains(i.track.id.as_str()) || on_album.contains(i.track.url.as_str());
        // The single of an album song is another recording entry with its title.
        let titles: HashSet<String> = self.tracks.iter().filter(|i| held(i)).map(|i| plain(&i.track.title)).collect();
        self.tracks.retain(|i| !held(i) && !titles.contains(&plain(&i.track.title)));
        let shown: HashSet<String> = self.tracks.iter().map(|i| plain(&i.track.title)).collect();
        let listed: HashSet<&str> =
            self.tracks.iter().flat_map(|i| [i.track.id.as_str(), i.track.url.as_str()]).collect();
        self.albums.retain(|a| {
            let name = plain(&a.collection.title);
            let there = a.songs.iter().any(|s| listed.contains(s.as_str()));
            a.size > 1 || !(there || shown.contains(&name) || titles.contains(&name))
        });
        self
    }
}

/// What one service says about an artist.
#[derive(Clone)]
pub struct Side {
    pub name: String,
    pub art: Option<String>,
    /// Yandex's generated cover, used after all profile photos are checked.
    pub fallback_art: Option<String>,
    /// The wide picture of the profile page.
    pub banner: Option<String>,
    /// A number and what it counts.
    pub stat: Option<(u64, &'static str)>,
    /// The most played, up to ten.
    pub tracks: Vec<Track>,
    /// The service's own id, to ask for the rest.
    pub key: String,
}

pub struct Page {
    pub name: String,
    pub active: Source,
    pub sides: Vec<(Source, Load<Side>)>,
    pub catalogs: HashMap<Source, Load<Catalog>>,
    /// Ten tracks of the top instead of five.
    pub more: bool,
}

impl Page {
    pub fn side(&self, source: Source) -> Option<&Side> {
        match self.sides.iter().find(|(s, _)| *s == source) {
            Some((_, Load::Ready(side))) => Some(side),
            _ => None,
        }
    }

    pub fn portraits(&self) -> Vec<&str> {
        let mut portraits = Vec::new();
        for source in [Source::Yandex, Source::Spotify, Source::SoundCloud, Source::YouTube] {
            match self.sides.iter().find(|(service, _)| *service == source) {
                Some((_, Load::Loading)) => return portraits,
                Some((_, Load::Ready(side))) => portraits.extend(side.art.as_deref()),
                _ => {}
            }
        }
        portraits.extend(self.side(Source::Yandex).and_then(|side| side.fallback_art.as_deref()));
        portraits.dedup();
        portraits
    }
}

pub fn same_image(left: &str, right: &str) -> bool {
    fn key(value: &str) -> &str {
        let value = value.split_once("://").map_or(value, |(_, rest)| rest);
        let path = value.split_once('/').map_or(value, |(_, path)| path);
        let path = path.split(['?', '#', '=']).next().unwrap_or(path).trim_end_matches('/');
        if let Some((asset, size)) = path.rsplit_once('/') {
            if size == "%%" || size.split_once('x').is_some_and(|(x, y)| {
                !x.is_empty() && !y.is_empty() && x.bytes().chain(y.bytes()).all(|b| b.is_ascii_digit())
            }) {
                return asset;
            }
        }
        path
    }
    key(left) == key(right)
}

fn plain(s: &str) -> String {
    s.to_lowercase().replace('ё', "е").chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The same name, whatever the spacing, case or punctuation.
pub fn same(a: &str, b: &str) -> bool {
    let (a, b) = (plain(a), plain(b));
    !a.is_empty() && a == b
}

/// «28.4M monthly listeners», «67,4 млн слушателей», «1,135,881».
pub fn count(s: &str) -> Option<u64> {
    let start = s.find(|c: char| c.is_ascii_digit())?;
    let rest = &s[start..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '\u{a0}' | '\u{202f}' | ' ')))
        .unwrap_or(rest.len());
    let number = rest[..end].trim_end_matches(|c: char| !c.is_ascii_digit());
    let tail = rest[number.len()..].trim_start().to_lowercase();
    let word = tail.split_whitespace().next().unwrap_or_default().trim_end_matches('.');
    let unit = match word {
        "k" | "тыс" => 1e3,
        "m" | "млн" | "mln" => 1e6,
        "b" | "млрд" => 1e9,
        _ => 1.0,
    };
    let value = if unit > 1.0 {
        number.replace(',', ".").replace(['\u{a0}', '\u{202f}', ' '], "").parse::<f64>().ok()?
    } else {
        number.chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse::<f64>().ok()?
    };
    Some((value * unit).round() as u64)
}

/// «28,4 млн», «850 тыс».
pub fn compact(n: u64) -> String {
    let (value, unit) = match n {
        1_000_000_000.. => (n as f64 / 1e9, " млрд"),
        1_000_000.. => (n as f64 / 1e6, " млн"),
        1_000.. => (n as f64 / 1e3, " тыс"),
        _ => return n.to_string(),
    };
    let text = if value < 100.0 { format!("{value:.1}") } else { format!("{value:.0}") };
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { text.as_str() };
    trf!("{}{unit}", text.replace('.', ","))
}

/// «57 321 слушатель в месяц». Numbers a service has rounded stay short.
pub fn listeners(n: u64) -> String {
    if n >= 1_000_000 && n % 100_000 == 0 {
        return trf!("{} слушателей в месяц", compact(n));
    }
    let digits = n.to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push('\u{a0}');
        }
        grouped.push(c);
    }
    let word = match (n % 10, n % 100) {
        (_, 11..=14) => "слушателей",
        (1, _) => "слушатель",
        (2..=4, _) => "слушателя",
        _ => "слушателей",
    };
    trf!("{grouped} {word} в месяц")
}

/// «17 ноя 2023» from «2023-11-17…»; a year stays a year.
pub fn day(date: &str) -> String {
    const MONTHS: [&str; 12] = ["янв", "фев", "мар", "апр", "мая", "июн", "июл", "авг", "сен", "окт", "ноя", "дек"];
    let mut parts = date.get(..10).unwrap_or(date).split(['-', '/']);
    let year = parts.next().unwrap_or_default();
    let month = parts.next().and_then(|m| m.parse::<usize>().ok()).filter(|m| (1..=12).contains(m));
    let day = parts.next().and_then(|d| d.parse::<u32>().ok());
    match (month, day) {
        (Some(m), Some(d)) => format!("{d} {} {year}", crate::i18n::tr(MONTHS[m - 1])),
        _ => year.to_string(),
    }
}

pub fn fetch(source: Source, name: &str, cfg: &Config) -> Result<Side, String> {
    match source {
        Source::Yandex => crate::yandex::artist(name, &cfg.yandex_token),
        Source::Spotify if cfg.spotify_browser && crate::spotify_browser::configured() => crate::spotify_browser::artist(name),
        Source::Spotify => crate::spotify::artist(name),
        Source::SoundCloud => crate::soundcloud::artist(name),
        Source::YouTube => crate::ytmusic::artist(name),
    }
}

pub fn catalog(source: Source, key: &str, cfg: &Config) -> Result<Catalog, String> {
    match source {
        Source::Yandex => crate::yandex::catalog(key, &cfg.yandex_token),
        Source::Spotify if cfg.spotify_browser && crate::spotify_browser::configured() => crate::spotify_browser::catalog(key),
        Source::Spotify => crate::spotify::catalog(key),
        Source::SoundCloud => crate::soundcloud::catalog(key),
        Source::YouTube => crate::ytmusic::catalog(key),
    }
    .map(Catalog::tidy)
}

impl App {
    /// Opens the card of an artist, first on the service the track came from.
    pub fn open_artist(&mut self, source: Source, name: &str) {
        let main = name.trim().to_string();
        if let Some(p) = self.artist.as_mut().filter(|p| same(&p.name, &main)) {
            p.active = source;
            self.open(View::Artist);
            return;
        }
        // All four tabs, also for a service whose library is switched off.
        self.artist = Some(Page {
            name: main.clone(),
            active: source,
            sides: Source::ALL.iter().map(|s| (*s, Load::Loading)).collect(),
            catalogs: HashMap::new(),
            more: false,
        });
        self.page += 1;
        self.open(View::Artist);
        for service in Source::ALL {
            let (config, name) = (self.config.clone(), main.clone());
            self.task(move || {
                let found = fetch(service, &name, &config);
                Box::new(move |app| {
                    if let Some(page) = app.artist.as_mut().filter(|p| p.name == name) {
                        if let Some(side) = page.sides.iter_mut().find(|(s, _)| *s == service) {
                            side.1 = found.into();
                        }
                    }
                })
            });
        }
    }

    /// Asks for the discography of the shown tab, once.
    pub fn load_catalog(&mut self) {
        let Some(page) = &mut self.artist else { return };
        let source = page.active;
        let Some(key) = page.side(source).map(|s| s.key.clone()) else { return };
        if page.catalogs.contains_key(&source) {
            return;
        }
        page.catalogs.insert(source, Load::Loading);
        let (config, name) = (self.config.clone(), page.name.clone());
        self.task(move || {
            let found = catalog(source, &key, &config);
            Box::new(move |app| {
                if let Some(page) = app.artist.as_mut().filter(|p| p.name == name) {
                    page.catalogs.insert(source, found.into());
                }
            })
        });
    }
}

#[cfg(test)]
mod tidy_tests {
    use super::*;

    #[test]
    fn album_songs_are_not_repeated() {
        let item = |id: &str, title: &str| Item {
            track: Track {
                source: Source::Yandex,
                id: id.into(),
                title: title.into(),
                artist: String::new(),
                duration: 0.0,
                art: None,
                url: String::new(),
            },
            release: Release::default(),
        };
        let record = |title: &str, songs: &[&str]| Record {
            collection: Collection::new(Source::Yandex, title, title),
            release: Release::default(),
            songs: songs.iter().map(|s| s.to_string()).collect(),
            size: songs.len(),
        };
        let got = Catalog {
            tracks: vec![item("1", "One"), item("2", "Two"), item("3", "Alone"), item("4", "one")],
            albums: vec![record("Album", &["1", "2"]), record("Alone", &["3"])],
        }
        .tidy();
        assert_eq!(got.tracks.iter().map(|i| i.track.id.as_str()).collect::<Vec<_>>(), ["3"]);
        assert_eq!(got.albums.len(), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artist_portraits_follow_platform_priority_and_leave_yandex_cover_last() {
        let side = |art: Option<&str>, fallback: Option<&str>| Load::Ready(Side {
            name: String::new(), art: art.map(str::to_owned), fallback_art: fallback.map(str::to_owned),
            banner: None, stat: None, tracks: Vec::new(), key: String::new(),
        });
        let mut page = Page {
            name: String::new(), active: Source::YouTube, catalogs: HashMap::new(), more: false,
            sides: vec![
                (Source::Yandex, side(None, Some("cover"))),
                (Source::Spotify, side(Some("spotify"), None)),
                (Source::SoundCloud, side(Some("soundcloud"), None)),
                (Source::YouTube, side(Some("youtube"), None)),
            ],
        };
        assert_eq!(page.portraits(), ["spotify", "soundcloud", "youtube", "cover"]);
        page.sides[1].1 = Load::Loading;
        assert!(page.portraits().is_empty());
        page.sides[1].1 = Load::Failed(String::new());
        assert_eq!(page.portraits(), ["soundcloud", "youtube", "cover"]);
        page.sides[0].1 = side(Some("yandex"), Some("cover"));
        assert_eq!(page.portraits(), ["yandex", "soundcloud", "youtube", "cover"]);
    }

    #[test]
    #[ignore = "network and configured artist sources"]
    fn live_portraits() {
        let config = crate::store::load_config();
        std::thread::scope(|scope| {
            for source in Source::ALL {
                let config = &config;
                scope.spawn(move || match fetch(source, "Radiohead", config) {
                    Ok(side) => println!("{source:?}: profile={}, fallback={}", side.art.is_some(), side.fallback_art.is_some()),
                    Err(error) => println!("{source:?}: {error}"),
                });
            }
        });
    }

    #[test]
    fn counts_are_read() {
        assert_eq!(count("28.4M monthly listeners"), Some(28_400_000));
        assert_eq!(count("Исполнитель • 67,4\u{a0}млн слушателей в месяц"), Some(67_400_000));
        assert_eq!(count("1,135,881"), Some(1_135_881));
        assert_eq!(count("850K listeners"), Some(850_000));
        assert_eq!(count("1,234 monthly listeners"), Some(1_234));
        assert_eq!(count("no number"), None);
    }

    #[test]
    fn counts_are_shortened() {
        assert_eq!(compact(28_400_000), "28,4 млн");
        assert_eq!(compact(1_135_881), "1,1 млн");
        assert_eq!(compact(141_296), "141 тыс");
        assert_eq!(compact(7_233), "7,2 тыс");
        assert_eq!(compact(2_000_000), "2 млн");
        assert_eq!(compact(950), "950");
    }

    #[test]
    fn listeners_and_dates_are_written() {
        assert_eq!(listeners(57_321), "57\u{a0}321 слушатель в месяц");
        assert_eq!(listeners(1_135_884), "1\u{a0}135\u{a0}884 слушателя в месяц");
        assert_eq!(listeners(28_400_000), "28,4 млн слушателей в месяц");
        assert_eq!(compact(20_000_000), "20 млн");
        assert_eq!(compact(100_000), "100 тыс");
        assert_eq!(day("2023-11-17T00:00:00Z"), "17 ноя 2023");
        assert_eq!(day("2023"), "2023");
    }

    #[test]
    fn names_are_compared_loosely() {
        assert!(same("Daft Punk", "daft  punk"));
        assert!(same("Кино", "КИНО"));
        assert!(!same("Daft Punk", "Daft Punk Tribute"));
    }

    #[test]
    #[ignore = "network and sign-ins"]
    fn live_card() {
        let cfg = crate::store::load_config();
        for name in ["Daft Punk", "Кино"] {
            for source in Source::ALL {
                match fetch(source, name, &cfg) {
                    Ok(side) => println!(
                        "PROBE {name} / {}: {} {:?} top={} all={:?}",
                        source.name(),
                        side.name,
                        side.stat.map(|(n, w)| format!("{} {w}", compact(n))),
                        side.tracks.len(),
                        catalog(source, &side.key, &cfg).map(|c| (
                            c.tracks.len(),
                            c.albums.len(),
                            c.tracks.first().map(|t| (day(&t.release.date), t.release.label.clone())),
                            c.albums.first().map(|a| (a.collection.title.clone(), day(&a.release.date), a.release.label.clone())),
                        ))
                    ),
                    Err(e) => println!("{name} / {}: ERR {e}", source.name()),
                }
            }
        }
    }
}
