//! Emoji data: the base list is built in, keywords for each language are
//! read from `kw/<lang>.tsv` when that language is chosen in the settings.
//! English is built in as well, so search works without installed assets.

use std::path::PathBuf;

use klistra_core::config::SkinTone;

const BASE: &str = include_str!("../../../assets/emoji/emoji.tsv");
const EN: &str = include_str!("../../../assets/emoji/kw/en.tsv");

/// Groups in Unicode order with a representative emoji for the jump bar.
pub const GROUPS: &[(&str, &str)] = &[
    ("Smileys & Emotion", "😀"),
    ("People & Body", "👋"),
    ("Animals & Nature", "🐻"),
    ("Food & Drink", "🍔"),
    ("Travel & Places", "🚗"),
    ("Activities", "⚽"),
    ("Objects", "💡"),
    ("Symbols", "🔣"),
    ("Flags", "🏁"),
];

pub struct Emoji {
    pub ch: String,
    pub group: usize,
    /// Accepts a skin tone modifier.
    pub tone: bool,
    /// Name in the first chosen language that has one.
    pub name: String,
    /// Names and keywords of every chosen language, lowercased.
    pub search: String,
}

pub struct EmojiData {
    pub list: Vec<Emoji>,
    /// Languages that were requested but have no data file.
    pub missing: Vec<String>,
}

