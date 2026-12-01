//! One row of the clipboard list, shared by the history and favorites tabs.

use klistra_core::config::Config;
use klistra_core::{Clip, ClipData};
use rust_glass::prelude::*;

use klistra_core::ipc::Content;

use super::{Action, Cx};
use crate::style;
use crate::i18n::{tr, trf};
use crate::thumbs::{Images, Source};

pub struct RowEvents {
    pub resp: Response,
    pub clicked: bool,
    pub secondary: bool,
    pub pin: bool,
    pub delete: bool,
    pub hovered: bool,
}

/// Height of a clip row for the configured number of preview lines.
pub fn height(cfg: &Config) -> f32 {
    let lines = cfg.plugins.history.preview_lines.clamp(1, 4) as f32;
    let meta = cfg.ui.show_times || cfg.ui.show_source_app;
    let line = (cfg.ui.font_size * 1.3).ceil();
    let f = cfg.ui.density.factor();
    (lines * line + if meta { 18.0 } else { 0.0 } + 18.0 * f).max(26.0 + 18.0 * f)
}

/// `favorite`: a row in the favorites tab, where the star removes the clip
/// from the favorites and there is no delete button.
#[allow(clippy::too_many_arguments)]
pub fn clip_row(ui: &mut Ui, cfg: &Config, images: &mut Images, data_dir: &std::path::Path, clip: &Clip, mark: Option<usize>, selected: bool, favorite: bool) -> RowEvents {
    let h = height(cfg);
    let w = ui.available_width();
    let r = ui.alloc(vec2(w, h));
    let id = ui.make_id(("clip", clip.id));
    let resp = ui.interact(id, r, Sense::Click);
    // The star and delete buttons sit on the row and take its hover; the
    // row stays hovered under them, or they would flicker in and out.
    let on_icons = ui.ctx.hovered_id().is_some_and(|h| h == id.with("pin") || h == id.with("del"));
    let hovered = style::pointer_hover(ui, resp.hovered || on_icons);
    style::row_fill(ui, r, selected, hovered);
    if mark.is_some() && !selected {
        let a = ui.ctx.theme.accent;
        ui.painter().fill(r, Corner::Radius(12.0), a.alpha(0.12));
    }

    // The source and age line.
    let mut meta = Vec::new();
    if cfg.ui.show_source_app
        && let Some(s) = &clip.source
        && !s.is_empty()
    {
        meta.push(s.rsplit('.').next().unwrap_or(s).to_string());
    }
    if cfg.ui.show_times {
        meta.push(style::ago(clip.last_used));
    }
    if cfg.ui.show_use_count && clip.uses > 0 {
        meta.push(trf("pasted {n}×", &[("n", &clip.uses.to_string())]));
    }
    if let (Some(why), Some(exp)) = (&clip.secret, clip.expires) {
        let mins = ((exp - klistra_core::now_ms()).max(0) as f64 / 60_000.0).ceil() as i64;
        meta = vec![trf("{why} · gone in {mins} min", &[("why", crate::i18n::tr_any(why)), ("mins", &mins.to_string())])];
    }
    let meta = (!meta.is_empty()).then(|| ui.layout_text(&meta.join(" · "), &TextStyle::new(ui.ctx.theme.caption)));

    // Text and its meta line are centered together, so a one-line clip does
    // not leave a gap in a row sized for more lines.
    let body = ui.ctx.theme.body;
    let lines = cfg.plugins.history.preview_lines.clamp(1, 4) as usize;
    let line_h = (body * 1.28).ceil();
    let shown_lines = match &clip.data {
        ClipData::Text { text } => style::clamp_text(text, lines, 10_000).lines().count().max(1),
        ClipData::Image { .. } => lines,
    };
    let block = shown_lines as f32 * line_h + meta.as_ref().map_or(0.0, |m| 3.0 + m.size.y);
    let pad = (9.0 * cfg.ui.density.factor()).round().max(4.0);
    let y0 = if clip.is_image() { r.min.y + pad + 1.0 } else { (r.center().y - block * 0.5).max(r.min.y + 8.0).round() };
    let first = y0 + line_h * 0.5;

    let mut x = r.min.x + 12.0;
    if let Some(n) = mark {
        style::mark_badge(ui, vec2(x + 10.0, first), n);
        x += 28.0;
    }

    // Icons on the right: pin (always when pinned), delete on hover.
    // Centered in the row. The star (or lock) keeps the right slot, so it does
    // not move when the row is hovered; delete appears to its left.
    let icon_rect = |i: usize| Rect::from_center_size(vec2(r.max.x - 26.0 - i as f32 * 28.0, r.center().y), vec2(26.0, 26.0));
    let mut ev = RowEvents { resp, clicked: resp.clicked, secondary: resp.secondary_clicked, hovered, pin: false, delete: false };
    let show_icons = hovered || selected;
    let secret = clip.secret.is_some();
    let right = if show_icons && !favorite { 70.0 } else if clip.pinned || secret || show_icons { 42.0 } else { 14.0 };
    if secret {
        // Kept for a while only: a lock instead of the star, delete on hover.
        ui.painter().icon(icon_rect(0).center(), 15.0, Icon::Lock, Color::ORANGE);
        if show_icons {
            let del_r = icon_rect(1);
            let del = ui.interact(id.with("del"), del_r, Sense::Click);
            if del.clicked {
                ev.delete = true;
                ev.clicked = false;
            }
            let dc = if del.hovered { Color::RED } else { ui.surface.tertiary() };
            ui.painter().icon(del_r.center(), 15.0, Icon::Trash, dc);
        }
    } else if show_icons || clip.pinned {
        let pin_r = icon_rect(0);
        let pin = ui.interact(id.with("pin"), pin_r, Sense::Click);
        if pin.clicked {
            ev.pin = true;
            ev.clicked = false;
        }
        let c = if clip.pinned { style::STAR } else { ui.surface.tertiary() };
        if pin.hovered {
            let f = ui.surface.fill();
            ui.painter().fill(pin_r, Corner::Radius(7.0), f);
        }
        ui.painter().icon(pin_r.center(), 15.0, Icon::Star, c);
        if pin.hovered {
            tooltip(ui.ctx, pin.id, pin_r, if clip.pinned { tr("Remove from favorites") } else { tr("Add to favorites") });
        }
        if show_icons && !favorite {
            let del_r = icon_rect(1);
            let del = ui.interact(id.with("del"), del_r, Sense::Click);
            if del.clicked {
                ev.delete = true;
                ev.clicked = false;
            }
            if del.hovered {
                ui.painter().fill(del_r, Corner::Radius(7.0), Color::RED.alpha(0.15));
            }
            let dc = if del.hovered { Color::RED } else { ui.surface.tertiary() };
            ui.painter().icon(del_r.center(), 15.0, Icon::Trash, dc);
        }
    }

    let text_w = (r.max.x - right - x).max(40.0);
    let fg = ui.surface.text();
    let tert = ui.surface.tertiary();
    let sec = ui.surface.secondary();
    match &clip.data {
        ClipData::Text { text } => {
            let chars = (text_w / (body * 0.56)).max(8.0) as usize;
            let preview = if clip.secret.is_some() { clip.masked() } else { style::clamp_text(text, lines, chars) };
            let l = ui.layout_text(&preview, &TextStyle::new(body));
            ui.painter().text(vec2(x, y0), &l, fg);
            if let Some(m) = &meta {
                ui.painter().text(vec2(x, y0 + l.size.y + 3.0), m, tert);
            }
        }
        ClipData::Image { file, width, height, bytes } => {
            let box_h = h - 2.0 * pad;
            let path = data_dir.join("images").join(file);
            let ppp = ui.ctx.ppp;
            let max_px = (box_h * 2.4 * ppp) as u32;
            // GIFs move, in the row and in the preview.
            let gif = file.ends_with(".gif");
            let time = ui.ctx.time;
            let key = format!("clip:{}:{gif}", clip.id);
            let thumbs = cfg.plugins.history.thumbnails;
            let mut moving = false;
            let img = if thumbs {
                images.get(&key, || Source::File(path.clone()), max_px, gif).map(|i| {
                    moving |= i.animated();
                    (i.frame(time), i.size)
                })
            } else {
                None
            };
            let aspect = (*width as f32 / (*height).max(1) as f32).clamp(0.3, 4.0);
            let bw = (box_h * aspect).min(text_w * 0.6);
            let br = Rect::from_min_size(vec2(x, r.min.y + pad), vec2(bw, box_h));
            let badge_l = gif.then(|| ui.layout_text("GIF", &TextStyle::new(ui.ctx.theme.caption - 2.0).weight(Weight::Bold)));
            let mut p = ui.painter();
            match img {
                Some((id, _)) => p.image(br, Corner::Radius(8.0), id, rect(0.0, 0.0, 1.0, 1.0), Color::WHITE),
                None => {
                    p.fill(br, Corner::Radius(8.0), Color::gray(0.5).alpha(0.15));
                    p.icon(br.center(), 18.0, Icon::Photo, sec);
                }
            }
            if let Some(l) = &badge_l {
                // A small badge, so a kept GIF reads as one.
                let badge = Rect::from_min_size(vec2(br.min.x + 6.0, br.max.y - 6.0 - l.size.y - 4.0), vec2(l.size.x + 10.0, l.size.y + 4.0));
                p.fill(badge, Corner::Capsule, Color::black(0.55));
                p.text(vec2(badge.min.x + 5.0, badge.min.y + 2.0), l, Color::WHITE);
            }
            drop(p);
            if moving {
                ui.ctx.request_repaint_at(time + 1.0 / 30.0);
            }
            // Beside the picture: the words that found it (italic: they are
            // not part of the clip), the text found in it, and the meta line.
            let mut text_y = r.min.y + pad + 1.0;
            if let Some(lb) = clip.label.as_deref().filter(|l| !l.is_empty()) {
                let chars = ((r.max.x - right - br.max.x - 34.0) / (ui.ctx.theme.caption * 0.55)).max(6.0) as usize;
                let l = ui.layout_text(&style::clamp_text(lb, 2, chars), &TextStyle::new(ui.ctx.theme.caption + 1.0).italic());
                let sec = ui.surface.secondary();
                let at = vec2(br.max.x + 12.0, text_y);
                ui.painter().icon(at + vec2(7.0, l.size.y.min(20.0) * 0.5), 13.0, Icon::Search, tert);
                ui.painter().text(at + vec2(20.0, 0.0), &l, sec);
                let tip_r = Rect::from_min_size(at, vec2(l.size.x + 20.0, l.size.y));
                let tid = id.with("label-tip");
                let t = ui.interact(tid, tip_r, Sense::Hover);
                if t.hovered {
                    tooltip(ui.ctx, tid, tip_r, tr("What you searched for in the GIFs tab. It finds the GIF here, but is not pasted."));
                }
                text_y += l.size.y + 4.0;
            }
            if let Some(o) = clip.ocr.as_deref().filter(|o| !o.is_empty()) {
                let chars = ((r.max.x - right - br.max.x - 12.0) / (ui.ctx.theme.caption * 0.55)).max(6.0) as usize;
                // As many lines as fit above the meta line (or the bottom
                // padding): a compact row has room for fewer than three.
                let line_h = ui.layout_text("Ag", &TextStyle::new(ui.ctx.theme.caption)).size.y.max(1.0);
                let bottom = meta.as_ref().map_or(r.max.y - pad, |m| r.max.y - 8.0 - m.size.y - 2.0);
                let fit = ((bottom - text_y) / line_h).floor().clamp(0.0, 3.0) as usize;
                if fit > 0 {
                    let lo = ui.layout_text(&style::clamp_text(o, fit, chars), &TextStyle::new(ui.ctx.theme.caption));
                    let sec = ui.surface.secondary();
                    ui.painter().text(vec2(br.max.x + 12.0, text_y), &lo, sec);
                }
            }
            if let Some(m) = &meta {
                ui.painter().text(vec2(br.max.x + 12.0, r.max.y - 8.0 - m.size.y), m, tert);
            }
            // Resting the pointer on the picture shows the whole image.
            let since_id = id.with("hover-since");
            // Open while the pointer is on the thumbnail, and stays open while
            // it moves onto the preview itself (to zoom).
            let owner: Option<(u64, Rect)> = ui.ctx.get(Id::new("klistra-preview-owner"));
            let on_preview = owner.is_some_and(|(c, pr)| c == clip.id && ui.ctx.input.pointer.is_some_and(|p| pr.contains(p)));
            let over = (ui.ctx.input.pointer.is_some_and(|p| br.contains(p)) && hovered) || on_preview;
            if over {
                let now = ui.ctx.time;
                let since: f64 = ui.ctx.try_get::<Option<f64>>(since_id).flatten().unwrap_or(now);
                ui.ctx.set(since_id, Some(since));
                if now - since < 0.5 {
                    ui.ctx.request_repaint_at(since + 0.5);
                } else {
                    let screen = ui.ctx.screen;
                    let full_px = (screen.width().max(screen.height()) * ui.ctx.ppp) as u32;
                    let full = images.get(&format!("full:{}:{gif}", clip.id), || Source::File(path), full_px, gif).map(|i| {
                        if i.animated() {
                            ui.ctx.request_repaint_at(time + 1.0 / 30.0);
                        }
                        i.frame(time)
                    });
                    preview(ui.ctx, full.or(img.map(|i| i.0)), *width, *height, *bytes, clip.id, gif);
                }
            } else {
                if ui.ctx.try_get::<Option<f64>>(since_id).flatten().is_some() {
                    style::zoom_reset(ui.ctx, Id::new(("row-zoom", clip.id)));
                    if owner.is_some_and(|(c, _)| c == clip.id) {
                        ui.ctx.set::<Option<(u64, Rect)>>(Id::new("klistra-preview-owner"), None);
                    }
                }
                ui.ctx.set::<Option<f64>>(since_id, None);
            }
        }
    }

    if hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
    }
    ev
}

