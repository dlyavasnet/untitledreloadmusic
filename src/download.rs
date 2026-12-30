//! Saving a track to ~/Downloads as mp3, wav, flac or ogg, through ffmpeg.
//! Spotify is left out: its audio is protected.

use crate::{
    app::App,
    model::{Source, Track},
    soundcloud,
    store::Config,
    tools, yandex,
};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    Mp3,
    Wav,
    Flac,
    Ogg,
}

impl Format {
    pub const ALL: [Format; 4] = [Format::Mp3, Format::Wav, Format::Flac, Format::Ogg];

    pub fn ext(self) -> &'static str {
        match self {
            Format::Mp3 => "mp3",
            Format::Wav => "wav",
            Format::Flac => "flac",
            Format::Ogg => "ogg",
        }
    }
}

pub fn allowed(source: Source) -> bool {
    source != Source::Spotify
}

/// «Artist - Title.ext» in Downloads, numbered if taken.
pub fn free_path(track: &Track, ext: &str) -> PathBuf {
    let dir = crate::sys::downloads();
    let name = file_name(&track.artist, &track.title);
    (1..)
        .map(|n| match n {
            1 => dir.join(format!("{name}.{ext}")),
            _ => dir.join(format!("{name} ({n}).{ext}")),
        })
        .find(|p| !p.exists())
        .unwrap_or_else(|| dir.join(format!("{name}.{ext}")))
}

fn file_name(artist: &str, title: &str) -> String {
    let full = if artist.is_empty() { title.to_string() } else { format!("{artist} - {title}") };
    let safe: String = full.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    // File names are limited in bytes; Cyrillic takes two each.
    let mut short = String::new();
    for c in safe.trim().trim_start_matches('.').chars() {
        if short.len() + c.len_utf8() > 180 {
            break;
        }
        short.push(c);
    }
    if short.is_empty() { "track".into() } else { short }
}

/// A new empty directory of our own for the pieces of one download.
fn workspace() -> Result<PathBuf, String> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let dir = std::env::temp_dir().join(format!("mono-dl-{:016x}", u64::from_le_bytes(bytes)));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn last_line(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr).lines().last().unwrap_or("неизвестная ошибка").to_string()
}

/// The best audio of a page, fetched by yt-dlp into `dir`.
fn fetch_page(page: &str, dir: &Path) -> Result<PathBuf, String> {
    if !page.starts_with("https://") {
        return Err("Некорректная ссылка на трек".into());
    }
    let bin = tools::need("yt-dlp")?;
    let out = tools::media_command(bin)
        .env("PATH", tools::path_env())
        .current_dir(dir)
        .args(["-f", "bestaudio/best", "--no-playlist", "--no-warnings", "--socket-timeout", "20", "-o", "source.%(ext)s", "--"])
        .arg(page)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(last_line(&out.stderr));
    }
    std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|f| Some(f.ok()?.path()))
        .find(|p| p.file_stem().is_some_and(|s| s == "source") && p.extension().is_some_and(|e| e != "part"))
        .ok_or_else(|| "Сервис не отдал файл".into())
}

/// What ffmpeg should read: a stream address, or a file fetched into `dir`.
fn input(track: &Track, cfg: &Config, dir: &Path) -> Result<String, String> {
    let url = match track.source {
        Source::Spotify => return Err("Spotify защищает треки, скачать нельзя".into()),
        Source::Yandex => yandex::stream(&track.id, &cfg.yandex_token)
            .or_else(|_| yandex::stream(&track.id, &cfg.yandex_token))?,
        Source::SoundCloud => match soundcloud::stream(&track.url, &cfg.soundcloud_token) {
            Ok(url) => url,
            // A preview only: saving thirty seconds would be no use.
            Err(e) if e.contains("отрывок") => return Err(e),
            Err(_) => return fetch_page(&track.url, dir).map(|p| p.display().to_string()),
        },
        Source::YouTube => return fetch_page(&track.url, dir).map(|p| p.display().to_string()),
    };
    if !url.starts_with("https://") {
        return Err("Некорректная ссылка на трек".into());
    }
    Ok(url)
}

/// The cover, if it can be had; a track without one is still fine.
fn cover(url: Option<&str>, dir: &Path) -> Option<PathBuf> {
    let url = url.filter(|u| u.starts_with("https://"))?;
    let bytes = crate::http::agent().get(url).call().ok()?.body_mut().read_to_vec().ok()?;
    let picture = image::load_from_memory(&bytes).ok()?;
    let path = dir.join("cover.jpg");
    picture.to_rgb8().save(&path).ok()?;
    Some(path)
}

