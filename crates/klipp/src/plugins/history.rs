//! The clipboard tab: always on. Lists the history, searches it, and with
//! the template prefix (`/` by default) searches only templates.

use std::collections::HashMap;

use klipp_core::config::Config;
use klipp_core::ipc::Content;
use klipp_core::templates;
use rust_glass::prelude::*;

use super::rows::{self, clip_row};
use super::{Action, Cx, Plugin, keep_visible, move_selection};
use crate::style;
use klipp_core::search;

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Clip(usize),
    Template(usize),
}

#[derive(Default)]
pub struct History {
    sel: usize,
    /// Lowercased search text per clip (id and content hash, so an edited
    /// clip is indexed again), capped in length.
    hay: HashMap<(u64, u64), String>,
    menu_clip: Option<u64>,
    /// Results of the daemon's full text search for `searched`.
    results: Vec<klipp_core::Clip>,
    searched: Option<(String, bool)>,
}

impl History {
    /// The clip part of the query, and whether it searches only templates.
    fn query<'q>(cx: &'q Cx) -> (&'q str, bool) {
        let prefix = &cx.cfg.plugins.templates.prefix;
        let q = cx.query.trim_start();
        let only_templates = cx.cfg.plugins.templates.enabled && !prefix.is_empty() && q.starts_with(prefix.as_str());
        (if only_templates { &q[prefix.len()..] } else { q }, only_templates)
    }

    /// `pool` is the history, or the daemon's search results when `remote`
    /// (already filtered and ordered).
    fn items(&mut self, cx: &Cx, pool: &[klipp_core::Clip], remote: bool) -> Vec<Item> {
        let templates_on = cx.cfg.plugins.templates.enabled;
        let (q, only_templates) = Self::query(cx);
        let words = search::words(q);
        let fuzzy = cx.cfg.plugins.history.fuzzy_search;
        let show_pinned = !cx.cfg.plugins.favorites.enabled || cx.cfg.plugins.favorites.show_in_history;
        let mut scored: Vec<(i32, usize, Item)> = Vec::new();
        if !only_templates {
            for (i, c) in pool.iter().enumerate() {
                if c.pinned && !show_pinned {
                    continue;
                }
                if words.is_empty() || remote {
                    // The daemon's order: pinned, then newest. Rank above templates.
                    if remote {
                        scored.push((1_000_000, i, Item::Clip(i)));
                        continue;
                    }
                    scored.push((0, i, Item::Clip(i)));
                    continue;
                }
                let hay = self.hay.entry((c.id, c.hash)).or_insert_with(|| {
                    let mut s: String = c.search_text().chars().take(20_000).collect();
                    if let Some(src) = &c.source {
                        s.push(' ');
                        s.push_str(src);
                    }
                    s.to_lowercase()
                });
                if let Some(sc) = search::score(hay, &words, fuzzy) {
                    scored.push((sc, i, Item::Clip(i)));
                }
            }
        }
        let with_templates = templates_on && (only_templates || (!words.is_empty() && cx.cfg.plugins.history.include_templates));
        if with_templates {
            for (i, t) in cx.cfg.plugins.templates.items.iter().enumerate() {
                let hay = format!("{} {} {}", t.name, t.keyword, t.body).to_lowercase();
                if let Some(sc) = if words.is_empty() { Some(0) } else { search::score(&hay, &words, fuzzy) } {
                    // Templates rank below clips with the same score.
                    scored.push((sc - 1, 10_000 + i, Item::Template(i)));
                }
            }
        }
        if !words.is_empty() {
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        }
        scored.into_iter().map(|s| s.2).collect()
    }

    fn activate(&self, cx: &mut Cx, pool: &[klipp_core::Clip], item: Item, formats: bool) {
        match item {
            Item::Clip(i) => {
                let c = &pool[i];
                if formats && c.is_image() {
                    cx.actions.push(Action::ImageFormats(Box::new(c.clone())));
                    return;
                }
                if formats && let Some(t) = super::full_text(c, cx.offline) {
                    cx.actions.push(Action::Formats { text: t, clip: Some(c.id) });
                    return;
                }
                cx.actions.push(Action::Paste { content: Content::Clip { id: c.id }, clip: Some(c.id), paste: !cx.nav.copy_only, cursor_back: 0 });
            }
            Item::Template(i) => {
                let t = cx.cfg.plugins.templates.items[i].body.clone();
                let e = templates::expand(&t, &cx.latest_text());
                if formats {
                    cx.actions.push(Action::Formats { text: e.text, clip: None });
                } else {
                    cx.paste_text(e.text, e.cursor_back);
                }
            }
        }
    }
}

