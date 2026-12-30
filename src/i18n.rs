//! The interface in three languages. The code keeps the Russian wording, which is
//! the key; the other languages come from `i18n.txt` when something is shown, so
//! a change of language is seen at once, stored titles and messages included.

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{
        OnceLock,
        atomic::{AtomicU8, Ordering},
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Lang {
    Ru,
    En,
    Uk,
}

impl Lang {
    pub const ALL: [Self; 3] = [Self::En, Self::Uk, Self::Ru];

    /// Each language calls itself by its own name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ru => "Русский",
            Self::En => "English",
            Self::Uk => "Українська",
        }
    }

    /// What the system is set to, for the first start.
    fn system() -> Self {
        Self::preferred(&crate::sys::languages())
    }

    fn preferred(list: &str) -> Self {
        let first = list.split(|c: char| !c.is_ascii_alphabetic()).find(|w| !w.is_empty()).unwrap_or_default();
        match first {
            "ru" => Self::Ru,
            "uk" => Self::Uk,
            _ => Self::En,
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::En,
        2 => Lang::Uk,
        _ => Lang::Ru,
    }
}

pub fn set(lang: Lang) {
    LANG.store(lang as u8, Ordering::Relaxed);
}

/// The chosen language. People who had the player before the choice existed keep
/// Russian; a new one starts in the language of the system.
pub fn start(chosen: Option<Lang>, first: bool) {
    set(chosen.unwrap_or_else(|| if first { Lang::system() } else { Lang::Ru }));
}

struct Table {
    exact: HashMap<&'static str, [&'static str; 2]>,
    /// Lines with `{}`, the most specific first.
    shapes: Vec<(Vec<&'static str>, [&'static str; 2])>,
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut exact = HashMap::new();
        let mut shapes = Vec::new();
        for line in include_str!("i18n.txt").lines().filter(|l| !l.starts_with('#')) {
            let mut parts = line.split(" | ");
            let (Some(ru), Some(en), Some(uk)) = (parts.next(), parts.next(), parts.next()) else { continue };
            if ru.contains("{}") {
                shapes.push((ru.split("{}").collect::<Vec<_>>(), [en, uk]));
            } else {
                exact.insert(ru, [en, uk]);
            }
        }
        shapes.sort_by_key(|(parts, _)| std::cmp::Reverse(parts.iter().map(|p| p.len()).sum::<usize>()));
        Table { exact, shapes }
    })
}

fn pick(pair: &[&'static str; 2], lang: Lang) -> &'static str {
    pair[if lang == Lang::En { 0 } else { 1 }]
}

/// A fixed piece of the interface.
pub fn tr(text: &'static str) -> &'static str {
    match lang() {
        Lang::Ru => text,
        lang => table().exact.get(text).map_or(text, |pair| pick(pair, lang)),
    }
}

/// Text put together while running: an error, a stored title, a filled-in line.
pub fn dynamic(text: &str) -> String {
    match lang() {
        Lang::Ru => text.to_string(),
        lang => translate(text, lang).unwrap_or_else(|| text.to_string()),
    }
}

fn translate(text: &str, lang: Lang) -> Option<String> {
    let table = table();
    if let Some(pair) = table.exact.get(text) {
        return Some(pick(pair, lang).to_string());
    }
    // Names and titles in other alphabets are never in the table.
    if !text.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c)) {
        return None;
    }
    for (parts, pair) in &table.shapes {
        let Some(values) = fit(text, parts) else { continue };
        let mut out = String::new();
        let mut values = values.into_iter().zip(parts);
        for (i, piece) in pick(pair, lang).split("{}").enumerate() {
            if i > 0 {
                let (value, before) = values.next()?;
                // What stands in quotes or after a comma is somebody's name.
                if before.ends_with('«') || before.ends_with(", ") || before.starts_with("Сохранено") {
                    out.push_str(value);
                } else {
                    out.push_str(&translate(value, lang).unwrap_or_else(|| number(value, lang)));
                }
            }
            out.push_str(piece);
        }
        return Some(out);
    }
    // «Service: what happened», «Service · what happened».
    for mark in [": ", " · "] {
        if let Some((head, tail)) = text.split_once(mark) {
            let (h, t) = (translate(head, lang), translate(tail, lang));
            if h.is_some() || t.is_some() {
                return Some(format!("{}{mark}{}", h.as_deref().unwrap_or(head), t.as_deref().unwrap_or(tail)));
            }
        }
    }
    None
}

/// «28,4» is 28.4 in English.
fn number(value: &str, lang: Lang) -> String {
    let digits = value.chars().all(|c| c.is_ascii_digit() || c == ',');
    if lang == Lang::En && digits { value.replace(',', ".") } else { value.to_string() }
}

/// The form of a word that goes with a number: 1 трек, 2 трека, 5 треков.
pub fn plural<'a>(n: u64, forms: [&'a str; 3]) -> &'a str {
    match (n % 10, n % 100) {
        (_, 11..=14) => forms[2],
        (1, _) => forms[0],
        (2..=4, _) => forms[1],
        _ => forms[2],
    }
}

fn counted(n: usize, forms: [&'static str; 3]) -> String {
    let n = n as u64;
    let word = if lang() == Lang::En { if n == 1 { forms[0] } else { forms[2] } } else { plural(n, forms) };
    format!("{n} {}", tr(word))
}

pub fn tracks(n: usize) -> String {
    counted(n, ["трек", "трека", "треков"])
}

pub fn selections(n: usize) -> String {
    counted(n, ["подборка", "подборки", "подборок"])
}

/// What stands in the gaps of a line, if the text has its shape.
fn fit<'a>(text: &'a str, parts: &[&str]) -> Option<Vec<&'a str>> {
    let mut rest = text.strip_prefix(parts[0])?;
    let mut values = Vec::new();
    for (i, part) in parts.iter().enumerate().skip(1) {
        if i + 1 == parts.len() {
            values.push(rest.strip_suffix(part)?);
        } else {
            let (value, after) = rest.split_once(part)?;
            values.push(value);
            rest = after;
        }
    }
    values.iter().all(|v| !v.is_empty()).then_some(values)
}

