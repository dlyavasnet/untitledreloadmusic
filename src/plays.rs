//! What has been listened to, for a look back at the end of the year: one small
//! text file per year, `plays-2026.txt`, next to the other data of the player.
//! Tab-separated, one line per track: times played, seconds heard, the first and
//! the last day, service, artist, title, link.

use crate::{details, model::Track, store, sys::today};
use std::{fs, io, path::{Path, PathBuf}};

const HEAD: &str = "# plays\tseconds\tfirst\tlast\tservice\tartist\ttitle\tlink";

/// A play counts after half a minute, or half of a shorter track.
pub fn counts(heard: f64, duration: f64) -> bool {
    heard >= 30.0 || duration > 0.0 && heard >= 5.0 && heard >= duration * 0.5
}

fn file(year: &str) -> PathBuf {
    store::dir().join(format!("plays-{year}.txt"))
}

/// This year's file, or the folder while there is none.
pub fn location() -> PathBuf {
    let path = today().map(|day| file(&day[..4]));
    path.filter(|p| p.exists()).unwrap_or_else(store::dir)
}

pub fn record(track: &Track, heard: f64) -> io::Result<()> {
    let day = today().ok_or_else(|| io::Error::other("date"))?;
    add(&file(&day[..4]), track, heard, &day)
}

fn add(path: &Path, track: &Track, heard: f64, day: &str) -> io::Result<()> {
    // Only a missing file starts from nothing: one that cannot be read is left alone.
    let old = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let clean = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let link = clean(&details::link(track));
    let mut lines: Vec<String> = old.lines().map(str::to_string).collect();
    if lines.is_empty() {
        lines.push(HEAD.into());
    }
    let known = lines.iter().position(|line| {
        let fields: Vec<_> = line.split('\t').collect();
        fields.len() == 8 && fields[7] == link && fields[0].parse::<u64>().is_ok()
    });
    let (mut plays, mut seconds, mut first) = (0, 0, day.to_string());
    if let Some(i) = known {
        let fields: Vec<_> = lines[i].split('\t').collect();
        plays = fields[0].parse::<u64>().unwrap_or_default();
        seconds = fields[1].parse::<u64>().unwrap_or_default();
        first = fields[2].to_string();
    }
    let line = format!(
        "{}\t{}\t{first}\t{day}\t{:?}\t{}\t{}\t{link}",
        plays + 1,
        seconds + heard.round() as u64,
        track.source,
        clean(&track.artist),
        clean(&track.title),
    );
    match known {
        Some(i) => lines[i] = line,
        None => lines.push(line),
    }
    store::save_text(path, &(lines.join("\n") + "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Source;

    #[test]
    fn plays_add_up_in_a_text_file() {
        let folder = std::env::temp_dir().join(format!("mono-plays-{}", std::process::id()));
        let path = folder.join("plays-2026.txt");
        let track = |id: &str, title: &str| Track {
            source: Source::Yandex,
            id: id.into(),
            title: title.into(),
            artist: "Кино".into(),
            duration: 200.0,
            art: None,
            url: String::new(),
        };
        add(&path, &track("1", "Группа\tкрови"), 180.4, "2026-01-05").unwrap();
        add(&path, &track("2", "Звезда"), 60.0, "2026-02-01").unwrap();
        add(&path, &track("1", "Группа крови"), 100.0, "2026-12-22").unwrap();
        let text = fs::read_to_string(&path).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(text.lines().collect::<Vec<_>>(), [
            HEAD,
            "2\t280\t2026-01-05\t2026-12-22\tYandex\tКино\tГруппа крови\thttps://music.yandex.ru/track/1",
            "1\t60\t2026-02-01\t2026-02-01\tYandex\tКино\tЗвезда\thttps://music.yandex.ru/track/2",
        ]);
    }

    #[test]
    fn a_skip_is_not_a_play() {
        assert!(!counts(4.0, 200.0));
        assert!(!counts(29.0, 200.0));
        assert!(counts(30.0, 200.0));
        assert!(counts(12.0, 20.0));
        assert!(!counts(12.0, 0.0));
    }
}
