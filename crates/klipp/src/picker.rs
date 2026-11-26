//! The Shift+Enter list: paste the selected clip in another form. For text:
//! formats and user rules; for an image: the image itself or the text in it.
//!
//! Favorites come first in the user's order, then the visible formats, then
//! user rules. Each row previews its result. Number keys pick the first
//! nine. The star pins a format to the top, the eye hides it.

use klipp_core::config::Config;
use klipp_core::formats::BUILTINS;
use klipp_core::rules::{self, RuleError};
use rust_glass::prelude::*;

use crate::plugins::Nav;
use crate::style;

/// What choosing a row pastes.
#[derive(Clone)]
enum Out {
    Text(String),
    /// The clip as it is (an image).
    Clip(u64),
    /// The text in an image, read now if it was not yet.
    Ocr(u64),
}

struct Fmt {
    id: String,
    name: String,
    /// A small picture of what the format does.
    icon: &'static str,
    /// Preview shown on the row, or why the format does not apply.
    result: Result<String, String>,
    out: Option<Out>,
    default_visible: bool,
}

pub struct Picker {
    pub text: String,
    pub clip: Option<u64>,
    title: &'static str,
    items: Vec<Fmt>,
    sel: usize,
    show_hidden: bool,
    pub open: bool,
}

pub enum Picked {
    Paste(String),
    PasteClip(u64),
    PasteOcr(u64),
}

/// Icon for a format, by id.
pub fn icon(id: &str) -> &'static str {
    match id {
        "plain" => "📄",
        "upper" => "🔠",
        "lower" => "🔡",
        "pascal" => "🐫",
        "camel" => "🐪",
        "snake" => "🐍",
        "kebab" => "🍢",
        "constant" => "📢",
        "title" => "🏷️",
        "sentence" => "✍️",
        "trim" => "✂️",
        "one_line" => "➖",
        "url_encode" => "🔗",
        "url_decode" => "🔓",
        "base64_encode" => "📦",
        "base64_decode" => "📭",
        "json_pretty" => "🧾",
        "json_compact" => "🗜️",
        "quote" => "💬",
        "code_block" => "💻",
        _ => "⚙️",
    }
}

