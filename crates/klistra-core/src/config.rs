//! User settings, stored as TOML in `~/.config/klistra/config.toml`.
//!
//! Every field has a default, so an empty or partial file is valid and new
//! settings appear without migrations.

use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::rules::Rule;
use crate::secrets::SecretPattern;
use crate::templates::Template;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// Set when the onboarding guide has been completed or skipped.
    pub onboarded: bool,
    pub history: History,
    pub privacy: Privacy,
    pub hotkey: Hotkey,
    pub paste: Paste,
    pub formats: Formats,
    pub rules: Vec<Rule>,
    pub ui: Ui,
    pub ocr: Ocr,
    /// Each tab of the popup is a plugin with its own settings.
    pub plugins: Plugins,
}

/// Text recognition in image clips, with Tesseract.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Ocr {
    pub enabled: bool,
    /// Tesseract language codes, such as `eng` and `swe`.
    pub languages: Vec<String>,
    /// The Tesseract program.
    pub command: String,
    /// Images larger than this many megapixels are skipped.
    pub max_megapixels: f32,
    /// Drop an image whose text looks like a secret (a screenshot of a key).
    pub filter_secrets: bool,
}

impl Default for Ocr {
    fn default() -> Self {
        Self { enabled: true, languages: vec!["eng".into()], command: "tesseract".into(), max_megapixels: 40.0, filter_secrets: true }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            onboarded: false,
            history: History::default(),
            privacy: Privacy::default(),
            hotkey: Hotkey::default(),
            paste: Paste::default(),
            formats: Formats::default(),
            rules: vec![Rule {
                name: "Strip tracking parameters".into(),
                pattern: r"[?&](utm_[a-z]+|fbclid|gclid)=[^&#\s]*".into(),
                replacement: String::new(),
                enabled: false,
            }],
            ui: Ui::default(),
            ocr: Ocr::default(),
            plugins: Plugins::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct History {
    /// Unpinned clips kept, oldest dropped first. All of them live on disk,
    /// indexed for search.
    pub max_items: usize,
    /// The newest clips kept whole in the daemon's memory; the rest are read
    /// from disk when needed.
    pub memory_items: usize,
    /// Drop unpinned clips older than this. `0` keeps them forever.
    pub max_age_days: u32,
    pub save_images: bool,
    /// Larger images are not saved.
    pub max_image_bytes: usize,
    /// Longer texts are not saved.
    pub max_text_bytes: usize,
    /// Pasting an older clip moves it to the top.
    pub move_to_top_on_paste: bool,
    /// Text that is only whitespace is ignored.
    pub ignore_blank: bool,
}

impl Default for History {
    fn default() -> Self {
        Self {
            max_items: 1000,
            memory_items: 10,
            max_age_days: 0,
            save_images: true,
            max_image_bytes: 38 * 1024 * 1024,
            max_text_bytes: 4 * 1024 * 1024,
            move_to_top_on_paste: true,
            ignore_blank: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Privacy {
    /// Clips that password managers mark as secret are secrets.
    pub respect_password_hints: bool,
    /// Application ids or window classes whose clips are all secrets, matched
    /// case insensitively as substrings.
    #[serde(alias = "ignored_apps")]
    pub secret_apps: Vec<String>,
    /// Text matching the secret patterns is a secret.
    pub filter_patterns: bool,
    /// Every secret, whatever made it one, is kept this many minutes in
    /// memory only and never on disk. 0: not kept at all. Images that are
    /// secrets are never kept.
    pub keep_secrets_minutes: u32,
    /// Also skip single tokens that look random (long, mixed, high entropy).
    pub entropy_check: bool,
    pub patterns: Vec<SecretPattern>,
    /// The built in patterns this config has already been given, name to
    /// pattern. A new built in pattern is added once (deleting it sticks),
    /// and a changed one replaces the old version if that was not edited.
    pub seen_patterns: std::collections::BTreeMap<String, String>,
}

/// Built in patterns as they were before they changed: a config still holding
/// one of these unedited gets the current version.
const FORMER_PATTERNS: &[(&str, &str)] = &[(
    "Assigned secret",
    r#"(?i)\b(password|passwd|pwd|secret|api[_-]?key|access[_-]?token|auth[_-]?token|client[_-]?secret)\b\s*[:=]\s*['"]?[^\s'"]{8,}"#,
)];

impl Privacy {
    /// Brings the built in patterns up to date; true if anything changed.
    pub fn update_patterns(&mut self) -> bool {
        let mut changed = false;
        for d in crate::secrets::default_patterns() {
            let old = self.seen_patterns.get(&d.name).cloned();
            match self.patterns.iter_mut().find(|p| p.name == d.name) {
                Some(p) => {
                    let unedited = old.as_deref() == Some(p.pattern.as_str())
                        || FORMER_PATTERNS.iter().any(|(n, f)| *n == d.name && *f == p.pattern);
                    if p.pattern != d.pattern && unedited {
                        p.pattern = d.pattern.clone();
                        changed = true;
                    }
                }
                // Not there: new to this config, or deleted by the user.
                None if old.is_none() => {
                    self.patterns.push(d.clone());
                    changed = true;
                }
                None => {}
            }
            if old.as_deref() != Some(d.pattern.as_str()) {
                self.seen_patterns.insert(d.name.clone(), d.pattern.clone());
                changed = true;
            }
        }
        changed
    }
}

impl Default for Privacy {
    fn default() -> Self {
        Self {
            respect_password_hints: true,
            secret_apps: ["keepassxc", "bitwarden", "1password", "enpass", "proton pass", "kwalletmanager", "seahorse"]
                .map(String::from)
                .to_vec(),
            filter_patterns: true,
            keep_secrets_minutes: 10,
            entropy_check: true,
            patterns: crate::secrets::default_patterns(),
            seen_patterns: crate::secrets::default_patterns().into_iter().map(|p| (p.name, p.pattern)).collect(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Hotkey {
    /// Preferred trigger, in the XDG shortcut format (`SUPER+V`).
    pub trigger: String,
    /// Used on X11 when the preferred one is taken.
    pub fallback: String,
    /// Register through the XDG GlobalShortcuts portal on Wayland.
    pub use_portal: bool,
}

impl Default for Hotkey {
    fn default() -> Self {
        Self { trigger: "SUPER+V".into(), fallback: "CTRL+ALT+V".into(), use_portal: true }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PasteKey {
    CtrlV,
    CtrlShiftV,
    ShiftInsert,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Paste {
    /// Send a paste key press after choosing a clip. Off: only copy.
    pub auto_paste: bool,
    pub key: PasteKey,
    /// Window classes that get Ctrl+Shift+V (terminals), substring match.
    pub terminal_apps: Vec<String>,
    /// Wait for focus to return to the previous window, in milliseconds.
    pub delay_ms: u64,
    /// Also set the primary selection, so middle click pastes the same.
    pub set_primary: bool,
}

impl Default for Paste {
    fn default() -> Self {
        Self {
            auto_paste: true,
            key: PasteKey::CtrlV,
            terminal_apps: ["konsole", "kitty", "alacritty", "foot", "wezterm", "gnome-terminal", "ptyxis", "xterm", "terminator", "tilix", "ghostty", "yakuake"]
                .map(String::from)
                .to_vec(),
            delay_ms: 60,
            set_primary: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Formats {
    /// Ids of formats not shown in the list.
    pub hidden: Vec<String>,
    /// Ids of formats that start hidden but were turned on.
    pub shown: Vec<String>,
    /// Order of the formats in the Shift+Enter list, by id. Formats not
    /// listed follow in their built in order.
    pub order: Vec<String>,
    /// Put between clips when several are pasted at once.
    pub separator: String,
}

impl Default for Formats {
    fn default() -> Self {
        Formats {
            hidden: vec!["base64_encode".into()],
            shown: vec!["json_pretty".into(), "json_compact".into()],
            order: Vec::new(),
            separator: "\\n".into(),
        }
    }
}

/// Separators offered for joining several clips: label and value.
pub const SEPARATORS: [(&str, &str); 5] = [("New line", "\n"), ("Blank line", "\n\n"), ("Space", " "), ("Comma", ", "), ("Tab", "\t")];

/// A separator as typed (`\n` and `\t` stand for a new line and a tab).
pub fn unescape_separator(s: &str) -> String {
    s.replace("\\n", "\n").replace("\\t", "\t")
}

/// The separator with new lines and tabs written as `\n` and `\t`.
pub fn escape_separator(s: &str) -> String {
    s.replace('\n', "\\n").replace('\t', "\\t")
}

impl Formats {
    pub fn is_visible(&self, id: &str, default_visible: bool) -> bool {
        !self.hidden.iter().any(|h| h == id) && (default_visible || self.shown.iter().any(|h| h == id))
    }

    pub fn set_visible(&mut self, id: &str, on: bool) {
        self.hidden.retain(|h| h != id);
        self.shown.retain(|h| h != id);
        if on {
            self.shown.push(id.to_string());
        } else {
            self.hidden.push(id.to_string());
        }
    }

    /// `ids` sorted by the user's order; unlisted ones keep their place after.
    pub fn ordered<'a>(&self, ids: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
        let mut v: Vec<&str> = ids.into_iter().collect();
        v.sort_by_key(|id| self.order.iter().position(|o| o == id).unwrap_or(usize::MAX));
        v
    }

    /// Moves `id` one step up (`-1`) or down (`1`) among `all`.
    pub fn move_format(&mut self, all: &[&str], id: &str, step: i32) {
        let mut v: Vec<String> = self.ordered(all.iter().copied()).into_iter().map(String::from).collect();
        let Some(i) = v.iter().position(|x| x == id) else { return };
        let j = (i as i32 + step).clamp(0, v.len() as i32 - 1) as usize;
        v.swap(i, j);
        self.order = v;
    }

}

/// How the popup trades speed for looks.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Performance {
    /// The popup process stays loaded between uses (GPU device, fonts and
    /// thumbnails kept), so it opens in a few milliseconds. Short, damped
    /// animations. Costs some memory while hidden.
    #[serde(alias = "lite")]
    Fast,
    /// Started on each use and gone afterwards. Quick animations.
    Balanced,
    /// Started on each use, full liquid animations and an opening animation.
    #[serde(alias = "full")]
    Pretty,
}

impl Performance {
    /// The popup always stays loaded now: the other modes looked the same
    /// and only opened slower. The setting is kept so old files load.
    pub fn resident(self) -> bool {
        true
    }
}

/// How much room rows and cards get around their content.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    Compact,
    #[default]
    Normal,
    Spacious,
}

impl Density {
    /// Factor on paddings and gaps.
    pub fn factor(self) -> f32 {
        match self {
            Density::Compact => 0.5,
            Density::Normal => 1.0,
            Density::Spacious => 1.5,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Ui {
    #[serde(alias = "mode")]
    pub performance: Performance,
    /// Extra factor on animation speed, on top of the performance mode.
    pub animation_speed: f32,
    /// No longer used: klistra always asks for the power-saving GPU, which on
    /// machines with two keeps the discrete one asleep.
    pub low_power_gpu: bool,
    pub theme: ThemeMode,
    /// Scene behind the glass: aurora, fjord, ember, moss, dusk, lagoon or graphite.
    pub look: String,
    pub accent: String,
    pub width: f32,
    pub height: f32,
    /// Open the popup at the mouse pointer (X11, and KWin through its script).
    pub follow_mouse: bool,
    /// Close when the popup loses focus.
    pub close_on_blur: bool,
    /// Skip the desktop's closing animation for klistra's windows.
    pub instant_close: bool,
    pub show_source_app: bool,
    /// Body text size in points.
    pub font_size: f32,
    /// Glass transparency, 0 clearest to 1 fully tinted.
    pub frost: f32,
    pub high_contrast: bool,
    /// Show relative times ("2 min") on history rows.
    pub show_times: bool,
    /// Show how many times a clip was pasted ("pasted 2×").
    pub show_use_count: bool,
    /// Icon in the system tray, with a menu.
    pub tray_icon: bool,
    /// Translucent window with rounded corners; on KDE Plasma the desktop
    /// behind it is blurred. Off: an opaque rectangle.
    pub window_glass: bool,
    /// Corner radius of the window in points.
    pub corner_radius: f32,
    /// How opaque the window's own background is, 0.3 to 1.
    pub window_opacity: f32,
    /// Padding of rows and cards.
    pub density: Density,
    /// The clipboard list runs from the bottom up: the newest clip is at the
    /// bottom, next to the search field, which is at the bottom too.
    pub newest_at_bottom: bool,
    /// Font family for klistra's text; empty: the desktop's interface font.
    pub font: String,
    /// Language of klistra's own text: "auto" (the desktop's), "en" or "sv".
    pub language: String,
    /// Size of the settings window, as the user left it.
    pub settings_width: f32,
    pub settings_height: f32,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            performance: Performance::Fast,
            animation_speed: 1.0,
            low_power_gpu: false,
            theme: ThemeMode::Dark,
            look: "graphite".into(),
            accent: "#7C8BA1".into(),
            width: 775.0,
            height: 672.0,
            follow_mouse: true,
            close_on_blur: true,
            instant_close: true,
            show_source_app: false,
            font_size: 14.0,
            frost: 1.0,
            high_contrast: true,
            show_times: false,
            show_use_count: false,
            tray_icon: true,
            window_glass: true,
            corner_radius: 18.0,
            window_opacity: 1.0,
            density: Density::Normal,
            newest_at_bottom: false,
            font: "Noto Sans".into(),
            language: "auto".into(),
            settings_width: 960.0,
            settings_height: 680.0,
        }
    }
}

/// Ids of the built in plugins, in their default tab order.
pub const PLUGIN_IDS: &[&str] = &["history", "emoji", "gifs", "favorites", "templates", "symbols", "kaomoji", "emoticons", "cjk"];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Plugins {
    /// Tab order by plugin id. Missing ids are appended in default order.
    pub order: Vec<String>,
    pub history: HistoryPlugin,
    pub favorites: FavoritesPlugin,
    pub templates: TemplatesPlugin,
    pub emoji: EmojiPlugin,
    pub gifs: GifsPlugin,
    /// Character tabs, off until chosen in the setup guide or the settings.
    pub symbols: CharTab,
    pub kaomoji: CharTab,
    pub emoticons: CharTab,
    pub cjk: CharTab,
}

/// A tab of characters to paste (symbols, kaomoji, emoticons, CJK).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CharTab {
    pub enabled: bool,
}

impl Default for Plugins {
    fn default() -> Self {
        Self {
            order: PLUGIN_IDS.iter().map(|s| s.to_string()).collect(),
            history: HistoryPlugin::default(),
            favorites: FavoritesPlugin::default(),
            templates: TemplatesPlugin::default(),
            emoji: EmojiPlugin::default(),
            gifs: GifsPlugin::default(),
            symbols: CharTab::default(),
            kaomoji: CharTab::default(),
            emoticons: CharTab::default(),
            cjk: CharTab::default(),
        }
    }
}

impl Plugins {
    /// Tab order with unknown ids dropped and missing ones appended.
    pub fn ordered(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = self.order.iter().filter_map(|o| PLUGIN_IDS.iter().copied().find(|p| p == o)).collect();
        out.dedup();
        for p in PLUGIN_IDS {
            if !out.contains(p) {
                out.push(p);
            }
        }
        out
    }

    /// The clipboard tab is always on.
    pub fn enabled(&self, id: &str) -> bool {
        match id {
            "history" => true,
            "favorites" => self.favorites.enabled,
            "templates" => self.templates.enabled,
            "emoji" => self.emoji.enabled,
            "gifs" => self.gifs.enabled,
            "symbols" => self.symbols.enabled,
            "kaomoji" => self.kaomoji.enabled,
            "emoticons" => self.emoticons.enabled,
            "cjk" => self.cjk.enabled,
            _ => false,
        }
    }

    pub fn set_enabled(&mut self, id: &str, on: bool) {
        match id {
            "favorites" => self.favorites.enabled = on,
            "templates" => self.templates.enabled = on,
            "emoji" => self.emoji.enabled = on,
            "gifs" => self.gifs.enabled = on,
            "symbols" => self.symbols.enabled = on,
            "kaomoji" => self.kaomoji.enabled = on,
            "emoticons" => self.emoticons.enabled = on,
            "cjk" => self.cjk.enabled = on,
            _ => {}
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HistoryPlugin {
    /// Show image clips as thumbnails.
    pub thumbnails: bool,
    /// Lines of text shown per row (1 to 3).
    pub preview_lines: u8,
    /// Search matches letters in order with gaps (`hlwd` finds `hello world`).
    pub fuzzy_search: bool,
    /// Templates also show up when searching the clipboard tab.
    pub include_templates: bool,
}

impl Default for HistoryPlugin {
    fn default() -> Self {
        Self { thumbnails: true, preview_lines: 2, fuzzy_search: true, include_templates: true }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FavoritesPlugin {
    pub enabled: bool,
    /// Pinned clips also stay on top of the clipboard tab.
    pub show_in_history: bool,
}

impl Default for FavoritesPlugin {
    fn default() -> Self {
        Self { enabled: true, show_in_history: true }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TemplatesPlugin {
    pub enabled: bool,
    /// Typing this first in the search field searches only templates.
    pub prefix: String,
    pub items: Vec<Template>,
}

impl Default for TemplatesPlugin {
    fn default() -> Self {
        Self { enabled: false, prefix: "/".into(), items: crate::templates::defaults() }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SkinTone {
    #[default]
    None,
    Light,
    MediumLight,
    Medium,
    MediumDark,
    Dark,
}

impl SkinTone {
    pub const ALL: [SkinTone; 6] = [SkinTone::None, SkinTone::Light, SkinTone::MediumLight, SkinTone::Medium, SkinTone::MediumDark, SkinTone::Dark];

    pub fn modifier(self) -> Option<char> {
        let i = Self::ALL.iter().position(|t| *t == self)?;
        if i == 0 { None } else { char::from_u32(0x1F3FA + i as u32) }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EmojiPlugin {
    pub enabled: bool,
    /// CLDR language codes searched, in priority order. Names are shown in the first.
    pub languages: Vec<String>,
    pub skin_tone: SkinTone,
    /// Size of the emoji grid cells in points.
    pub cell_size: f32,
    /// Remember recently used emoji and show them first.
    pub recents: bool,
    pub recent: Vec<String>,
    /// Number of recent emoji kept.
    pub recent_max: usize,
}

impl Default for EmojiPlugin {
    fn default() -> Self {
        Self {
            enabled: true,
            languages: vec!["en".into()],
            skin_tone: SkinTone::None,
            cell_size: 50.0,
            recents: true,
            recent: Vec::new(),
            recent_max: 24,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GifPaste {
    /// The link to the GIF as text. Works in chat apps that unfurl links.
    Url,
    /// The GIF file itself as `image/gif`, plus the link as text.
    File,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GifsPlugin {
    pub enabled: bool,
    /// `klipy`, `tenor_compatible` or `giphy`; providers sit behind one interface.
    pub provider: String,
    pub api_key: String,
    /// API base URL; empty uses the provider's default. Lets a proxy hold the key.
    pub base_url: String,
    /// Anonymous id sent to providers that ask for one (Klipy's customer id).
    pub customer_id: String,
    /// Content rating: `g`, `pg`, `pg-13` or `r`.
    pub rating: String,
    pub paste_as: GifPaste,
    /// Locale sent to the provider, such as `en_US` or `sv_SE`.
    pub locale: String,
    /// Results per page.
    pub limit: u32,
    /// Play previews; off shows still frames (less GPU and network).
    pub autoplay: bool,
}

impl Default for GifsPlugin {
    fn default() -> Self {
        Self {
            enabled: true,
            provider: "klipy".into(),
            api_key: String::new(),
            base_url: String::new(),
            customer_id: String::new(),
            rating: "r".into(),
            paste_as: GifPaste::File,
            locale: "en_US".into(),
            limit: 24,
            autoplay: true,
        }
    }
}

impl Config {
    /// Reads the file, falling back to defaults when it is missing or broken.
    /// A broken file is logged and kept, so a typo does not wipe settings.
    pub fn load_from(path: &Path) -> Config {
        match std::fs::read_to_string(path) {
            Ok(s) => match toml::from_str::<Config>(&s) {
                Ok(mut c) => {
                    c.privacy.update_patterns();
                    c
                }
                Err(e) => {
                    log::error!("{}: {e}; using defaults", path.display());
                    Config::default()
                }
            },
            Err(_) => Config::default(),
        }
    }

    pub fn load() -> Config {
        Self::load_from(&crate::paths::config_file())
    }

    /// Writes atomically: a temporary file renamed over the old one.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let s = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, s)?;
        std::fs::rename(tmp, path)
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&crate::paths::config_file())
    }

    /// True when `app` matches one of the apps whose clips are secrets.
    pub fn is_secret_app(&self, app: &str) -> bool {
        let a = app.to_lowercase();
        self.privacy.secret_apps.iter().any(|i| !i.trim().is_empty() && a.contains(&i.trim().to_lowercase()))
    }

    pub fn is_terminal(&self, app: &str) -> bool {
        let a = app.to_lowercase();
        self.paste.terminal_apps.iter().any(|i| !i.trim().is_empty() && a.contains(&i.trim().to_lowercase()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let c = Config::default();
        let s = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&s).unwrap();
        assert_eq!(c, back);
    }

    #[test]
    fn partial_file_gets_defaults() {
        let c: Config = toml::from_str("[history]\nmax_items = 7\n").unwrap();
        assert_eq!(c.history.max_items, 7);
        assert!(c.history.save_images);
        assert!(c.plugins.emoji.enabled);
        // Files from before the performance modes still load.
        let old: Config = toml::from_str("[ui]\nmode = \"full\"\n").unwrap();
        assert_eq!(old.ui.performance, Performance::Pretty);
        assert_eq!(c.plugins.ordered()[0], "history");
    }

    #[test]
    fn secret_apps_match_substrings() {
        let c = Config::default();
        assert!(c.is_secret_app("org.keepassxc.KeePassXC"));
        assert!(!c.is_secret_app("firefox"));
    }
}

#[cfg(test)]
mod pattern_update_tests {
    use super::*;

    #[test]
    fn new_patterns_are_added_once_and_unedited_ones_updated() {
        let defaults = crate::secrets::default_patterns();
        let mut p = Privacy::default();
        // An old config: no record of seen patterns, one pattern missing, one
        // in its former version, one edited by the user.
        p.seen_patterns.clear();
        p.patterns.retain(|x| x.name != "Hugging Face token");
        p.patterns.iter_mut().find(|x| x.name == "Assigned secret").unwrap().pattern = FORMER_PATTERNS[0].1.into();
        p.patterns.iter_mut().find(|x| x.name == "npm token").unwrap().pattern = "mine".into();
        assert!(p.update_patterns());
        assert!(p.patterns.iter().any(|x| x.name == "Hugging Face token"));
        let cur = |n: &str| defaults.iter().find(|x| x.name == n).unwrap().pattern.clone();
        assert_eq!(p.patterns.iter().find(|x| x.name == "Assigned secret").unwrap().pattern, cur("Assigned secret"));
        assert_eq!(p.patterns.iter().find(|x| x.name == "npm token").unwrap().pattern, "mine");
        assert!(!p.update_patterns());
        // Deleting a built in pattern sticks.
        p.patterns.retain(|x| x.name != "Hugging Face token");
        assert!(!p.update_patterns());
        assert!(!p.patterns.iter().any(|x| x.name == "Hugging Face token"));
    }
}
