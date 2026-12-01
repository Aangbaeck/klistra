//! The Shift+Enter list: paste the selected clip in another form. For text:
//! formats and user rules; for an image: the image itself or the text in it.
//!
//! The list is ordered by dragging its rows; the order is saved in the
//! settings. The eye hides a format; hidden ones are listed apart at the
//! bottom when "Show hidden" is on, which is offered only when something is
//! hidden.

use klistra_core::config::Config;
use klistra_core::formats::BUILTINS;
use klistra_core::rules::{self, RuleError};
use rust_glass::prelude::*;

use crate::i18n::{tr, trf};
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
    /// The first frame of a GIF clip, as a still picture.
    Still(u64, std::path::PathBuf),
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
    /// For an image: its file, drawn in the preview.
    image: Option<(std::path::PathBuf, u32, u32)>,
    /// Text being read from the image in the background.
    reading: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    /// Several clips at once: each format applies to each, joined by the
    /// separator the list was built with.
    many: Option<(Vec<String>, String)>,
    /// The separator as typed in the Custom field.
    custom_sep: Option<String>,
    /// A secret is among the texts: the header and the preview stay masked.
    secret: bool,
}

pub enum Picked {
    Paste(String),
    PasteClip(u64),
    PasteOcr(u64),
    /// A GIF clip's first frame: the clip id and its file.
    PasteStill(u64, std::path::PathBuf),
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
        "img:still" => "📷",
        "img:ocr" => "🔍",
        _ => "⚙️",
    }
}

/// What a format does, for the ones whose name does not say it, in the
/// current language.
pub fn about(id: &str) -> &'static str {
    tr(match id {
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
        "img:still" => "The GIF's first frame, as a picture that does not move",
        "img:ocr" => "The text recognized in the picture",
        _ => "",
    })
}

/// The formats and rules for texts; with several, each applies to each and
/// the results are joined by `sep`. A format that fails on one fails.
fn text_items(texts: &[String], sep: &str, cfg: &Config) -> Vec<Fmt> {
    let text_fmt = |id: String, name: String, icon: &'static str, about: String, result: Result<String, String>, default_visible: bool| {
        let out = result.as_ref().ok().map(|t| Out::Text(t.clone()));
        Fmt { id, name, icon, about, result, out, default_visible }
    };
    let many = texts.len() > 1;
    let each = |f: &dyn Fn(&str) -> Result<String, String>| -> Result<String, String> {
        let mut parts = Vec::with_capacity(texts.len());
        for (k, t) in texts.iter().enumerate() {
            match f(t) {
                Ok(r) => parts.push(r),
                Err(e) if many => return Err(trf("{error} for clip {n}", &[("n", &(k + 1).to_string()), ("error", &e)])),
                Err(e) => return Err(e),
            }
        }
        Ok(parts.join(sep))
    };
    let mut items: Vec<Fmt> = BUILTINS
        .iter()
        .map(|b| {
            let r = each(&|t| (b.apply)(t).ok_or_else(|| tr("does not apply").to_string()));
            text_fmt(b.id.into(), tr(b.name).into(), icon(b.id), about(b.id).into(), r, b.default_visible)
        })
        .collect();
    for r in cfg.rules.iter().filter(|r| r.enabled) {
        let result = each(&|t| {
            rules::apply(r, t, rules::DEFAULT_TIMEOUT).map_err(|e| match e {
                RuleError::NoMatch => tr("no match").to_string(),
                e => e.to_string(),
            })
        });
        let about = trf("Your rule: {pattern} → {replacement}", &[("pattern", &r.pattern), ("replacement", if r.replacement.is_empty() { tr("(removed)") } else { &r.replacement })]);
        items.push(text_fmt(r.id(), r.name.clone(), "⚙️", about, result, true));
    }
    items
}

/// The first characters of a secret, the rest as dots.
fn mask(t: &str) -> String {
    let shown: String = t.trim().chars().take(4).collect();
    format!("{shown}••••••••")
}