impl Picker {
    pub fn new(text: String, clip: Option<u64>, cfg: &Config) -> Picker {
        let text_fmt = |id: String, name: String, icon: &'static str, result: Result<String, String>, default_visible: bool| {
            let out = result.as_ref().ok().map(|t| Out::Text(t.clone()));
            Fmt { id, name, icon, result, out, default_visible }
        };
        let mut items: Vec<Fmt> = BUILTINS
            .iter()
            .map(|b| text_fmt(b.id.into(), b.name.into(), icon(b.id), (b.apply)(&text).ok_or_else(|| "does not apply".to_string()), b.default_visible))
            .collect();
        for r in cfg.rules.iter().filter(|r| r.enabled) {
            let result = rules::apply(r, &text, rules::DEFAULT_TIMEOUT).map_err(|e| match e {
                RuleError::NoMatch => "no match".to_string(),
                e => e.to_string(),
            });
            items.push(text_fmt(r.id(), r.name.clone(), "⚙️", result, true));
        }
        Picker { text, clip, title: "Paste as", items, sel: 0, show_hidden: false, open: true }
    }

    /// The list for an image: the image itself, or the text in it (read
    /// now if it was not yet). More choices can join later.
    pub fn for_image(clip: &klipp_core::Clip) -> Picker {
        let size = match &clip.data {
            klipp_core::ClipData::Image { width, height, bytes, .. } => format!("{width} × {height}, {}", style::bytes(*bytes)),
            _ => String::new(),
        };
        let ocr = clip.ocr.clone().filter(|o| !o.trim().is_empty());
        let items = vec![
            Fmt { id: "img:image".into(), name: "Image".into(), icon: "🖼️", result: Ok(size.clone()), out: Some(Out::Clip(clip.id)), default_visible: true },
            Fmt {
                id: "img:ocr".into(),
                name: "Text in image (OCR)".into(),
                icon: "🔍",
                result: Ok(ocr.clone().unwrap_or_else(|| "reads the text now".into())),
                out: Some(match ocr {
                    Some(t) => Out::Text(t),
                    None => Out::Ocr(clip.id),
                }),
                default_visible: true,
            },
        ];
        Picker { text: format!("Image  {size}"), clip: Some(clip.id), title: "Paste image as", items, sel: 0, show_hidden: false, open: true }
    }

    /// Indexes into `items` in display order.
    fn order(&self, cfg: &Config) -> Vec<usize> {
        let f = &cfg.formats;
        let mut out: Vec<usize> = f.favorites.iter().filter_map(|id| self.items.iter().position(|i| &i.id == id)).collect();
        // The rest in the order set in the settings.
        let ids = f.ordered(self.items.iter().map(|i| i.id.as_str()));
        for id in ids {
            let Some(i) = self.items.iter().position(|x| x.id == id) else { continue };
            let it = &self.items[i];
            if out.contains(&i) {
                continue;
            }
            if self.show_hidden || f.is_visible(&it.id, it.default_visible) {
                out.push(i);
            }
        }
        out
    }

    pub fn show(&mut self, ctx: &mut Context, nav: Nav, cfg: &mut Config, dirty: &mut bool) -> Option<Picked> {
        let order = self.order(cfg);
        let n = order.len();
        crate::plugins::move_selection(&mut self.sel, n, &nav, 8, 1);
        let mut pick = (nav.enter || nav.formats).then_some(self.sel).filter(|_| n > 0);
        // As large as the window allows, so every format shows without scrolling.
        let width = ctx.screen.width() - 24.0;
        let mut open = self.open;
        let preview_text = style::clamp_text(&self.text, 1, 60);
        modal(ctx, Id::new("formats"), &mut open, width, |ui| {
            ui.subheading(self.title);
            ui.caption(&preview_text);
            ui.space(4.0);
            let h = 36.0;
            ui.spacing = 4.0;
            let list_h = (n as f32 * (h + ui.spacing)).min(ui.ctx.screen.height() - 160.0).max(h);
            ScrollArea::new().id("formats").height(list_h).show_rows(ui, h, n, |ui, range| {
                for pos in range {
                    let it = &self.items[order[pos]];
                    let w = ui.available_width();
                    let r = ui.alloc(vec2(w, h));
                    let resp = ui.interact(ui.make_id(("fmt", &it.id)), r, Sense::Click);
                    style::row_fill(ui, r, pos == self.sel, resp.hovered);
                    if resp.hovered && ui.ctx.input.delta != Vec2::ZERO {
                        self.sel = pos;
                    }
                    let mut x = r.min.x + 12.0;
                    let ic = ui.layout_text(it.icon, &TextStyle::new(17.0).emoji());
                    ui.painter().text(vec2(x, r.center().y - ic.size.y * 0.5), &ic, Color::WHITE);
                    x += 28.0;
                    let fav = cfg.formats.is_favorite(&it.id);
                    let visible = cfg.formats.is_visible(&it.id, it.default_visible);
                    let star_r = Rect::from_center_size(vec2(r.max.x - 46.0, r.center().y), vec2(24.0, 24.0));
                    let eye_r = Rect::from_center_size(vec2(r.max.x - 18.0, r.center().y), vec2(24.0, 24.0));
                    let star = ui.interact(ui.make_id(("fmt-star", &it.id)), star_r, Sense::Click);
                    let eye = ui.interact(ui.make_id(("fmt-eye", &it.id)), eye_r, Sense::Click);
                    if star.clicked {
                        cfg.formats.toggle_favorite(&it.id);
                        *dirty = true;
                    } else if eye.clicked {
                        cfg.formats.set_visible(&it.id, !visible);
                        *dirty = true;
                    } else if resp.clicked {
                        pick = Some(pos);
                    }
                    let body = ui.ctx.theme.body;
                    let name = ui.layout_text(&it.name, &TextStyle::new(body).weight(Weight::Medium));
                    let chars = ((r.max.x - 64.0 - x - name.size.x - 12.0) / (body * 0.55)).max(4.0) as usize;
                    let (prev, ok) = match &it.result {
                        Ok(s) => (style::clamp_text(s, 1, chars), true),
                        Err(e) => (e.clone(), false),
                    };
                    let prev = ui.layout_text(&prev, &TextStyle::new(ui.ctx.theme.caption).mono());
                    let fg = if ok { ui.surface.text() } else { ui.surface.tertiary() };
                    let (sec, ter, acc) = (ui.surface.secondary(), ui.surface.tertiary(), ui.ctx.theme.accent);
                    let mut p = ui.painter();
                    p.text(vec2(x, r.center().y - name.size.y * 0.5), &name, fg);
                    p.text(vec2(x + name.size.x + 12.0, r.center().y - prev.size.y * 0.5), &prev, if ok { sec } else { ter });
                    p.icon(star_r.center(), 14.0, Icon::Star, if fav { acc } else { ter.fade(if star.hovered { 1.0 } else { 0.6 }) });
                    p.icon(eye_r.center(), 14.0, Icon::Eye, if visible { ter } else { Color::RED.alpha(0.7) });
                }
            });
            ui.space(4.0);
            ui.horizontal(|ui| {
                ui.toggle(&mut self.show_hidden, "Show hidden");
            });
            ui.caption("Enter pastes · ★ pin to top · eye hides · order in Settings → Clipboard · Esc closes");
        });
        self.open = open;
        if let Some(pos) = pick
            && let Some(&i) = order.get(pos)
            && let Some(out) = self.items[i].out.clone()
        {
            self.open = false;
            return Some(match out {
                Out::Text(s) => Picked::Paste(s),
                Out::Clip(id) => Picked::PasteClip(id),
                Out::Ocr(id) => Picked::PasteOcr(id),
            });
        }
        None
    }
}
