//! One row of the clipboard list, shared by the history and favorites tabs.

use klipp_core::config::Config;
use klipp_core::{Clip, ClipData};
use rust_glass::prelude::*;

use crate::style;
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
    (lines * line + if meta { 18.0 } else { 0.0 } + 18.0).max(44.0)
}

pub fn clip_row(ui: &mut Ui, cfg: &Config, images: &mut Images, data_dir: &std::path::Path, clip: &Clip, number: Option<usize>, selected: bool) -> RowEvents {
    let h = height(cfg);
    let w = ui.available_width();
    let r = ui.alloc(vec2(w, h));
    let id = ui.make_id(("clip", clip.id));
    let resp = ui.interact(id, r, Sense::Click);
    let hovered = resp.hovered;
    style::row_fill(ui, r, selected, hovered);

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
        meta.push(format!("pasted {}×", clip.uses));
    }
    if let (Some(why), Some(exp)) = (&clip.secret, clip.expires) {
        let mins = ((exp - klipp_core::now_ms()).max(0) as f64 / 60_000.0).ceil() as i64;
        meta = vec![format!("{why} · gone in {mins} min")];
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
    let y0 = if clip.is_image() { r.min.y + 10.0 } else { (r.center().y - block * 0.5).max(r.min.y + 8.0).round() };
    let first = y0 + line_h * 0.5;

    let mut x = r.min.x + 12.0;
    if let Some(n) = number {
        style::badge(ui, vec2(x + 9.0, first), &n.to_string());
        x += 26.0;
    }

    // Icons on the right: pin (always when pinned), delete on hover.
    let icon_rect = |i: usize| Rect::from_center_size(vec2(r.max.x - 26.0 - i as f32 * 28.0, first), vec2(26.0, 26.0));
    let mut ev = RowEvents { resp, clicked: resp.clicked, secondary: resp.secondary_clicked, hovered, pin: false, delete: false };
    let show_icons = hovered || selected;
    let secret = clip.secret.is_some();
    let right = if show_icons { 70.0 } else if clip.pinned || secret { 42.0 } else { 14.0 };
    if secret {
        // Kept for a while only: a lock instead of the star, delete on hover.
        let lock = icon_rect(1);
        ui.painter().icon(if show_icons { lock.center() } else { icon_rect(0).center() }, 15.0, Icon::Eye, Color::ORANGE);
        if show_icons {
            let del_r = icon_rect(0);
            let del = ui.interact(id.with("del"), del_r, Sense::Click);
            if del.clicked {
                ev.delete = true;
                ev.clicked = false;
            }
            let dc = if del.hovered { Color::RED } else { ui.surface.tertiary() };
            ui.painter().icon(del_r.center(), 15.0, Icon::Trash, dc);
        }
    } else if show_icons || clip.pinned {
        let pin_r = icon_rect(if show_icons { 1 } else { 0 });
        let pin = ui.interact(id.with("pin"), pin_r, Sense::Click);
        if pin.clicked {
            ev.pin = true;
            ev.clicked = false;
        }
        let c = if clip.pinned { ui.ctx.theme.accent } else { ui.surface.tertiary() };
        if pin.hovered {
            let f = ui.surface.fill();
            ui.painter().fill(pin_r, Corner::Radius(7.0), f);
        }
        ui.painter().icon(pin_r.center(), 15.0, Icon::Star, c);
        if show_icons {
            let del_r = icon_rect(0);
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
        ClipData::Image { file, width, height, .. } => {
            let box_h = h - 16.0;
            let path = data_dir.join("images").join(file);
            let ppp = ui.ctx.ppp;
            let max_px = (box_h * 2.4 * ppp) as u32;
            let key = format!("clip:{}", clip.id);
            let thumbs = cfg.plugins.history.thumbnails;
            let img = if thumbs { images.get(&key, || Source::File(path), max_px, false).map(|i| (i.frame(0.0), i.size)) } else { None };
            let aspect = (*width as f32 / (*height).max(1) as f32).clamp(0.3, 4.0);
            let bw = (box_h * aspect).min(text_w * 0.6);
            let br = Rect::from_min_size(vec2(x, r.min.y + 8.0), vec2(bw, box_h));
            let mut p = ui.painter();
            match img {
                Some((id, _)) => p.image(br, Corner::Radius(8.0), id, rect(0.0, 0.0, 1.0, 1.0), Color::WHITE),
                None => {
                    p.fill(br, Corner::Radius(8.0), Color::gray(0.5).alpha(0.15));
                    p.icon(br.center(), 18.0, Icon::Photo, sec);
                }
            }
            drop(p);
            let l = ui.layout_text(&format!("Image  {width} × {height}"), &TextStyle::new(body));
            ui.painter().text(vec2(br.max.x + 12.0, r.min.y + 10.0), &l, fg);
            if let Some(m) = &meta {
                ui.painter().text(vec2(br.max.x + 12.0, r.max.y - 8.0 - m.size.y), m, tert);
            }
            if let Some(o) = clip.ocr.as_deref().filter(|o| !o.is_empty()) {
                let chars = ((r.max.x - right - br.max.x - 12.0) / (ui.ctx.theme.caption * 0.55)).max(6.0) as usize;
                let lo = ui.layout_text(&style::clamp_text(o, 2, chars), &TextStyle::new(ui.ctx.theme.caption));
                let sec = ui.surface.secondary();
                ui.painter().text(vec2(br.max.x + 12.0, r.min.y + 14.0 + l.size.y), &lo, sec);
            }
        }
    }

    if hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
    }
    ev
}
