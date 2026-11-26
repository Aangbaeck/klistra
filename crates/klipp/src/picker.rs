//! The Shift+Enter list: paste the selected clip in another form. For text:
//! formats and user rules; for an image: the image itself or the text in it.
//!
//! The list is ordered by dragging its rows; the order is saved in the
//! settings. The eye hides a format; hidden ones are listed apart at the
//! bottom when "Show hidden" is on, which is offered only when something is
//! hidden.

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
    /// One line on what the format does, empty when the name says it.
    about: String,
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
        "img:image" => "🖼️",
        "img:ocr" => "🔍",
        _ => "⚙️",
    }
}

/// What a format does, for the ones whose name does not say it.
pub fn about(id: &str) -> &'static str {
    match id {
        "plain" => "Without fonts, colors or links",
        "pascal" => "Words joined, each starting with a capital",
        "camel" => "Words joined, the first in lowercase",
        "snake" => "Words joined with _ in lowercase",
        "kebab" => "Words joined with - in lowercase",
        "constant" => "Words joined with _ in capitals",
        "title" => "Every word starts with a capital",
        "sentence" => "Each sentence starts with a capital",
        "trim" => "Spaces removed at the start and end of lines",
        "one_line" => "Line breaks and extra spaces become single spaces",
        "url_encode" => "Safe in a web address: spaces become %20",
        "url_decode" => "Turns %20 and the like back into characters",
        "base64_encode" => "Encoded as Base64",
        "base64_decode" => "Base64 decoded back to text",
        "json_pretty" => "JSON with indentation and line breaks",
        "json_compact" => "JSON on one line",
        "quote" => "Each line starts with > (a Markdown quote)",
        "code_block" => "Wrapped in ``` (a Markdown code block)",
        "img:image" => "The picture itself",
        "img:ocr" => "The text recognized in the picture",
        _ => "",
    }
}