/// The whole image over the popup, fitted to the window, with its size.
/// A GIF plays and is not zoomed (the wheel would stop on one frame).
fn preview(ctx: &mut Context, image: Option<ImageId>, width: u32, height: u32, bytes: usize, id: u64, gif: bool) {
    let Some(image) = image else { return };
    // The list gives this frame's wheel to the preview (see `preview_wheel_id`).
    let wheel: f32 = if gif {
        0.0
    } else {
        ctx.set(style::preview_wheel_id(), true);
        ctx.get(style::preview_wheel_id().with("amount"))
    };
    let screen = ctx.screen;
    let area = screen.shrink(18.0);
    let caption_h = 26.0;
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let scale = ((area.width()) / w).min((area.height() - caption_h) / h).min(1.0 / ctx.ppp * 2.0).min(4.0);
    let size = vec2(w * scale, h * scale);
    let r = Rect::from_center_size(vec2(screen.center().x, screen.center().y - caption_h * 0.5), size);
    let layer = ctx.layer(Id::new("image-preview"), Order::Tooltip);
    let dark = ctx.theme.dark;
    let text = if gif {
        format!("GIF  ·  {width} × {height}  ·  {}", style::bytes(bytes))
    } else {
        format!("{width} × {height}  ·  {}  ·  {}", style::bytes(bytes), tr("scroll to zoom"))
    };
    let l = ctx.text.layout(&text, &TextStyle::new(ctx.theme.caption).weight(Weight::Medium));
    let uv = if gif { Rect::from_min_size(Vec2::ZERO, vec2(1.0, 1.0)) } else { style::zoom_uv(ctx, Id::new(("row-zoom", id)), r, wheel) };
    ctx.set::<Option<(u64, Rect)>>(Id::new("klistra-preview-owner"), Some((id, r.expand(8.0))));
    let mut p = ctx.painter(layer, Rect::EVERYTHING);
    p.shadow(r, Corner::Radius(12.0), 24.0, Color::black(0.45));
    p.fill(r.expand(3.0), Corner::Radius(14.0), if dark { Color::hex(0x1A1D26) } else { Color::WHITE });
    p.image(r, Corner::Radius(11.0), image, uv, Color::WHITE);
    let cap = Rect::from_center_size(vec2(r.center().x, r.max.y + 6.0 + caption_h * 0.5), vec2(l.size.x + 20.0, caption_h - 4.0));
    p.fill(cap, Corner::Capsule, if dark { Color::hex(0x1A1D26).alpha(0.92) } else { Color::white(0.95) });
    p.text_centered(cap, &l, if dark { Color::white(0.85) } else { Color::black(0.75) }, 1.0);
}