impl Picker {
    pub fn new(text: String, clip: Option<u64>, cfg: &Config) -> Picker {
        let items = text_items(std::slice::from_ref(&text), "", cfg);
        Picker { text, clip, title: tr("Paste as"), items, sel: 0, show_hidden: false, open: true, image: None, reading: None, many: None, custom_sep: None, secret: false }
    }

    /// Masks the texts in the list while it is open.
    pub fn secret(mut self, on: bool) -> Picker {
        self.secret = on;
        if on {
            self.text = match &self.many {
                Some((t, _)) => trf("{n} clips, one of them a secret", &[("n", &t.len().to_string())]),
                None => mask(&self.text),
            };
        }
        self
    }

    /// The list for several texts, pasted together.
    pub fn new_many(texts: Vec<String>, cfg: &Config) -> Picker {
        let sep = klistra_core::config::unescape_separator(&cfg.formats.separator);
        let items = text_items(&texts, &sep, cfg);
        let first = texts.first().map(|t| style::clamp_text(t, 1, 40)).unwrap_or_default();
        let text = trf("{n} clips  ·  {text}", &[("n", &texts.len().to_string()), ("text", &first)]);
        Picker { text, clip: None, title: tr("Paste clips as"), items, sel: 0, show_hidden: false, open: true, image: None, reading: None, many: Some((texts, sep)), custom_sep: None, secret: false }
    }

    /// The list for an image: the image itself, or the text in it (read
    /// now if it was not yet). More choices can join later.
    pub fn for_image(clip: &klistra_core::Clip, data_dir: &std::path::Path, waker: Option<rust_glass::app::Waker>) -> Picker {
        let size = match &clip.data {
            klistra_core::ClipData::Image { width, height, bytes, .. } => format!("{width} × {height}, {}", style::bytes(*bytes)),
            _ => String::new(),
        };
        let ocr = clip.ocr.clone().filter(|o| !o.trim().is_empty());
        let image = match &clip.data {
            klistra_core::ClipData::Image { file, width, height, .. } => Some((data_dir.join("images").join(file), *width, *height)),
            _ => None,
        };
        // Not read yet: ask the daemon to read it now, while the list is open.
        let reading = ocr.is_none().then(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            let id = clip.id;
            std::thread::spawn(move || {
                let r = match klistra_core::ipc::send_with_timeout(&klistra_core::ipc::Request::ReadText { id }, std::time::Duration::from_secs(40)) {
                    Ok(klistra_core::ipc::Reply::Text { text }) => Ok(text),
                    Ok(klistra_core::ipc::Reply::Error { message }) => Err(message),
                    Ok(_) => Err(tr("unexpected answer").into()),
                    Err(e) => Err(e.to_string()),
                };
                let _ = tx.send(r);
                if let Some(w) = waker {
                    w.wake();
                }
            });
            rx
        });
        let gif = image.as_ref().is_some_and(|(p, ..)| p.extension().is_some_and(|e| e == "gif"));
        let mut items = vec![
            Fmt { id: "img:image".into(), name: if gif { "GIF".into() } else { tr("Image").into() }, icon: icon("img:image"), about: about("img:image").into(), result: Ok(size.clone()), out: Some(Out::Clip(clip.id)), default_visible: true },
            Fmt {
                id: "img:ocr".into(),
                name: tr("Text in image (OCR)").into(),
                icon: icon("img:ocr"),
                about: about("img:ocr").into(),
                result: Ok(ocr.clone().unwrap_or_else(|| tr("Reading the text…").into())),
                out: Some(match ocr {
                    Some(t) => Out::Text(t),
                    None => Out::Ocr(clip.id),
                }),
                default_visible: true,
            },
        ];
        if gif && let Some((path, ..)) = &image {
            items.insert(1, Fmt { id: "img:still".into(), name: tr("Still image").into(), icon: icon("img:still"), about: about("img:still").into(), result: Ok(tr("First frame, as PNG").into()), out: Some(Out::Still(clip.id, path.clone())), default_visible: true });
        }
        Picker { text: format!("{}  {size}", if gif { "GIF" } else { tr("Image") }), clip: Some(clip.id), title: if gif { tr("Paste GIF as") } else { tr("Paste image as") }, items, sel: 0, show_hidden: false, open: true, image, reading, many: None, custom_sep: None, secret: false }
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

