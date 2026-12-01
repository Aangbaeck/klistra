//! Text shaping, layout caching and the glyph/icon atlas.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use cosmic_text::{
    Align as CtAlign, Attrs, Buffer, CacheKey, CacheKeyFlags, Family, FontSystem, Metrics, Shaping,
    SwashCache, SwashContent, Weight as CtWeight, Wrap, fontdb,
};

use crate::geom::{Vec2, vec2};
use crate::icons::Icon;

pub const ATLAS_SIZE: u32 = 2048;
pub const SPRITE_ATLAS_SIZE: u32 = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Weight {
    #[default]
    Regular,
    Medium,
    Semibold,
    Bold,
}

impl Weight {
    fn value(self) -> u16 {
        match self {
            Weight::Regular => 400,
            Weight::Medium => 500,
            Weight::Semibold => 600,
            Weight::Bold => 700,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub weight: Weight,
    pub mono: bool,
    /// Use the color emoji font first. (klistra fork)
    pub emoji: bool,
    /// Italic face of the family. (klistra fork)
    pub italic: bool,
    pub wrap: Option<f32>,
    pub align: TextAlign,
}

impl TextStyle {
    pub fn new(size: f32) -> Self {
        Self { size, weight: Weight::Regular, mono: false, emoji: false, italic: false, wrap: None, align: TextAlign::Left }
    }
    pub fn weight(mut self, w: Weight) -> Self {
        self.weight = w;
        self
    }
    /// Shape with the color emoji font first, so emoji do not fall back to
    /// monochrome glyphs of the interface font. (klistra fork)
    pub fn emoji(mut self) -> Self {
        self.emoji = true;
        self
    }
    /// Italic, for text that is about something rather than part of it.
    /// (klistra fork)
    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }
    pub fn wrap(mut self, width: f32) -> Self {
        self.wrap = Some(width);
        self
    }
    pub fn align(mut self, a: TextAlign) -> Self {
        self.align = a;
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    /// Pen position in points, relative to the layout origin. `y` is the baseline.
    pub pos: Vec2,
    pub advance: f32,
    font: fontdb::ID,
    glyph: u16,
    weight: CtWeight,
    flags: CacheKeyFlags,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub top: f32,
    pub height: f32,
    /// Byte range in the source text.
    pub start: usize,
    pub end: usize,
    /// (byte offset, x) for every cursor stop on the line, in order.
    pub stops: Vec<(usize, f32)>,
}

#[derive(Clone, Debug)]
pub struct TextLayout {
    pub size: Vec2,
    pub font_size: f32,
    pub glyphs: Vec<Glyph>,
    pub lines: Vec<Line>,
}

impl TextLayout {
    /// Position of the caret before byte `index`: (x, top, height).
    pub fn caret(&self, index: usize) -> (f32, f32, f32) {
        for (i, l) in self.lines.iter().enumerate() {
            let last = i + 1 == self.lines.len();
            if index <= l.end || last {
                let next_starts_here = !last && self.lines[i + 1].start == index && index == l.end;
                if next_starts_here {
                    continue;
                }
                let x = l.stops.iter().rev().find(|s| s.0 <= index).map_or(0.0, |s| s.1);
                return (x, l.top, l.height);
            }
        }
        (0.0, 0.0, self.font_size * 1.3)
    }

    /// Byte index closest to a point.
    pub fn hit(&self, p: Vec2) -> usize {
        let Some(line) = self.lines.iter().find(|l| p.y < l.top + l.height).or(self.lines.last()) else {
            return 0;
        };
        let mut best = (f32::MAX, line.start);
        for &(i, x) in &line.stops {
            let d = (x - p.x).abs();
            if d < best.0 {
                best = (d, i);
            }
        }
        best.1
    }
}

/// Where a rasterized glyph lives in its atlas.
#[derive(Clone, Copy, Debug)]
pub struct AtlasEntry {
    pub uv: [f32; 4],
    pub offset: Vec2,
    pub size: Vec2,
    pub color: bool,
}

pub struct AtlasUpload {
    pub color: bool,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

struct Shelf {
    size: u32,
    x: u32,
    y: u32,
    row: u32,
}

impl Shelf {
    fn new(size: u32) -> Self {
        Self { size, x: 1, y: 1, row: 0 }
    }
    fn alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if self.x + w + 1 > self.size {
            self.x = 1;
            self.y += self.row + 1;
            self.row = 0;
        }
        if self.y + h + 1 > self.size || w + 2 > self.size {
            return None;
        }
        let at = (self.x, self.y);
        self.x += w + 1;
        self.row = self.row.max(h);
        Some(at)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Glyph(CacheKey),
    Icon(Icon, u32),
}

pub struct TextEngine {
    pub fonts: FontSystem,
    swash: SwashCache,
    buffer: Buffer,
    layouts: HashMap<u64, (Rc<TextLayout>, u64)>,
    atlas: HashMap<Key, Option<AtlasEntry>>,
    shelf: Shelf,
    sprite_shelf: Shelf,
    pub uploads: Vec<AtlasUpload>,
    pub sans: String,
    /// The interface font found at start, for `set_sans("")`. (klistra fork)
    default_sans: String,
    pub mono: String,
    /// Color emoji family, used by `TextStyle::emoji`. (klistra fork)
    pub emoji: String,
    frame: u64,
    full: bool,
    ppp: f32,
    /// Fonts with COLRv1 glyphs, which swash cannot draw. (klistra fork)
    colr_fonts: HashMap<fontdb::ID, bool>,
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl TextEngine {
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let has =
            |db: &fontdb::Database, name: &str| db.faces().any(|f| f.families.iter().any(|x| x.0 == name));
        let pick =
            |db: &fontdb::Database, names: &[&str]| names.iter().find(|n| has(db, n)).map(|n| n.to_string());
        // The platform's own interface font, so text matches other native apps.
        let sans = pick(
            &db,
            &[
                "SF Pro Text",
                ".SF NS",
                "Inter",
                "Segoe UI Variable",
                "Segoe UI",
                "Cantarell",
                "Noto Sans",
                "DejaVu Sans",
                "Arial",
            ],
        )
        .unwrap_or_else(|| "sans-serif".into());
        let mono = pick(
            &db,
            &["SF Mono", "Cascadia Mono", "Consolas", "JetBrains Mono", "Menlo", "DejaVu Sans Mono"],
        )
        .unwrap_or_else(|| "monospace".into());
        let emoji = pick(&db, &["Noto Color Emoji", "Twemoji", "Twitter Color Emoji", "Apple Color Emoji", "Segoe UI Emoji", "JoyPixels", "EmojiOne Color"])
            .unwrap_or_else(|| sans.clone());
        let mut fonts = FontSystem::new_with_locale_and_db("en-US".into(), db);
        let buffer = Buffer::new(&mut fonts, Metrics::new(16.0, 20.0));
        Self {
            fonts,
            swash: SwashCache::new(),
            buffer,
            layouts: HashMap::new(),
            atlas: HashMap::new(),
            shelf: Shelf::new(ATLAS_SIZE),
            sprite_shelf: Shelf::new(SPRITE_ATLAS_SIZE),
            uploads: Vec::new(),
            default_sans: sans.clone(),
            sans,
            mono,
            emoji,
            frame: 0,
            full: false,
            ppp: 1.0,
            colr_fonts: HashMap::new(),
        }
    }

    /// Font families installed on the system, sorted, without duplicates.
    /// (klistra fork)
    pub fn families(&self) -> Vec<String> {
        let mut v: Vec<String> = self.fonts.db().faces().filter_map(|f| f.families.first().map(|x| x.0.clone())).collect();
        v.sort_by_key(|a| a.to_lowercase());
        v.dedup();
        v
    }

    /// Uses this family for ordinary text; empty or not installed: the
    /// platform's interface font. (klistra fork)
    pub fn set_sans(&mut self, family: &str) {
        let installed = !family.is_empty() && self.fonts.db().faces().any(|f| f.families.iter().any(|x| x.0 == family));
        let want = if installed { family.to_string() } else { self.default_sans.clone() };
        if want != self.sans {
            self.sans = want;
            self.layouts.clear();
            self.full = true;
        }
    }

    /// The platform's interface font, as found at start. (klistra fork)
    pub fn default_sans(&self) -> &str {
        &self.default_sans
    }

    /// Register a font file. The family becomes available by name.
    pub fn add_font(&mut self, bytes: Vec<u8>) {
        self.fonts.db_mut().load_font_data(bytes);
        self.layouts.clear();
    }

    pub fn begin_frame(&mut self, ppp: f32) {
        self.frame += 1;
        if ppp != self.ppp {
            self.ppp = ppp;
            self.layouts.clear();
            self.full = true;
        }
        if self.full {
            // Start over with an empty atlas; visible glyphs are rasterized again
            // during this frame.
            self.full = false;
            self.atlas.clear();
            self.shelf = Shelf::new(ATLAS_SIZE);
            self.sprite_shelf = Shelf::new(SPRITE_ATLAS_SIZE);
            self.uploads.clear();
        }
        if self.frame.is_multiple_of(240) {
            let f = self.frame;
            self.layouts.retain(|_, v| f - v.1 < 240);
        }
    }

    pub fn layout(&mut self, text: &str, st: &TextStyle) -> Rc<TextLayout> {
        let mut h = std::hash::DefaultHasher::new();
        text.hash(&mut h);
        st.size.to_bits().hash(&mut h);
        st.weight.hash(&mut h);
        st.mono.hash(&mut h);
        st.emoji.hash(&mut h);
        st.italic.hash(&mut h);
        st.wrap.map(f32::to_bits).hash(&mut h);
        st.align.hash(&mut h);
        let key = h.finish();
        if let Some((l, used)) = self.layouts.get_mut(&key) {
            *used = self.frame;
            return l.clone();
        }
        let l = Rc::new(self.shape(text, st));
        self.layouts.insert(key, (l.clone(), self.frame));
        l
    }

    fn shape(&mut self, text: &str, st: &TextStyle) -> TextLayout {
        let ppp = self.ppp;
        let px = st.size * ppp;
        let line_h = (px * 1.28).round();
        let family = if st.emoji {
            self.emoji.clone()
        } else if st.mono {
            self.mono.clone()
        } else {
            self.sans.clone()
        };
        let mut attrs = Attrs::new().family(Family::Name(&family)).weight(CtWeight(st.weight.value()));
        if st.italic {
            attrs = attrs.style(cosmic_text::Style::Italic);
        }
        let align = match st.align {
            TextAlign::Left => None,
            TextAlign::Center => Some(CtAlign::Center),
            TextAlign::Right => Some(CtAlign::Right),
        };
        let b = &mut self.buffer;
        b.set_metrics(Metrics::new(px, line_h));
        b.set_wrap(if st.wrap.is_some() { Wrap::WordOrGlyph } else { Wrap::None });
        b.set_size(st.wrap.map(|w| w * ppp), None);
        // Emoji in ordinary text use the color emoji font, so they do not fall
        // back to monochrome glyphs of the interface font. (klistra fork)
        if !st.emoji && text.chars().any(is_emoji) && self.emoji != family {
            let emoji_attrs = Attrs::new().family(Family::Name(&self.emoji)).weight(CtWeight(st.weight.value()));
            let spans = emoji_runs(text).into_iter().map(|(run, e)| (run, if e { emoji_attrs.clone() } else { attrs.clone() }));
            b.set_rich_text(spans, &attrs, Shaping::Advanced, align);
        } else {
            b.set_text(text, &attrs, Shaping::Advanced, align);
        }
        b.shape_until_scroll(&mut self.fonts, false);

        // Byte offset of each source line in the full text.
        let mut line_start = vec![0usize];
        for (i, c) in text.char_indices() {
            if c == '\n' {
                line_start.push(i + 1);
            }
        }
        let mut glyphs = Vec::new();
        let mut lines: Vec<Line> = Vec::new();
        let mut width = 0f32;
        for run in b.layout_runs() {
            let base = line_start.get(run.line_i).copied().unwrap_or(0);
            let mut stops: Vec<(usize, f32)> = Vec::with_capacity(run.glyphs.len() + 1);
            let (mut start, mut end) = (usize::MAX, 0);
            for g in run.glyphs {
                glyphs.push(Glyph {
                    pos: vec2(
                        (g.x + g.font_size * g.x_offset) / ppp,
                        (run.line_y + g.y - g.font_size * g.y_offset) / ppp,
                    ),
                    advance: g.w / ppp,
                    font: g.font_id,
                    glyph: g.glyph_id,
                    weight: g.font_weight,
                    flags: g.cache_key_flags,
                });
                stops.push((base + g.start, g.x / ppp));
                start = start.min(base + g.start);
                end = end.max(base + g.end);
            }
            let last_x = run.glyphs.last().map_or(0.0, |g| (g.x + g.w) / ppp);
            if start == usize::MAX {
                start = base;
                end = base;
            }
            stops.push((end, last_x));
            width = width.max(last_x - run.glyphs.first().map_or(0.0, |g| g.x / ppp).min(0.0));
            lines.push(Line { top: run.line_top / ppp, height: run.line_height / ppp, start, end, stops });
        }
        if text.ends_with('\n') {
            let top = lines.last().map_or(0.0, |l| l.top + l.height);
            lines.push(Line {
                top,
                height: line_h / ppp,
                start: text.len(),
                end: text.len(),
                stops: vec![(text.len(), 0.0)],
            });
        }
        if lines.is_empty() {
            lines.push(Line { top: 0.0, height: line_h / ppp, start: 0, end: 0, stops: vec![(0, 0.0)] });
        }
        if let (Some(w), true) = (st.wrap, st.align != TextAlign::Left) {
            width = w;
        }
        let height = lines.last().map_or(line_h / ppp, |l| l.top + l.height);
        TextLayout { size: vec2(width, height), font_size: st.size, glyphs, lines }
    }

    /// Rasterize (or fetch) a glyph drawn at pixel position `pos`. Returns the
    /// entry plus the integer pixel origin.
    pub fn glyph(&mut self, g: &Glyph, px: f32, pos: Vec2) -> Option<(AtlasEntry, Vec2)> {
        let (key, x, y) = CacheKey::new(g.font, g.glyph, px, (pos.x, pos.y), g.weight, g.flags);
        let k = Key::Glyph(key);
        let origin = vec2(x as f32, y as f32);
        if let Some(e) = self.atlas.get(&k) {
            return e.map(|e| (e, origin));
        }
        // COLRv1 glyphs first: swash would draw them empty. (klistra fork)
        if let Some(img) = self.colr_image(&key) {
            let entry = self.insert(true, img.width, img.height, img.rgba, vec2(img.left as f32, -img.top as f32));
            self.atlas.insert(k, entry);
            return entry.map(|e| (e, origin));
        }
        let entry = self.swash.get_image_uncached(&mut self.fonts, key).and_then(|img| {
            let p = img.placement;
            if p.width == 0 || p.height == 0 {
                return None;
            }
            let color = matches!(img.content, SwashContent::Color);
            let data = match img.content {
                SwashContent::SubpixelMask => img.data.as_chunks::<4>().0.iter().map(|c| c[1]).collect(),
                _ => img.data,
            };
            self.insert(color, p.width, p.height, data, vec2(p.left as f32, -p.top as f32))
        });
        self.atlas.insert(k, entry);
        entry.map(|e| (e, origin))
    }

    /// The glyph drawn from the font's COLRv1 table, if it has one. (klistra fork)
    fn colr_image(&mut self, key: &CacheKey) -> Option<crate::colr::ColorImage> {
        let index = self.fonts.db().face(key.font_id)?.index;
        let font = self.fonts.get_font(key.font_id, key.font_weight)?;
        let has = *self.colr_fonts.entry(key.font_id).or_insert_with(|| crate::colr::has_colr_v1(font.data(), index));
        if !has {
            return None;
        }
        crate::colr::render(font.data(), index, key.glyph_id, f32::from_bits(key.font_size_bits))
    }

    /// Icon rasterized at `px` by `px` pixels.
    pub fn icon(&mut self, icon: Icon, px: u32) -> Option<AtlasEntry> {
        let k = Key::Icon(icon, px);
        if let Some(e) = self.atlas.get(&k) {
            return *e;
        }
        let (data, w, h) = icon.rasterize(px);
        let entry = self.insert(false, w, h, data, Vec2::ZERO);
        self.atlas.insert(k, entry);
        entry
    }

    fn insert(&mut self, color: bool, w: u32, h: u32, data: Vec<u8>, offset: Vec2) -> Option<AtlasEntry> {
        let (shelf, size) = if color {
            (&mut self.sprite_shelf, SPRITE_ATLAS_SIZE as f32)
        } else {
            (&mut self.shelf, ATLAS_SIZE as f32)
        };
        let Some((x, y)) = shelf.alloc(w, h) else {
            self.full = true;
            return None;
        };
        self.uploads.push(AtlasUpload { color, x, y, w, h, data });
        Some(AtlasEntry {
            uv: [x as f32 / size, y as f32 / size, (x + w) as f32 / size, (y + h) as f32 / size],
            offset,
            size: vec2(w as f32, h as f32),
            color,
        })
    }

    /// The atlas overflowed during this frame; it is rebuilt on the next one.
    pub fn needs_rebuild(&self) -> bool {
        self.full
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_and_hit_agree() {
        let mut t = TextEngine::new();
        let l = t.layout("Hello glass", &TextStyle::new(16.0));
        for i in 0..=11 {
            let (x, top, h) = l.caret(i);
            assert_eq!(l.hit(vec2(x, top + h * 0.5)), i);
        }
    }

    #[test]
    fn multi_line_offsets() {
        let mut t = TextEngine::new();
        let l = t.layout("ab\ncd", &TextStyle::new(16.0));
        assert_eq!(l.lines.len(), 2);
        assert_eq!(l.caret(3).1, l.lines[1].top);
        assert_eq!(l.hit(vec2(0.0, l.lines[1].top + 1.0)), 3);
    }

    #[test]
    fn layout_is_cached() {
        let mut t = TextEngine::new();
        let a = t.layout("same", &TextStyle::new(14.0));
        let b = t.layout("same", &TextStyle::new(14.0));
        assert!(Rc::ptr_eq(&a, &b));
    }
}

/// Characters drawn from the emoji font. (klistra fork)
fn is_emoji(c: char) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x2300..=0x23FF | 0x3030 | 0x303D | 0x3297 | 0x3299)
}

/// Splits text into runs of emoji and other text. Joiners, variation
/// selectors and keycap marks stay with the emoji before them. (klistra fork)
fn emoji_runs(text: &str) -> Vec<(&str, bool)> {
    let mut out: Vec<(&str, bool)> = Vec::new();
    let mut start = 0;
    let mut cur: Option<bool> = None;
    for (i, c) in text.char_indices() {
        let glue = matches!(c as u32, 0x200D | 0xFE0E | 0xFE0F | 0x20E3) || (0xE0020..=0xE007F).contains(&(c as u32));
        let e = if glue { cur.unwrap_or(false) } else { is_emoji(c) };
        if cur.is_some_and(|k| k != e) {
            out.push((&text[start..i], cur.unwrap()));
            start = i;
        }
        cur = Some(e);
    }
    if let Some(k) = cur {
        out.push((&text[start..], k));
    }
    out
}

#[cfg(test)]
mod emoji_tests {
    #[test]
    fn runs() {
        assert_eq!(super::emoji_runs("Hej 😊 du 👋🏽!"), vec![("Hej ", false), ("😊", true), (" du ", false), ("👋🏽", true), ("!", false)]);
        assert_eq!(super::emoji_runs("❤️"), vec![("❤️", true)]);
    }
}
