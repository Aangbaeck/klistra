//! The Shift+Enter list: paste the selected text in another format.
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

struct Fmt {
    id: String,
    name: String,
    result: Result<String, String>,
    default_visible: bool,
}

pub struct Picker {
    pub text: String,
    pub clip: Option<u64>,
    items: Vec<Fmt>,
    sel: usize,
    show_hidden: bool,
    pub open: bool,
}

pub enum Picked {
    Paste(String),
}

impl Picker {
    pub fn new(text: String, clip: Option<u64>, cfg: &Config) -> Picker {
        let mut items: Vec<Fmt> = BUILTINS
            .iter()
            .map(|b| Fmt { id: b.id.into(), name: b.name.into(), result: (b.apply)(&text).ok_or_else(|| "does not apply".to_string()), default_visible: b.default_visible })
            .collect();
        for r in cfg.rules.iter().filter(|r| r.enabled) {
            let result = rules::apply(r, &text, rules::DEFAULT_TIMEOUT).map_err(|e| match e {
                RuleError::NoMatch => "no match".to_string(),
                e => e.to_string(),
            });
            items.push(Fmt { id: r.id(), name: r.name.clone(), result, default_visible: true });
        }
        Picker { text, clip, items, sel: 0, show_hidden: false, open: true }
    }

    /// Indexes into `items` in display order.
    fn order(&self, cfg: &Config) -> Vec<usize> {
        let f = &cfg.formats;
        let mut out: Vec<usize> = f.favorites.iter().filter_map(|id| self.items.iter().position(|i| &i.id == id)).collect();
        for (i, it) in self.items.iter().enumerate() {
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
        let mut pick = nav.digit.filter(|d| *d < n).or((nav.enter || nav.formats).then_some(self.sel).filter(|_| n > 0));
        // As large as the window allows, so every format shows without scrolling.
        let width = ctx.screen.width() - 24.0;
        let mut open = self.open;
        let preview_text = style::clamp_text(&self.text, 1, 60);
        modal(ctx, Id::new("formats"), &mut open, width, |ui| {
            ui.subheading("Paste as");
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
                    let mut x = r.min.x + 10.0;
                    if pos < 9 {
                        style::badge(ui, vec2(x + 9.0, r.center().y), &(pos + 1).to_string());
                    }
                    x += 26.0;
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
            ui.caption("Enter pastes · 1–9 pick · ★ pin to top · eye hides · Esc closes");
        });
        self.open = open;
        if let Some(pos) = pick
            && let Some(&i) = order.get(pos)
            && let Ok(s) = &self.items[i].result
        {
            self.open = false;
            return Some(Picked::Paste(s.clone()));
        }
        None
    }
}