impl Picker {
    pub fn new(text: String, clip: Option<u64>, cfg: &Config) -> Picker {
        let text_fmt = |id: String, name: String, icon: &'static str, about: String, result: Result<String, String>, default_visible: bool| {
            let out = result.as_ref().ok().map(|t| Out::Text(t.clone()));
            Fmt { id, name, icon, about, result, out, default_visible }
        };
        let mut items: Vec<Fmt> = BUILTINS
            .iter()
            .map(|b| text_fmt(b.id.into(), b.name.into(), icon(b.id), about(b.id).into(), (b.apply)(&text).ok_or_else(|| "does not apply".to_string()), b.default_visible))
            .collect();
        for r in cfg.rules.iter().filter(|r| r.enabled) {
            let result = rules::apply(r, &text, rules::DEFAULT_TIMEOUT).map_err(|e| match e {
                RuleError::NoMatch => "no match".to_string(),
                e => e.to_string(),
            });
            let about = format!("Your rule: {} → {}", r.pattern, if r.replacement.is_empty() { "(removed)" } else { &r.replacement });
            items.push(text_fmt(r.id(), r.name.clone(), "⚙️", about, result, true));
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
            Fmt { id: "img:image".into(), name: "Image".into(), icon: icon("img:image"), about: about("img:image").into(), result: Ok(size.clone()), out: Some(Out::Clip(clip.id)), default_visible: true },
            Fmt {
                id: "img:ocr".into(),
                name: "Text in image (OCR)".into(),
                icon: icon("img:ocr"),
                about: about("img:ocr").into(),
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

    /// Visible formats in the saved order, and hidden ones apart (indexes into `items`).
    fn split(&self, cfg: &Config) -> (Vec<usize>, Vec<usize>) {
        let f = &cfg.formats;
        let (mut shown, mut hidden) = (Vec::new(), Vec::new());
        for id in f.ordered(self.items.iter().map(|i| i.id.as_str())) {
            let Some(i) = self.items.iter().position(|x| x.id == id) else { continue };
            let it = &self.items[i];
            if f.is_visible(&it.id, it.default_visible) {
                shown.push(i);
            } else {
                hidden.push(i);
            }
        }
        (shown, hidden)
    }

    pub fn show(&mut self, ctx: &mut Context, nav: Nav, cfg: &mut Config, dirty: &mut bool) -> Option<Picked> {
        let (shown, hidden) = self.split(cfg);
        if hidden.is_empty() {
            self.show_hidden = false;
        }
        // Keyboard order: the visible list, then the hidden ones when shown.
        let mut order = shown.clone();
        if self.show_hidden {
            order.extend(&hidden);
        }
        let n = order.len();
        crate::plugins::move_selection(&mut self.sel, n, &nav, 8, 1);
        let mut pick = (nav.enter || nav.formats).then_some(self.sel).filter(|_| n > 0);
        let width = ctx.screen.width() - 24.0;
        let mut open = self.open;
        let preview_text = style::clamp_text(&self.text, 1, 60);
        let mut reordered: Option<Vec<String>> = None;
        let mut toggled: Option<(String, bool)> = None;
        let mut hover_sel: Option<usize> = None;
        let items = &self.items;
        let sel = self.sel;
        let show_hidden = &mut self.show_hidden;
        let title = self.title;
        modal(ctx, Id::new("formats"), &mut open, width, |ui| {
            ui.subheading(title);
            ui.caption(&preview_text);
            ui.space(4.0);
            ui.spacing = 4.0;
            let list_h = ui.ctx.screen.height() - 170.0;
            ScrollArea::new().id("formats").height(list_h).show(ui, |ui| {
                // The visible formats; drag a row to move it.
                let mut ids: Vec<String> = shown.iter().map(|&i| items[i].id.clone()).collect();
                let before = ids.clone();
                let moved = ui.reorder("formats-order", &mut ids, |ui, id| {
                    let Some(it) = items.iter().find(|x| &x.id == id) else { return };
                    let pos = before.iter().position(|b| b == id).unwrap_or(0);
                    let ev = row(ui, it, pos == sel, true);
                    if ev.clicked {
                        pick = Some(pos);
                    }
                    if ev.hover_moved {
                        hover_sel = Some(pos);
                    }
                    if let Some(v) = ev.toggle_visible {
                        toggled = Some((it.id.clone(), v));
                    }
                });
                if moved {
                    reordered = Some(ids);
                }
                // Hidden formats, apart at the bottom.
                if *show_hidden && !hidden.is_empty() {
                    ui.space(8.0);
                    ui.caption("HIDDEN");
                    for (k, &i) in hidden.iter().enumerate() {
                        let pos = shown.len() + k;
                        let it = &items[i];
                        ui.scope_id(Id::new(("hidden-fmt", &it.id)), |ui| {
                            let ev = row(ui, it, pos == sel, false);
                            if ev.clicked {
                                pick = Some(pos);
                            }
                            if ev.hover_moved {
                                hover_sel = Some(pos);
                            }
                            if let Some(v) = ev.toggle_visible {
                                toggled = Some((it.id.clone(), v));
                            }
                        });
                    }
                }
            });
            ui.space(4.0);
            if !hidden.is_empty() {
                ui.horizontal(|ui| {
                    ui.toggle(show_hidden, &format!("Show hidden ({})", hidden.len()));
                });
            }
            ui.caption("Enter pastes · drag a row to move it · the eye hides it · Esc closes");
        });
        if let Some(h) = hover_sel {
            self.sel = h;
        }
        if let Some((id, v)) = toggled {
            cfg.formats.set_visible(&id, v);
            *dirty = true;
        }
        if let Some(ids) = reordered {
            // Save the full order: visible as dragged, then the hidden ones,
            // then ids of formats not in this list (such as disabled rules).
            let mut new_order: Vec<String> = ids;
            new_order.extend(hidden.iter().map(|&i| self.items[i].id.clone()));
            let rest: Vec<String> = cfg.formats.order.iter().filter(|o| !new_order.contains(o)).cloned().collect();
            new_order.extend(rest);
            cfg.formats.order = new_order;
            *dirty = true;
        }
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

struct RowEvents {
    clicked: bool,
    toggle_visible: Option<bool>,
    hover_moved: bool,
}

/// One format: icon, name with its explanation below, the preview, and the
/// eye that hides or shows it.
fn row(ui: &mut Ui, it: &Fmt, selected: bool, visible: bool) -> RowEvents {
    let h = if it.about.is_empty() { 40.0 } else { 50.0 };
    let w = ui.available_width();
    let r = ui.alloc(vec2(w, h));
    let resp = ui.interact(ui.make_id(("fmt", &it.id)), r, Sense::Click);
    style::row_fill(ui, r, selected, resp.hovered);
    let eye_r = Rect::from_center_size(vec2(r.max.x - 22.0, r.center().y), vec2(26.0, 26.0));
    let eye = ui.interact(ui.make_id(("fmt-eye", &it.id)), eye_r, Sense::Click);
    let mut ev = RowEvents { clicked: resp.clicked && !eye.clicked, toggle_visible: None, hover_moved: resp.hovered && ui.ctx.input.delta != Vec2::ZERO };
    if eye.clicked {
        ev.toggle_visible = Some(!visible);
    }
    if eye.hovered {
        tooltip(ui.ctx, eye.id, eye_r, if visible { "Hide this format" } else { "Show this format again" });
    }
    let mut x = r.min.x + 12.0;
    let ic = ui.layout_text(it.icon, &TextStyle::new(17.0).emoji());
    ui.painter().text(vec2(x, r.center().y - ic.size.y * 0.5), &ic, Color::WHITE);
    x += 30.0;
    let body = ui.ctx.theme.body;
    let ok = it.result.is_ok();
    let name = ui.layout_text(&it.name, &TextStyle::new(body).weight(Weight::Medium));
    let about = (!it.about.is_empty()).then(|| ui.layout_text(&it.about, &TextStyle::new(ui.ctx.theme.caption)));
    // The preview takes what is left on the right.
    let name_w = name.size.x.max(about.as_ref().map_or(0.0, |a| a.size.x)).min(w * 0.55);
    let prev_x = x + name_w + 16.0;
    let chars = ((eye_r.min.x - 8.0 - prev_x) / (ui.ctx.theme.caption * 0.6)).max(0.0) as usize;
    let prev = match &it.result {
        Ok(s) if chars > 3 => style::clamp_text(s, 1, chars),
        Ok(_) => String::new(),
        Err(e) => e.clone(),
    };
    let prev = ui.layout_text(&prev, &TextStyle::new(ui.ctx.theme.caption).mono());
    let fg = if ok { ui.surface.text() } else { ui.surface.tertiary() };
    let (sec, ter) = (ui.surface.secondary(), ui.surface.tertiary());
    let block = name.size.y + about.as_ref().map_or(0.0, |a| a.size.y + 1.0);
    let y0 = r.center().y - block * 0.5;
    let mut p = ui.painter();
    p.text(vec2(x, y0), &name, fg);
    if let Some(a) = &about {
        p.text(vec2(x, y0 + name.size.y + 1.0), a, ter);
    }
    if prev_x < eye_r.min.x - 40.0 {
        p.text(vec2(prev_x, r.center().y - prev.size.y * 0.5), &prev, if ok { sec } else { ter });
    }
    p.icon(eye_r.center(), 14.0, Icon::Eye, if visible { ter } else { Color::RED.alpha(0.75) });
    ev
}