impl Plugin for History {
    fn id(&self) -> &'static str {
        "history"
    }
    fn title(&self) -> &'static str {
        "Clipboard"
    }
    fn description(&self) -> &'static str {
        "Everything you copy, newest first. Always on."
    }
    fn hint(&self) -> &'static str {
        "Search  ·  / for templates"
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if cx.query_changed {
            self.sel = 0;
        }
        // Text queries go to the daemon's full text index (all of the history,
        // not just what was loaded); capture mode searches locally.
        let (q, only_templates) = Self::query(cx);
        let remote = !cx.offline && !q.trim().is_empty() && !only_templates;
        let fuzzy = cx.cfg.plugins.history.fuzzy_search;
        if remote && self.searched.as_ref() != Some(&(q.to_string(), fuzzy)) {
            self.results = match klipp_core::ipc::send(&klipp_core::ipc::Request::Search { query: q.to_string(), limit: 500, fuzzy }) {
                Ok(klipp_core::ipc::Reply::Clips { clips }) => clips,
                _ => Vec::new(),
            };
            self.searched = Some((q.to_string(), fuzzy));
        }
        if !remote {
            self.searched = None;
        }
        let results = std::mem::take(&mut self.results);
        let clips = cx.clips;
        let pool: &[klipp_core::Clip] = if remote { &results } else { clips };
        let items = self.items(cx, pool, remote);
        let n = items.len();
        let row_h = rows::height(cx.cfg);
        let stride = row_h + ui.spacing;
        let view = ui.available_height();
        let per_page = (view / stride).floor().max(1.0) as usize;
        let nav = cx.nav;
        if move_selection(&mut self.sel, n, &nav, per_page, 1) || nav.moved() {
            keep_visible(ui, "history", self.sel, stride, view);
        }
        self.sel = self.sel.min(n.saturating_sub(1));
        if let Some(d) = nav.digit
            && cx.cfg.plugins.history.quick_keys
            && d < n
        {
            self.activate(cx, pool, items[d], nav.formats);
        } else if (nav.enter || nav.formats || nav.copy_only) && n > 0 {
            self.activate(cx, pool, items[self.sel], nav.formats);
        }
        if let Some(Item::Clip(i)) = items.get(self.sel).copied() {
            let c = &pool[i];
            if nav.delete {
                cx.actions.push(Action::Delete(c.id));
            }
            if nav.pin && c.secret.is_none() {
                cx.actions.push(Action::Pin(c.id, !c.pinned));
            }
            if nav.edit && c.text().is_some() && let Some(t) = super::full_text(c, cx.offline) {
                cx.actions.push(Action::Edit(c.id, t));
            }
        }

        if n == 0 {
            if cx.query.is_empty() {
                style::empty(ui, "Nothing copied yet", "Copy some text or an image and it shows up here.");
            } else {
                style::empty(ui, "No matches", "Try fewer letters, or turn on fuzzy search in the settings.");
            }
            self.results = results;
            return;
        }

        // Number keys type into the search field once it has text (unless
        // Alt is held), so the badges only show while it is empty.
        let quick = cx.cfg.plugins.history.quick_keys && cx.query.is_empty();
        let mut clicked = None;
        let mut menu: Option<(u64, Response)> = None;
        ScrollArea::new().id("history").gutter(12.0).fade(8.0, 12.0).show_rows(ui, row_h, n, |ui, range| {
            for i in range {
                let selected = i == self.sel;
                let number = (quick && i < 9).then_some(i + 1);
                match items[i] {
                    Item::Clip(ci) => {
                        let clip = &pool[ci];
                        let ev = clip_row(ui, cx.cfg, cx.images, cx.data_dir, clip, number, selected);
                        if ev.hovered && ui.ctx.input.delta != Vec2::ZERO {
                            self.sel = i;
                        }
                        if ev.clicked {
                            clicked = Some(i);
                        }
                        if ev.pin {
                            cx.actions.push(Action::Pin(clip.id, !clip.pinned));
                        }
                        if ev.delete {
                            cx.actions.push(Action::Delete(clip.id));
                        }
                        if ev.secondary {
                            self.menu_clip = Some(clip.id);
                        }
                        if self.menu_clip == Some(clip.id) {
                            menu = Some((clip.id, ev.resp));
                        }
                    }
                    Item::Template(ti) => {
                        let t = &cx.cfg.plugins.templates.items[ti];
                        if template_row(ui, &t.name, &t.body, number, selected, row_h) {
                            clicked = Some(i);
                        }
                    }
                }
            }
        });
        if let Some(i) = clicked {
            self.sel = i;
            self.activate(cx, pool, items[i], ui.ctx.input.modifiers.shift);
        }
        if let Some((cid, resp)) = menu {
            let mut close = false;
            let clip = pool.iter().find(|c| c.id == cid).cloned();
            context_menu(ui.ctx, &resp, 220.0, |ui| {
                let Some(clip) = &clip else { return };
                if ui.add(MenuItem::new("Paste").icon(Icon::Check).shortcut("Enter")).clicked() {
                    cx.actions.push(Action::Paste { content: Content::Clip { id: clip.id }, clip: Some(clip.id), paste: true, cursor_back: 0 });
                    close = true;
                }
                let has_text = clip.text().is_some() || clip.ocr.as_deref().is_some_and(|o| !o.is_empty());
                if has_text && ui.add(MenuItem::new("Paste as…").icon(Icon::ChevronRight).shortcut("Shift+Enter")).clicked() {
                    if let Some(t) = super::full_text(clip, cx.offline) {
                        cx.actions.push(Action::Formats { text: t, clip: Some(clip.id) });
                    }
                    close = true;
                }
                if clip.is_image() {
                    match clip.ocr.as_deref() {
                        Some(o) if !o.is_empty() => {
                            if ui.add(MenuItem::new("Copy text from image").icon(Icon::Copy)).clicked() {
                                cx.actions.push(Action::Paste { content: Content::Text { text: o.to_string() }, clip: None, paste: false, cursor_back: 0 });
                                close = true;
                            }
                        }
                        _ => {
                            if ui.add(MenuItem::new("Read text in image (OCR)").icon(Icon::Search)).clicked() {
                                cx.actions.push(Action::Ocr(clip.id));
                                close = true;
                            }
                        }
                    }
                }
                if ui.add(MenuItem::new("Copy only").icon(Icon::Copy).shortcut("Ctrl+Enter")).clicked() {
                    cx.actions.push(Action::Paste { content: Content::Clip { id: clip.id }, clip: Some(clip.id), paste: false, cursor_back: 0 });
                    close = true;
                }
                let pin_label = if clip.pinned { "Remove from favorites" } else { "Add to favorites" };
                if clip.secret.is_none() && ui.add(MenuItem::new(pin_label).icon(Icon::Star).shortcut("Ctrl+P")).clicked() {
                    cx.actions.push(Action::Pin(clip.id, !clip.pinned));
                    close = true;
                }
                if clip.text().is_some() && clip.secret.is_none() && ui.add(MenuItem::new("Edit").icon(Icon::Pencil).shortcut("Ctrl+E")).clicked() {
                    if let Some(t) = super::full_text(clip, cx.offline) {
                        cx.actions.push(Action::Edit(clip.id, t));
                    }
                    close = true;
                }
                ui.separator();
                if ui.add(MenuItem::new("Delete").icon(Icon::Trash).shortcut("Shift+Del").destructive()).clicked() {
                    cx.actions.push(Action::Delete(clip.id));
                    close = true;
                }
            });
            if close {
                ui.ctx.set_popup(resp.id.with("ctx"), false);
                self.menu_clip = None;
            }
        }
        self.results = results;
    }

    fn settings(&mut self, ui: &mut Ui, cfg: &mut Config) -> bool {
        let h = &mut cfg.plugins.history;
        let mut changed = false;
        style::row(ui, "Number keys for the first nine", |ui| changed |= ui.add(Toggle::new(&mut h.quick_keys)).changed());
        style::row(ui, "Image thumbnails", |ui| changed |= ui.add(Toggle::new(&mut h.thumbnails)).changed());
        style::row(ui, "Fuzzy search", |ui| changed |= ui.add(Toggle::new(&mut h.fuzzy_search)).changed());
        style::row(ui, "Templates in search results", |ui| changed |= ui.add(Toggle::new(&mut h.include_templates)).changed());
        let mut lines = h.preview_lines as i32;
        style::row(ui, "Preview lines", |ui| {
            if style::stepper(ui, &mut lines, 1..=4).changed() {
                changed = true;
            }
        });
        h.preview_lines = lines as u8;
        changed
    }
}