fn codec(format: Format, encoders: &str) -> &'static [&'static str] {
    match format {
        Format::Mp3 => &["-c:a", "libmp3lame", "-b:a", "320k", "-id3v2_version", "3"],
        Format::Wav => &["-c:a", "pcm_s16le"],
        Format::Flac => &["-c:a", "flac"],
        // Homebrew's ffmpeg often lacks libvorbis; Opus is the better stand-in.
        Format::Ogg if encoders.contains("libvorbis") => &["-c:a", "libvorbis", "-q:a", "7"],
        Format::Ogg => &["-c:a", "libopus", "-b:a", "192k"],
    }
}

fn convert(ffmpeg: &Path, source: &str, art: Option<&Path>, track: &Track, format: Format, out: &Path) -> Result<(), String> {
    let encoders = tools::media_command(ffmpeg).args(["-hide_banner", "-encoders"]).output().map_err(|e| e.to_string())?;
    let mut cmd = tools::media_command(ffmpeg);
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"]).arg(source);
    let art = art.filter(|_| matches!(format, Format::Mp3 | Format::Flac));
    match art {
        Some(art) => {
            cmd.arg("-i").arg(art).args(["-map", "0:a:0", "-map", "1:v:0", "-c:v", "copy", "-disposition:v", "attached_pic"]);
        }
        None => {
            cmd.args(["-map", "0:a:0"]);
        }
    }
    cmd.args(codec(format, &String::from_utf8_lossy(&encoders.stdout)));
    cmd.args(["-metadata", &format!("title={}", track.title), "-metadata", &format!("artist={}", track.artist)]);
    let done = cmd.arg(out).output().map_err(|e| e.to_string())?;
    if done.status.success() { Ok(()) } else { Err(last_line(&done.stderr)) }
}

pub fn save(track: &Track, format: Format, cfg: &Config) -> Result<PathBuf, String> {
    let ffmpeg = tools::need("ffmpeg")?;
    let dir = workspace()?;
    let result = (|| {
        let source = input(track, cfg, &dir)?;
        let art = cover(track.art.as_deref(), &dir);
        let made = dir.join(format!("result.{}", format.ext()));
        convert(&ffmpeg, &source, art.as_deref(), track, format, &made)?;
        let target = free_path(track, format.ext());
        // Downloads may be on another volume than the temporary folder.
        std::fs::rename(&made, &target)
            .or_else(|_| std::fs::copy(&made, &target).map(drop))
            .map_err(|e| format!("Не удалось сохранить: {e}"))?;
        Ok(target)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

impl App {
    pub fn download(&mut self, track: Track, format: Format) {
        let cfg = self.config.clone();
        use crate::toast::Kind;
        self.notify(Kind::Info, format!("Скачиваю «{}» в {}…", track.title, format.ext().to_uppercase()));
        self.task(move || {
            let result = save(&track, format, &cfg);
            Box::new(move |app: &mut App| {
                match result {
                    Ok(path) => app.notify(Kind::Success, format!("Сохранено в Загрузки: {}", path.file_name().unwrap_or_default().to_string_lossy())),
                    Err(e) => app.notify(Kind::Error, format!("Не скачалось «{}»: {e}", track.title)),
                }
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("AC/DC", "a: b?"), "AC_DC - a_ b_");
        assert_eq!(file_name("", "../x"), "_x");
        assert!(file_name("я", &"ж".repeat(300)).len() <= 180);
    }

    /// Converts a generated tone into every format.
    #[test]
    #[ignore = "needs ffmpeg"]
    fn every_format_converts() {
        let ffmpeg = tools::find("ffmpeg").unwrap();
        let dir = workspace().unwrap();
        let tone = dir.join("tone.wav");
        assert!(crate::sys::command(&ffmpeg).args(["-loglevel", "error", "-f", "lavfi", "-i", "sine=duration=1"]).arg(&tone).status().unwrap().success());
        let art = dir.join("cover.jpg");
        image::RgbImage::new(64, 64).save(&art).unwrap();
        let track = Track {
            source: Source::Yandex,
            id: "1".into(),
            title: "Тон".into(),
            artist: "Тест".into(),
            duration: 1.0,
            art: None,
            url: String::new(),
        };
        for format in Format::ALL {
            let out = dir.join(format!("out.{}", format.ext()));
            convert(&ffmpeg, &tone.display().to_string(), Some(&art), &track, format, &out).unwrap();
            assert!(std::fs::metadata(&out).unwrap().len() > 1000, "{format:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A real track of each service end to end; removes what it saved.
    #[test]
    #[ignore = "network and accounts"]
    fn live_download() {
        let cfg: Config = crate::store::load_json("config.json");
        let recent = crate::store::load_tracks("recent.json");
        for source in [Source::Yandex, Source::SoundCloud, Source::YouTube] {
            let Some(track) = recent.iter().find(|t| t.source == source) else { continue };
            match save(track, Format::Mp3, &cfg) {
                Ok(path) => {
                    println!("PROBE {source:?}: {} bytes", std::fs::metadata(&path).unwrap().len());
                    std::fs::remove_file(path).unwrap();
                }
                Err(e) => println!("PROBE {source:?}: {e}"),
            }
        }
    }
}
