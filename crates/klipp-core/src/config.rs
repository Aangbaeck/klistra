//! User settings, stored as TOML in `~/.config/klipp/config.toml`.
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
    pub modules: Modules,
    pub formats: Formats,
    pub rules: Vec<Rule>,
    pub templates: Vec<Template>,
    pub gif: Gif,
    pub ui: Ui,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            onboarded: false,
            history: History::default(),
            privacy: Privacy::default(),
            hotkey: Hotkey::default(),
            paste: Paste::default(),
            modules: Modules::default(),
            formats: Formats::default(),
            rules: vec![Rule {
                name: "Strip tracking parameters".into(),
                pattern: r"[?&](utm_[a-z]+|fbclid|gclid)=[^&#\s]*".into(),
                replacement: String::new(),
                enabled: false,
            }],
            templates: crate::templates::defaults(),
            gif: Gif::default(),
            ui: Ui::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct History {
    /// Unpinned clips kept, oldest dropped first.
    pub max_items: usize,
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
            max_items: 100,
            max_age_days: 0,
            save_images: true,
            max_image_bytes: 25 * 1024 * 1024,
            max_text_bytes: 2 * 1024 * 1024,
            move_to_top_on_paste: true,
            ignore_blank: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Privacy {
    /// Skip clips that password managers mark as secret.
    pub respect_password_hints: bool,
    /// Application ids or window classes whose clips are never saved, matched
    /// case insensitively as substrings.
    pub ignored_apps: Vec<String>,
    /// Run the secret patterns on every text clip.
    pub filter_patterns: bool,
    /// Also skip single tokens that look random (long, mixed, high entropy).
    pub entropy_check: bool,
    pub patterns: Vec<SecretPattern>,
}

impl Default for Privacy {
    fn default() -> Self {
        Self {
            respect_password_hints: true,
            ignored_apps: ["keepassxc", "bitwarden", "1password", "enpass", "proton pass", "kwalletmanager", "seahorse"]
                .map(String::from)
                .to_vec(),
            filter_patterns: true,
            entropy_check: true,
            patterns: crate::secrets::default_patterns(),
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
            delay_ms: 140,
            set_primary: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Modules {
    pub favorites: bool,
    pub templates: bool,
    pub emoji: bool,
    pub gifs: bool,
}

impl Default for Modules {
    fn default() -> Self {
        Self { favorites: true, templates: true, emoji: true, gifs: false }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Formats {
    /// Ids of formats pulled to the top, in this order.
    pub favorites: Vec<String>,
    /// Ids of formats not shown in the list.
    pub hidden: Vec<String>,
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
pub struct Gif {
    /// `klipy` or `giphy`.
    pub provider: String,
    pub api_key: String,
    /// Content rating: `g`, `pg`, `pg-13` or `r`.
    pub rating: String,
    pub paste_as: GifPaste,
    pub locale: String,
}

impl Default for Gif {
    fn default() -> Self {
        Self { provider: "klipy".into(), api_key: String::new(), rating: "pg-13".into(), paste_as: GifPaste::Url, locale: "sv_SE".into() }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RenderMode {
    /// Glass effects.
    Full,
    /// Integrated GPU, reduced transparency and motion, no GIF tab.
    Lite,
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
    pub mode: RenderMode,
    pub theme: ThemeMode,
    pub accent: String,
    pub width: f32,
    pub height: f32,
    /// Open the popup at the mouse pointer (X11, and KWin through its script).
    pub follow_mouse: bool,
    /// Close when the popup loses focus.
    pub close_on_blur: bool,
    /// Language of emoji search besides English, as a CLDR code.
    pub emoji_language: String,
    pub show_source_app: bool,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            mode: RenderMode::Full,
            theme: ThemeMode::Auto,
            accent: "blue".into(),
            width: 400.0,
            height: 560.0,
            follow_mouse: true,
            close_on_blur: true,
            emoji_language: "sv".into(),
            show_source_app: true,
        }
    }
}

impl Config {
    /// Reads the file, falling back to defaults when it is missing or broken.
    /// A broken file is logged and kept, so a typo does not wipe settings.
    pub fn load_from(path: &Path) -> Config {
        match std::fs::read_to_string(path) {
            Ok(s) => match toml::from_str(&s) {
                Ok(c) => c,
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

    /// True when `app` matches one of the ignored applications.
    pub fn is_ignored_app(&self, app: &str) -> bool {
        let a = app.to_lowercase();
        self.privacy.ignored_apps.iter().any(|i| !i.trim().is_empty() && a.contains(&i.trim().to_lowercase()))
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
        assert!(c.modules.emoji);
    }

    #[test]
    fn ignored_apps_match_substrings() {
        let c = Config::default();
        assert!(c.is_ignored_app("org.keepassxc.KeePassXC"));
        assert!(!c.is_ignored_app("firefox"));
    }
}