/// Directories searched for `emoji/kw/<lang>.tsv`.
pub fn asset_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(p) = std::env::var("KLISTRA_ASSETS") {
        v.push(PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        v.push(dir.join("../share/klistra"));
    }
    v.push(klistra_core::paths::data_dir().join("assets"));
    v.push(PathBuf::from("/usr/share/klistra"));
    v.push(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets")));
    v
}

fn read_lang(lang: &str) -> Option<String> {
    if lang == "en" {
        return Some(EN.to_string());
    }
    if !lang.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    asset_dirs().into_iter().find_map(|d| std::fs::read_to_string(d.join("emoji/kw").join(format!("{lang}.tsv"))).ok())
}

/// Language codes with keyword data, English first.
pub fn available_languages() -> Vec<String> {
    let mut v = vec!["en".to_string()];
    for d in asset_dirs() {
        if let Ok(rd) = std::fs::read_dir(d.join("emoji/kw")) {
            for e in rd.flatten() {
                if let Some(stem) = e.path().file_stem().and_then(|s| s.to_str())
                    && e.path().extension().is_some_and(|x| x == "tsv")
                    && !v.iter().any(|l| l == stem)
                {
                    v.push(stem.to_string());
                }
            }
        }
    }
    v[1..].sort();
    v
}

/// Swedish and English names of a CLDR language code, for search.
pub fn language_name_sv(code: &str) -> &str {
    match code {
        "en" => "engelska",
        "sv" => "svenska",
        "da" => "danska",
        "no" => "norska",
        "fi" => "finska",
        "is" => "isländska",
        "et" => "estniska",
        "de" => "tyska",
        "fr" => "franska",
        "es" => "spanska",
        "it" => "italienska",
        "nl" => "nederländska",
        "pl" => "polska",
        "pt" => "portugisiska",
        "ru" => "ryska",
        "uk" => "ukrainska",
        "el" => "grekiska",
        "tr" => "turkiska",
        "ar" => "arabiska",
        "ja" => "japanska",
        "ko" => "koreanska",
        "zh" => "kinesiska",
        other => other,
    }
}

pub fn language_name_en(code: &str) -> &str {
    match code {
        "en" => "English",
        "sv" => "Swedish",
        "da" => "Danish",
        "no" => "Norwegian",
        "fi" => "Finnish",
        "is" => "Icelandic",
        "et" => "Estonian",
        "de" => "German",
        "fr" => "French",
        "es" => "Spanish",
        "it" => "Italian",
        "nl" => "Dutch",
        "pl" => "Polish",
        "pt" => "Portuguese",
        "ru" => "Russian",
        "uk" => "Ukrainian",
        "el" => "Greek",
        "tr" => "Turkish",
        "ar" => "Arabic",
        "ja" => "Japanese",
        "ko" => "Korean",
        "zh" => "Chinese",
        other => other,
    }
}

/// True if `query` (lowercase) is in the code or the native, English or Swedish name.
pub fn language_matches(code: &str, query: &str) -> bool {
    [code, language_name(code), language_name_en(code), language_name_sv(code)].iter().any(|n| n.to_lowercase().contains(query))
}

/// Native name of a CLDR language code, for the settings list.
pub fn language_name(code: &str) -> &str {
    match code {
        "en" => "English",
        "sv" => "Svenska",
        "da" => "Dansk",
        "no" => "Norsk",
        "fi" => "Suomi",
        "is" => "Íslenska",
        "et" => "Eesti",
        "de" => "Deutsch",
        "fr" => "Français",
        "es" => "Español",
        "it" => "Italiano",
        "nl" => "Nederlands",
        "pl" => "Polski",
        "pt" => "Português",
        "ru" => "Русский",
        "uk" => "Українська",
        "el" => "Ελληνικά",
        "tr" => "Türkçe",
        "ar" => "العربية",
        "ja" => "日本語",
        "ko" => "한국어",
        "zh" => "中文",
        other => other,
    }
}

impl EmojiData {
    pub fn load(languages: &[String]) -> EmojiData {
        let mut list: Vec<Emoji> = BASE
            .lines()
            .filter_map(|l| {
                let mut f = l.split('\t');
                let ch = f.next()?.to_string();
                let group = f.next()?;
                let tone = f.next()? == "1";
                let name = f.next()?.to_string();
                let group = GROUPS.iter().position(|g| g.0 == group).unwrap_or(GROUPS.len() - 1);
                Some(Emoji { search: name.to_lowercase(), ch, group, tone, name })
            })
            .collect();
        let index: std::collections::HashMap<String, usize> = list.iter().enumerate().map(|(i, e)| (e.ch.clone(), i)).collect();
        let mut named = vec![false; list.len()];
        let mut missing = Vec::new();
        let mut langs: Vec<&str> = languages.iter().map(String::as_str).collect();
        if langs.is_empty() {
            langs.push("en");
        }
        for lang in langs {
            let Some(text) = read_lang(lang) else {
                missing.push(lang.to_string());
                continue;
            };
            for line in text.lines() {
                let mut f = line.split('\t');
                let (Some(ch), Some(name), kw) = (f.next(), f.next(), f.next().unwrap_or("")) else { continue };
                let Some(&i) = index.get(ch) else { continue };
                let e = &mut list[i];
                if !named[i] && !name.is_empty() {
                    e.name = name.to_string();
                    named[i] = true;
                }
                e.search.push(' ');
                e.search.push_str(&name.to_lowercase());
                for k in kw.split('|') {
                    e.search.push(' ');
                    e.search.push_str(&k.to_lowercase());
                }
            }
        }
        EmojiData { list, missing }
    }
}

/// The emoji with the skin tone applied, when it takes one.
pub fn with_tone(ch: &str, tone: bool, t: SkinTone) -> String {
    let Some(m) = t.modifier().filter(|_| tone) else { return ch.to_string() };
    let mut cs = ch.chars().filter(|c| *c != '\u{FE0F}');
    let mut out = String::new();
    if let Some(first) = cs.next() {
        out.push(first);
        out.push(m);
    }
    out.extend(cs);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_and_searches_swedish() {
        let d = EmojiData::load(&["sv".into(), "en".into()]);
        assert!(d.list.len() > 1800);
        assert!(d.missing.is_empty());
        let heart = d.list.iter().find(|e| e.search.contains("hjärta")).unwrap();
        assert!(heart.search.contains("heart"));
        let grin = d.list.iter().find(|e| e.ch == "😀").unwrap();
        assert_eq!(grin.name, "ansikte med stort leende");
    }

    #[test]
    fn language_search() {
        assert!(language_matches("de", "tysk"));
        assert!(language_matches("de", "german"));
        assert!(language_matches("de", "deutsch"));
        assert!(language_matches("ja", "日本"));
        assert!(!language_matches("fr", "tysk"));
    }

    #[test]
    fn skin_tones() {
        assert_eq!(with_tone("👋", true, SkinTone::Medium), "👋🏽");
        assert_eq!(with_tone("👋", true, SkinTone::None), "👋");
        assert_eq!(with_tone("😀", false, SkinTone::Dark), "😀");
    }
}