    pub fn show(&mut self, ctx: &mut Context, nav: Nav, cfg: &mut Config, dirty: &mut bool, images: &mut crate::thumbs::Images) -> Option<Picked> {
        // Text read from the image arrived.
        if let Some(rx) = &self.reading
            && let Ok(r) = rx.try_recv()
        {
            self.reading = None;
            if let Some(it) = self.items.iter_mut().find(|i| i.id == "img:ocr") {
                match r {
                    Ok(t) if !t.trim().is_empty() => {
                        it.out = Some(Out::Text(t.clone()));
                        it.result = Ok(t);
                    }
                    Ok(_) => {
                        it.out = None;
                        it.result = Err(tr("no text found in the image").into());
                    }
                    Err(e) => {
                        it.out = None;
                        it.result = Err(e);
                    }
                }
            }
        }
        // The separator changed: join again.
        if let Some((texts, built)) = &mut self.many {
            let sep = klistra_core::config::unescape_separator(&cfg.formats.separator);
            if sep != *built {
                self.items = text_items(texts, &sep, cfg);
                *built = sep;
            }
        }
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
        // A list fading out after Esc picks nothing, by key or by click.
        let was_open = self.open;
        // Ctrl+Enter copies the pick without pasting (the app reads it from nav).
        let mut pick = (nav.enter || nav.formats || nav.copy_only).then_some(self.sel).filter(|_| n > 0 && was_open);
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
        let many = self.many.is_some();
        let secret = self.secret;
        let custom_sep = &mut self.custom_sep;
        let mut sep_changed = false;
        modal(ctx, Id::new("formats"), &mut open, width, |ui| {
            ui.subheading(title);
            ui.caption(&preview_text);
            ui.space(4.0);
            if many {
                sep_changed = separator_row(ui, &mut cfg.formats.separator, custom_sep);
                ui.space(4.0);
            }
            ui.spacing = 4.0;
            let list_h = ui.ctx.screen.height() - if many { 208.0 } else { 170.0 };
            let total = ui.available_width();
            let list_w = (total * 0.55).max(220.0).min(total - 140.0);
            let preview_w = total - list_w - 12.0;
            // The full result of the selected format, beside the list.
            let selected_text: String = order
                .get(sel)
                .map(|&i| match &items[i].result {
                    Ok(t) if secret => mask(t),
                    Ok(t) => t.chars().take(20_000).collect(),
                    Err(e) => format!("({e})"),
                })
                .unwrap_or_default();
            ui.horizontal(|ui| {
            ui.vertical(list_w, |ui| {
            ScrollArea::new().id("formats").gutter(12.0).height(list_h).show(ui, |ui| {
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
                    ui.caption(tr("HIDDEN"));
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
            });
            let still = order.get(sel).is_some_and(|&i| items[i].id == "img:still");
            let show_image = still || order.get(sel).is_some_and(|&i| items[i].id == "img:image");
            let picture = if show_image {
                self.image.as_ref().and_then(|(path, w, h)| {
                    let px = (ui.ctx.screen.width().max(ui.ctx.screen.height()) * ui.ctx.ppp) as u32;
                    let p = path.clone();
                    let gif = !still && path.extension().is_some_and(|e| e == "gif");
                    let time = ui.ctx.time;
                    let got = images.get(&format!("full:{}:{gif}", path.display()), move || crate::thumbs::Source::File(p), px, gif).map(|i| (i.frame(time), i.animated()));
                    if got.is_some_and(|g| g.1) {
                        ui.ctx.request_repaint_at(time + 1.0 / 30.0);
                    }
                    got.map(|g| (g.0, *w, *h, gif))
                })
            } else {
                None
            };
            ui.vertical(preview_w, |ui| {
                let r = Rect::from_min_size(ui.next_pos(), vec2(preview_w, list_h));
                if let Some((img, w, h, gif)) = picture {
                    let dark = ui.ctx.theme.dark;
                    ui.painter().fill(r, Corner::Radius(14.0), if dark { Color::black(0.28) } else { Color::white(0.7) });
                    let area = r.shrink(12.0);
                    let s = (area.width() / w.max(1) as f32).min(area.height() / h.max(1) as f32).min(2.0);
                    let pr = Rect::from_center_size(area.center(), vec2(w as f32 * s, h as f32 * s));
                    // Scroll over the picture to zoom; a GIF plays instead.
                    let wheel = if !gif && ui.ctx.input.pointer.is_some_and(|p| pr.contains(p)) { ui.ctx.input.scroll.y } else { 0.0 };
                    let uv = if gif { Rect::from_min_size(Vec2::ZERO, vec2(1.0, 1.0)) } else { style::zoom_uv(ui.ctx, Id::new(("picker-zoom", img)), pr, wheel) };
                    ui.painter().image(pr, Corner::Radius(8.0), img, uv, Color::WHITE);
                    let hint = ui.layout_text(if gif { tr("GIF, plays as pasted") } else { tr("Scroll to zoom") }, &TextStyle::new(ui.ctx.theme.caption));
                    let t = ui.surface.tertiary();
                    ui.painter().text(vec2(r.center().x - hint.size.x * 0.5, r.max.y - 10.0 - hint.size.y), &hint, t);
                    ui.alloc(vec2(preview_w, list_h));
                    return;
                }
                let dark = ui.ctx.theme.dark;
                ui.painter().fill(r, Corner::Radius(14.0), if dark { Color::black(0.28) } else { Color::white(0.7) });
                ui.in_rect("fmt-preview-box", r.shrink(12.0), |ui| {
                    ui.caption(tr("PREVIEW"));
                    ScrollArea::new().id("fmt-preview").gutter(12.0).height(list_h - 44.0).show(ui, |ui| {
                        let w = ui.available_width();
                        let c = ui.surface.text();
                        ui.text_with(&selected_text, TextStyle::new(ui.ctx.theme.caption + 1.0).mono().wrap(w), c);
                    });
                });
                ui.alloc(vec2(preview_w, list_h));
            });
            });
            ui.space(4.0);
            if !hidden.is_empty() {
                ui.horizontal(|ui| {
                    ui.toggle(show_hidden, &trf("Show hidden ({n})", &[("n", &hidden.len().to_string())]));
                });
            }
            ui.caption(tr("Enter pastes · drag a row to move it · the eye hides it · ⓘ explains · Esc closes"));
        });
        if let Some(h) = hover_sel {
            self.sel = h;
        }
        if sep_changed {
            *dirty = true;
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
        if let Some(pos) = pick.filter(|_| was_open)
            && let Some(&i) = order.get(pos)
            && let Some(out) = self.items[i].out.clone()
        {
            self.open = false;
            return Some(match out {
                Out::Text(s) => Picked::Paste(s),
                Out::Clip(id) => Picked::PasteClip(id),
                Out::Ocr(id) => Picked::PasteOcr(id),
                Out::Still(id, path) => Picked::PasteStill(id, path),
            });
        }
        None
    }
}

/// What goes between the clips: a few common ones, or typed.
fn separator_row(ui: &mut Ui, sep: &mut String, custom: &mut Option<String>) -> bool {
    use klistra_core::config::{SEPARATORS, escape_separator, unescape_separator};
    let mut changed = false;
    let mut names: Vec<&str> = SEPARATORS.iter().map(|s| tr(s.0)).collect();
    names.push(tr("Custom"));
    let current = unescape_separator(sep);
    let mut k = if custom.is_some() { SEPARATORS.len() } else { SEPARATORS.iter().position(|s| s.1 == current).unwrap_or(SEPARATORS.len()) };
    ui.horizontal(|ui| {
        ui.label(tr("Between clips"));
        let before = k;
        if ui.add(Segmented::new(&mut k, &names).width(500.0)).changed() && k != before {
            if k < SEPARATORS.len() {
                *custom = None;
                *sep = escape_separator(SEPARATORS[k].1);
            } else {
                *custom = Some(sep.clone());
            }
            changed = true;
        }
        if k == SEPARATORS.len() {
            let field = custom.get_or_insert_with(|| sep.clone());
            if ui.add(TextEdit::new(field).hint(tr("\\n is a new line")).width(110.0)).changed() {
                *sep = field.clone();
                changed = true;
            }
        }
    });
    changed
}

struct RowEvents {
    clicked: bool,
    toggle_visible: Option<bool>,
    hover_moved: bool,
}

/// One format: icon, name with its explanation below, the preview, and the
/// eye that hides or shows it.
fn row(ui: &mut Ui, it: &Fmt, selected: bool, visible: bool) -> RowEvents {
    let h = 40.0;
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
        tooltip(ui.ctx, eye.id, eye_r, if visible { tr("Hide this format") } else { tr("Show this format again") });
    }
    let mut x = r.min.x + 12.0;
    let ic = ui.layout_text(it.icon, &TextStyle::new(17.0).emoji());
    ui.painter().text(vec2(x, r.center().y - ic.size.y * 0.5), &ic, Color::WHITE);
    x += 30.0;
    let body = ui.ctx.theme.body;
    let ok = it.result.is_ok();
    let name = ui.layout_text(&it.name, &TextStyle::new(body).weight(Weight::Medium));
    // What the format does, on hover of a small info mark after the name.
    let _ = w;
    if !it.about.is_empty() {
        let at = Rect::from_center_size(vec2(x + name.size.x + 14.0, r.center().y), vec2(18.0, 18.0));
        let id = ui.make_id(("fmt-info", &it.id));
        let info = ui.interact(id, at, Sense::Hover);
        let c = if info.hovered { ui.ctx.theme.accent } else { ui.surface.tertiary() };
        ui.painter().icon(at.center(), 13.0, Icon::Info, c);
        if info.hovered {
            tooltip(ui.ctx, id, at, &it.about);
        }
    }
    let fg = if ok { ui.surface.text() } else { ui.surface.tertiary() };
    let ter = ui.surface.tertiary();
    let mut p = ui.painter();
    p.text(vec2(x, r.center().y - name.size.y * 0.5), &name, fg);
    p.icon(eye_r.center(), 14.0, Icon::Eye, if visible { ter } else { Color::RED.alpha(0.75) });
    ev
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(p: &Picker, id: &str) -> Result<String, String> {
        p.items.iter().find(|i| i.id == id).unwrap().result.clone()
    }

    #[test]
    fn several_texts_are_formatted_each_and_joined() {
        let mut cfg = Config::default();
        let p = Picker::new_many(vec!["Hello World".into(), "foo bar".into()], &cfg);
        assert_eq!(result(&p, "snake"), Ok("hello_world\nfoo_bar".into()));
        cfg.formats.separator = ", ".into();
        let p = Picker::new_many(vec!["a b".into(), "c d".into()], &cfg);
        assert_eq!(result(&p, "upper"), Ok("A B, C D".into()));
        // A format that fails on one clip fails for all, naming the clip.
        let p = Picker::new_many(vec!["eyJhIjoxfQ==".into(), "not base64!".into()], &cfg);
        assert!(result(&p, "base64_decode").unwrap_err().contains("clip 2"));
    }
}
