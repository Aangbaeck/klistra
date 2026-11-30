//! One entry of the clipboard history.

use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClipData {
    Text { text: String },
    /// A PNG file in the data directory, named by `file`.
    Image { file: String, width: u32, height: u32, bytes: usize },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Clip {
    pub id: u64,
    #[serde(flatten)]
    pub data: ClipData,
    /// Content hash, used to fold duplicates.
    pub hash: u64,
    /// Milliseconds since the epoch.
    pub created: i64,
    /// Milliseconds since the epoch; strictly increasing, so it also orders the history.
    pub last_used: i64,
    #[serde(default)]
    pub uses: u32,
    /// Pinned clips are never pruned and sort first.
    #[serde(default)]
    pub pinned: bool,
    /// Order among pinned clips, lowest first.
    #[serde(default)]
    pub pin_order: i64,
    /// Application the clip came from, when the platform tells.
    #[serde(default)]
    pub source: Option<String>,
    /// The text is only the start of the clip (lists and search results carry
    /// previews; the whole text stays on disk until it is needed).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// Text read from an image clip by OCR.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr: Option<String>,
    /// Words that find the clip but are not part of it, such as the search
    /// that found a GIF in the GIFs tab. Never pasted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Why this clip looks like a secret (such as "GitHub token"). Secrets are
    /// kept only in the daemon's memory, never on disk, until `expires`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// When a secret disappears, in milliseconds since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<i64>,
}

impl Clip {
    pub fn text(&self) -> Option<&str> {
        match &self.data {
            ClipData::Text { text } => Some(text),
            ClipData::Image { .. } => None,
        }
    }

    /// The text with all but its first few characters hidden, for secrets.
    pub fn masked(&self) -> String {
        let t = self.text().unwrap_or("").trim();
        let shown: String = t.chars().take(4).collect();
        format!("{shown}••••••••")
    }

    pub fn is_image(&self) -> bool {
        matches!(self.data, ClipData::Image { .. })
    }

    /// A short single line for list rows.
    pub fn preview(&self, max_chars: usize) -> String {
        match &self.data {
            ClipData::Text { text } => {
                let mut out = String::new();
                let mut last_space = false;
                for c in text.trim().chars() {
                    let c = if c.is_whitespace() { ' ' } else { c };
                    if c == ' ' && last_space {
                        continue;
                    }
                    last_space = c == ' ';
                    out.push(c);
                    if out.chars().count() >= max_chars {
                        out.push('…');
                        break;
                    }
                }
                out
            }
            ClipData::Image { width, height, .. } => format!("Image {width} × {height}"),
        }
    }

    /// Text used by search: the text itself, or a description of an image.
    pub fn search_text(&self) -> String {
        match &self.data {
            ClipData::Text { text } => text.clone(),
            ClipData::Image { width, height, file, .. } => {
                let gif = if file.ends_with(".gif") { "gif " } else { "" };
                format!("image bild {gif}{width}x{height} {} {}", self.ocr.as_deref().unwrap_or(""), self.label.as_deref().unwrap_or(""))
            }
        }
    }
}

/// Stable 64 bit hash (FNV-1a), so stored hashes survive restarts and Rust upgrades.
pub fn content_hash(bytes: &[u8]) -> u64 {
    let mut h = Fnv(0xcbf29ce484222325);
    bytes.hash(&mut h);
    h.0
}

struct Fnv(u64);
impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= *b as u64;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
}