/// A template shown among the clips.
fn template_row(ui: &mut Ui, name: &str, body: &str, number: Option<usize>, selected: bool, h: f32) -> bool {
    let w = ui.available_width();
    let r = ui.alloc(vec2(w, h));
    let id = ui.make_id(("tpl-row", name));
    let resp = ui.interact(id, r, Sense::Click);
    style::row_fill(ui, r, selected, resp.hovered);
    let mut x = r.min.x + 12.0;
    if let Some(n) = number {
        style::badge(ui, vec2(x + 9.0, r.min.y + 20.0), &n.to_string());
        x += 26.0;
    }
    let body_size = ui.ctx.theme.body;
    let title = ui.layout_text(name, &TextStyle::new(body_size).weight(Weight::Semibold));
    let chars = ((r.max.x - x - 12.0) / (body_size * 0.56)).max(8.0) as usize;
    let preview = ui.layout_text(&style::clamp_text(body, 1, chars), &TextStyle::new(ui.ctx.theme.caption));
    let (fg, sec, acc) = (ui.surface.text(), ui.surface.secondary(), ui.ctx.theme.accent);
    let mut p = ui.painter();
    p.icon(vec2(r.max.x - 20.0, r.min.y + 20.0), 15.0, Icon::Layers, acc);
    p.text(vec2(x, r.min.y + 10.0), &title, fg);
    p.text(vec2(x, r.min.y + 14.0 + title.size.y), &preview, sec);
    resp.clicked
}
