//! klipp's own text in the user's language. The English text is the key:
//! `tr("Paste as")` gives "Klistra in som" in Swedish, and English (or a
//! text without a translation) comes back unchanged.
//!
//! Text with values uses `{name}` placeholders, filled by `trf`:
//! `trf("{n} clips", &[("n", &n.to_string())])`.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

mod sv;

/// Languages klipp is translated to: (code, name in that language).
pub const LANGUAGES: &[(&str, &str)] = &[("en", "English"), ("sv", "Svenska")];

static LANG: AtomicU8 = AtomicU8::new(0);

/// Sets the language from the setting: "auto" follows the desktop's
/// interface language.
pub fn set(setting: &str) {
    let code = if setting == "auto" { desktop() } else { setting.to_string() };
    LANG.store(if code == "sv" { 1 } else { 0 }, Ordering::Relaxed);
}

/// The desktop's interface language as a two letter code.
pub fn desktop() -> String {
    for v in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(l) = std::env::var(v)
            && l.len() >= 2
            && l != "C"
            && l != "POSIX"
        {
            return l[..2].to_string();
        }
    }
    "en".into()
}

/// The language in use, as a two letter code.
pub fn current() -> &'static str {
    match LANG.load(Ordering::Relaxed) {
        1 => "sv",
        _ => "en",
    }
}

fn swedish() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| sv::ALL.iter().flat_map(|t| t.iter().copied()).collect())
}

/// The text in the current language.
pub fn tr(en: &'static str) -> &'static str {
    match LANG.load(Ordering::Relaxed) {
        1 => swedish().get(en).copied().unwrap_or(en),
        _ => en,
    }
}

/// The text in the current language, with `{name}` placeholders filled.
pub fn trf(en: &'static str, args: &[(&str, &str)]) -> String {
    let mut s = tr(en).to_string();
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_and_falls_back() {
        set("sv");
        assert_eq!(tr("Paste as"), "Klistra in som");
        assert_eq!(tr("no such text"), "no such text");
        assert_eq!(trf("{n} picked", &[("n", "3")]), "3 valda");
        set("en");
        assert_eq!(tr("Paste as"), "Paste as");
    }

    /// Every translation keeps the placeholders of its English text.
    #[test]
    fn placeholders_match() {
        let re = |s: &str| {
            let mut v: Vec<String> = s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|x| x.0.to_string())).collect();
            v.sort();
            v
        };
        for (en, sv) in sv::ALL.iter().flat_map(|t| t.iter()) {
            assert_eq!(re(en), re(sv), "placeholders differ: {en:?} / {sv:?}");
        }
    }

    /// No English text is listed twice.
    #[test]
    fn no_duplicates() {
        let mut seen = std::collections::HashSet::new();
        for (en, _) in sv::ALL.iter().flat_map(|t| t.iter()) {
            assert!(seen.insert(*en), "listed twice: {en:?}");
        }
    }
}
