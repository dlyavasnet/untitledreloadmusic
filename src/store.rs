use crate::model::{Source, Track};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{fs, io::Write, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MixMode {
    Vibe,
    Wave,
    Dj,
}

impl MixMode {
    pub fn source(self) -> Option<Source> {
        match self {
            Self::Vibe => None,
            Self::Wave => Some(Source::Yandex),
            Self::Dj => Some(Source::Spotify),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontChoice {
    pub name: String,
    pub path: PathBuf,
    pub index: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomColors {
    pub background: [u8; 3],
    pub surface: [u8; 3],
    pub foreground: [u8; 3],
}

impl Default for CustomColors {
    fn default() -> Self {
        Self { background: [18, 19, 30], surface: [35, 38, 57], foreground: [235, 230, 255] }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The language of the interface; `None` until one is picked.
    pub language: Option<crate::i18n::Lang>,
    /// The welcome setup has been completed (or skipped).
    pub onboarding_complete: bool,
    pub yandex_token: String,
    pub soundcloud_token: String,
    pub volume: f32,
    pub spotify_browser: bool,
    pub zapret: bool,
    pub theme: usize,
    pub custom_colors: CustomColors,
    pub font: Option<FontChoice>,
    pub scale: f32,
    pub autoplay: bool,
    pub eq: [f32; 10],
    pub preamp: f32,
    pub eq_bypass: bool,
    pub sidebar_width: f32,
    pub panel_width: f32,
    pub compact_sidebar: bool,
    /// Local profile name.
    pub name: String,
    /// An emoji worn instead of a photo, and the colour behind it (0: none chosen).
    pub avatar_emoji: String,
    pub avatar_color: usize,
    /// Show the playing track in Discord.
    pub discord: bool,
    /// Kept for configs saved before the mode picker gained Vibe.
    pub wave_dj: bool,
    pub mix_mode: Option<MixMode>,
    /// Sidebar covers as the user dragged them.
    pub sidebar_order: Vec<String>,
    /// Services switched off in the settings.
    pub disabled: Vec<Source>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            language: None,
            onboarding_complete: false,
            wave_dj: false,
            mix_mode: None,
            yandex_token: String::new(),
            soundcloud_token: String::new(),
            volume: 70.0,
            // The built-in web view of Windows may lack the decoder Spotify needs; Edge has it.
            spotify_browser: cfg!(windows),
            zapret: false,
            theme: 0,
            custom_colors: CustomColors::default(),
            font: None,
            scale: 1.0,
            autoplay: true,
            eq: [0.0; 10],
            preamp: 0.0,
            eq_bypass: false,
            sidebar_width: 210.0,
            panel_width: 300.0,
            compact_sidebar: false,
            name: String::new(),
            avatar_emoji: String::new(),
            avatar_color: 0,
            discord: true,
            sidebar_order: Vec::new(),
            disabled: Vec::new(),
        }
    }
}

pub fn dir() -> PathBuf {
    crate::sys::data_folder()
}

fn load<T: DeserializeOwned + Default>(name: &str) -> T {
    fs::read(dir().join(name))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Files are readable by the owner only: the config holds access tokens.
fn save<T: Serialize>(name: &str, value: &T) -> std::io::Result<()> {
    replace(&dir().join(name), &serde_json::to_vec_pretty(value)?)
}

pub fn save_text(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    replace(path, text.as_bytes())
}

/// Written beside the old file and swapped in, so a crash leaves one of the two whole.
fn replace(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut file = crate::sys::private_file(&tmp)?;
    file.write_all(bytes)?;
    fs::rename(tmp, path)
}

pub fn load_json<T: DeserializeOwned + Default>(name: &str) -> T {
    load(name)
}
pub fn save_json<T: Serialize>(name: &str, value: &T) -> std::io::Result<()> {
    save(name, value)
}
pub fn load_config() -> Config {
    load("config.json")
}
pub fn save_config(c: &Config) -> std::io::Result<()> {
    save("config.json", c)
}
pub fn load_tracks(name: &str) -> Vec<Track> {
    load(name)
}
pub fn save_tracks(name: &str, tracks: &[Track]) -> std::io::Result<()> {
    save(name, &tracks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_is_shown_for_older_configs_and_remembered_after_completion() {
        let mut config: Config = serde_json::from_str(r#"{"volume":42.0,"name":"Listener"}"#).unwrap();
        assert!(!config.onboarding_complete);
        config.onboarding_complete = true;
        let saved: Config = serde_json::from_value(serde_json::to_value(&config).unwrap()).unwrap();
        assert!(saved.onboarding_complete);
        assert_eq!(saved.name, "Listener");
        assert_eq!(saved.volume, 42.0);
    }
}
