use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Source {
    YouTube,
    SoundCloud,
    Yandex,
    Spotify,
}

impl Source {
    pub const ALL: [Source; 4] = [Source::Yandex, Source::Spotify, Source::SoundCloud, Source::YouTube];
    /// Services with a personal library behind a sign-in.
    pub const ACCOUNTS: [Source; 3] = [Source::Yandex, Source::Spotify, Source::SoundCloud];

    pub fn name(self) -> &'static str {
        match self {
            Source::YouTube => "YT Music",
            Source::SoundCloud => "SoundCloud",
            Source::Yandex => "Яндекс Музыка",
            Source::Spotify => "Spotify",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub source: Source,
    pub id: String,
    pub title: String,
    pub artist: String,
    /// Seconds, 0 if unknown.
    pub duration: f64,
    pub art: Option<String>,
    /// Page URL (YouTube, SoundCloud) or URI (Spotify). Empty for Yandex.
    pub url: String,
}

impl Track {
    pub fn same(&self, other: &Track) -> bool {
        self.source == other.source && self.id == other.id
    }
}

/// A playlist, a set of likes or a station: something that opens into tracks.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Collection {
    pub source: Source,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub art: Option<String>,
}

impl Collection {
    /// The likes are named by the player, everything else by its owner.
    pub fn shown_title(&self) -> String {
        if self.id == "likes" { crate::i18n::dynamic(&self.title) } else { self.title.clone() }
    }

    pub fn shown_subtitle(&self) -> String {
        if self.subtitle.starts_with("Треков: ") { crate::i18n::dynamic(&self.subtitle) } else { self.subtitle.clone() }
    }

    pub fn new(source: Source, id: impl Into<String>, title: impl Into<String>) -> Self {
        Collection { source, id: id.into(), title: title.into(), subtitle: String::new(), art: None }
    }
}