/// The right-click menu of a clip row, shared by the history and favorites.
#[derive(Default)]
pub struct ClipMenu {
    /// The clip whose menu is shown (or fading out).
    clip: Option<u64>,
    /// The menu's popup, while it may be open.
    popup: Option<Id>,
}

impl ClipMenu {
    /// True while the menu is open.
    pub fn is_open(&self, ctx: &Context) -> bool {
        self.popup.is_some_and(|id| ctx.popup_open(id))
    }

    /// Closes the menu; it flows back on the next frames.
    pub fn close(&mut self, ctx: &mut Context) {
        if let Some(id) = self.popup {
            ctx.set_popup(id, false);
        }
    }

    /// Closes the menu at once and forgets it, for a popup shown again.
    pub fn reset(&mut self, ctx: &mut Context) {
        self.close(ctx);
        self.clip = None;
        self.popup = None;
    }

    /// Call for each row drawn. True if the menu belongs to this row.
    pub fn track(&mut self, clip: u64, ev: &RowEvents) -> bool {
        if ev.secondary {
            self.clip = Some(clip);
        }
        self.clip == Some(clip)
    }

    /// Draws the menu of `clip` on its row `resp`. `delete` is what Delete
    /// removes. In the favorites (`favorites`), Del takes the clip out of the
    /// favorites instead.
    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx, resp: &Response, clip: Option<&Clip>, delete: Vec<u64>, favorites: bool) {
        self.popup = Some(resp.id.with("ctx"));
        let mut close = false;
        let pin_key = if favorites { "Del" } else { "Ctrl+P" };
        let del_key = if favorites { "" } else { "Del" };
        // As wide as its longest row.
        let width = match clip {
            Some(c) => {
                let mut rows = vec![(tr("Paste"), "Enter"), (tr("Paste as…"), "Shift+Enter"), (tr("Copy only"), "Ctrl+Enter"), (tr("Edit"), "Ctrl+E"), (tr("Delete"), del_key)];
                if c.secret.is_none() {
                    rows.push((if c.pinned { tr("Remove from favorites") } else { tr("Add to favorites") }, pin_key));
                }
                if c.is_image() {
                    rows.push((if c.ocr.as_deref().is_some_and(|o| !o.is_empty()) { tr("Copy text from image") } else { tr("Read text in image (OCR)") }, ""));
                }
                menu_width(ui.ctx, &rows)
            }
            None => 220.0,
        };
        context_menu(ui.ctx, resp, width, |ui| {
            let Some(clip) = clip else { return };
            if ui.add(MenuItem::new(tr("Paste")).icon(Icon::Check).shortcut("Enter")).clicked() {
                cx.actions.push(Action::Paste { content: Content::Clip { id: clip.id }, clip: Some(clip.id), paste: true, cursor_back: 0 });
                close = true;
            }
            let has_text = clip.text().is_some() || clip.ocr.as_deref().is_some_and(|o| !o.is_empty());
            if has_text && ui.add(MenuItem::new(tr("Paste as…")).icon(Icon::ChevronRight).shortcut("Shift+Enter")).clicked() {
                if let Some(t) = super::full_text(clip, cx.offline) {
                    cx.actions.push(Action::Formats { text: t, clip: Some(clip.id), secret: clip.secret.is_some() });
                }
                close = true;
            }
            if clip.is_image() {
                match clip.ocr.as_deref() {
                    Some(o) if !o.is_empty() => {
                        if ui.add(MenuItem::new(tr("Copy text from image")).icon(Icon::Copy)).clicked() {
                            cx.actions.push(Action::Paste { content: Content::Text { text: o.to_string() }, clip: None, paste: false, cursor_back: 0 });
                            close = true;
                        }
                    }
                    _ => {
                        if ui.add(MenuItem::new(tr("Read text in image (OCR)")).icon(Icon::Search)).clicked() {
                            cx.actions.push(Action::Ocr(clip.id));
                            close = true;
                        }
                    }
                }
            }
            if ui.add(MenuItem::new(tr("Copy only")).icon(Icon::Copy).shortcut("Ctrl+Enter")).clicked() {
                cx.actions.push(Action::Paste { content: Content::Clip { id: clip.id }, clip: Some(clip.id), paste: false, cursor_back: 0 });
                close = true;
            }
            let pin_label = if clip.pinned { tr("Remove from favorites") } else { tr("Add to favorites") };
            if clip.secret.is_none() && ui.add(MenuItem::new(pin_label).icon(Icon::Star).shortcut(pin_key)).clicked() {
                cx.actions.push(Action::Pin(clip.id, !clip.pinned));
                close = true;
            }
            if clip.text().is_some() && clip.secret.is_none() && ui.add(MenuItem::new(tr("Edit")).icon(Icon::Pencil).shortcut("Ctrl+E")).clicked() {
                if let Some(t) = super::full_text(clip, cx.offline) {
                    cx.actions.push(Action::Edit(clip.id, t));
                }
                close = true;
            }
            ui.separator();
            if ui.add(MenuItem::new(tr("Delete")).icon(Icon::Trash).shortcut(del_key).destructive()).clicked() {
                cx.actions.push(Action::Delete(delete, !ui.ctx.input.modifiers.shift));
                close = true;
            }
        });
        if close {
            ui.ctx.set_popup(resp.id.with("ctx"), false);
            self.clip = None;
        }
    }
}