/// `format!` for the interface.
macro_rules! trf {
    ($($arg:tt)*) => { crate::i18n::dynamic(&format!($($arg)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cyrillic(text: &str) -> bool {
        text.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c))
    }

    /// Text literals of a source file, without comments and tests.
    fn literals(source: &str) -> Vec<String> {
        let source = source.split("#[cfg(test)]\nmod ").next().unwrap();
        let chars: Vec<char> = source.chars().collect();
        let (mut i, mut out) = (0, Vec::new());
        while i < chars.len() {
            match chars[i] {
                '/' if chars.get(i + 1) == Some(&'/') => {
                    while i < chars.len() && chars[i] != '\n' {
                        i += 1;
                    }
                }
                '\'' if chars.get(i + 2) == Some(&'\'') => i += 3,
                '\'' if chars.get(i + 1) == Some(&'\\') => i += 4,
                '"' => {
                    let mut text = String::new();
                    i += 1;
                    while chars[i] != '"' {
                        if chars[i] == '\\' {
                            i += 1;
                        }
                        text.push(chars[i]);
                        i += 1;
                    }
                    i += 1;
                    out.push(text);
                }
                _ => i += 1,
            }
        }
        out
    }

    /// Every Russian string in the program has both translations.
    #[test]
    fn nothing_is_left_untranslated() {
        // Read from the services' answers or used as a key, never shown.
        let internal = ["ё", "е", "тыс", "млн", "млрд", "отрывок", "Подставлен", "Русский", "Українська", "Альбомы поиска", "Сохранено", "Треков: ",
            " млрд", " млн", " тыс", "слушатель", "слушателя", "слушателей", "{grouped} {word} в месяц"];
        let mut missing = Vec::new();
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            let source = std::fs::read_to_string(&path).unwrap_or_default();
            let found = match path.extension().and_then(|e| e.to_str()) {
                Some("rs") => literals(&source),
                Some("html") => source.lines().flat_map(|l| l.split('"').skip(1).step_by(2)).map(str::to_string).collect(),
                _ => continue,
            };
            for text in found.into_iter().filter(|t| cyrillic(t) && !internal.contains(&t.as_str())) {
                // Any value will do for what is filled in.
                let mut filled = String::new();
                let mut depth = 0;
                for c in text.trim().chars() {
                    match c {
                        '{' => { depth += 1; if depth == 1 { filled.push('7'); } }
                        '}' => depth -= 1,
                        _ if depth == 0 => filled.push(c),
                        _ => {}
                    }
                }
                let filled = if filled.ends_with("HTTP") { filled + " 7" } else { filled };
                match (translate(&filled, Lang::En), translate(&filled, Lang::Uk)) {
                    (Some(en), Some(_)) if !cyrillic(&en) => {}
                    _ => missing.push(format!("{}: {text}", path.file_name().unwrap().to_string_lossy())),
                }
            }
        }
        assert!(missing.is_empty(), "{}", missing.join("\n"));
    }

    #[test]
    fn the_table_is_whole() {
        let mut seen = std::collections::HashSet::new();
        for line in include_str!("i18n.txt").lines().filter(|l| !l.starts_with('#')) {
            let parts: Vec<_> = line.split(" | ").collect();
            assert_eq!(parts.len(), 3, "{line}");
            assert!(parts.iter().all(|p| !p.trim().is_empty()), "{line}");
            assert!(!cyrillic(parts[1]), "{line}");
            assert!(!parts[2].contains(['ы', 'э', 'ё', 'ъ', 'Ы', 'Э', 'Ё']), "{line}");
            let gaps = parts[0].matches("{}").count();
            assert!(parts.iter().all(|p| p.matches("{}").count() == gaps), "{line}");
            assert!(seen.insert(parts[0]), "twice: {line}");
        }
    }

    #[test]
    fn messages_are_translated_in_pieces() {
        let en = |text| translate(text, Lang::En);
        assert_eq!(en("Яндекс Музыка: нет связи (timeout)").unwrap(), "Yandex Music: no connection (timeout)");
        assert_eq!(en("Не скачалось «Артист»: SoundCloud: доступен только отрывок").unwrap(), "Could not download “Артист”: SoundCloud: only a preview is available");
        assert_eq!(en("28,4 млн слушателей в месяц").unwrap(), "28.4M monthly listeners");
        assert_eq!(en("Spotify · Лайк снят").unwrap(), "Spotify · Like removed");
        // Somebody's words stay as they are.
        assert_eq!(en("Группа крови"), None);
        assert_eq!(en("1\u{a0}234 слушателя в месяц").unwrap(), "1\u{a0}234 monthly listeners");
        assert_eq!(translate("21 слушатель в месяц", Lang::Uk).unwrap(), "21 слухач на місяць");
        assert_eq!(translate("Всё готово, Артист", Lang::Uk).unwrap(), "Усе готово, Артист");
    }

    #[test]
    fn a_new_listener_gets_the_language_of_the_system() {
        assert_eq!(Lang::preferred("(\n    \"uk-UA\",\n    \"ru-RU\"\n)"), Lang::Uk);
        assert_eq!(Lang::preferred("(\n    \"ru-RU\"\n)"), Lang::Ru);
        assert_eq!(Lang::preferred("(\n    \"de-DE\"\n)"), Lang::En);
        assert_eq!(Lang::preferred(""), Lang::En);
    }
}
