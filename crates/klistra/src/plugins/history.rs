//! The clipboard tab: always on. Lists the history, searches it, and with
//! the template prefix (`/` by default) searches only templates.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};

use klistra_core::config::Config;
use klistra_core::ipc::Content;
use klistra_core::templates;
use rust_glass::prelude::*;

use super::rows::{self, ClipMenu, clip_row};
use rust_glass::widgets::scroll::set_scroll_offset;
use super::{Action, Cx, Plugin, keep_visible, move_selection};
use crate::style;
use crate::i18n::{tr, trf};
use klistra_core::search;

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Clip(usize),
    Template(usize),
}

/// What a search was for: the query, fuzzy or not, and the generation of
/// the clips (a search runs again after the history changed).
type SearchKey = (String, bool, u64);

#[derive(Default)]
pub struct History {
    sel: usize,
    /// Lowercased search text per clip (id and content hash, so an edited
    /// clip is indexed again), capped in length.
    hay: HashMap<(u64, u64), String>,
    menu: ClipMenu,
    /// Results of the daemon's full text search for `searched`.
    results: Vec<klistra_core::Clip>,
    searched: Option<SearchKey>,
    /// The search on its way, on a worker thread.
    searching: Option<(SearchKey, Receiver<Vec<klistra_core::Clip>>)>,
    /// When the query last changed, for waiting until typing pauses.
    typed_at: f64,
    /// Clips picked with Ctrl+click or Shift+Up/Down, in the order picked.
    marked: Vec<u64>,
    /// Scroll the selected row into view on the next frame (a new search, or
    /// the popup opened: from the bottom up that is the end of the list).
    reveal: bool,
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
    fn items(&mut self, cx: &Cx, pool: &[klistra_core::Clip], remote: bool) -> Vec<Item> {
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
        } else if !remote {
            // Favorites in time order with the rest, not on top.
            let used = |i: &Item| match i {
                Item::Clip(ci) => pool[*ci].last_used,
                Item::Template(_) => i64::MIN,
            };
            scored.sort_by(|a, b| used(&b.2).cmp(&used(&a.2)));
        }
        scored.into_iter().map(|s| s.2).collect()
    }

    fn toggle_mark(&mut self, id: u64) {
        if let Some(k) = self.marked.iter().position(|m| *m == id) {
            self.marked.remove(k);
        } else {
            self.marked.push(id);
        }
    }

    /// Texts of the picked clips in the order picked, and how many have no
    /// text (pictures not read).
    fn marked_texts(&self, cx: &Cx, pool: &[klistra_core::Clip]) -> (Vec<String>, usize, bool) {
        let mut texts = Vec::new();
        let mut missing = 0;
        let mut secret = false;
        for id in &self.marked {
            let clip = pool.iter().chain(cx.clips.iter()).find(|c| c.id == *id).cloned().or_else(|| {
                match klistra_core::ipc::send(&klistra_core::ipc::Request::Get { id: *id }) {
                    Ok(klistra_core::ipc::Reply::Clip { clip }) => clip,
                    _ => None,
                }
            });
            secret |= clip.as_ref().is_some_and(|c| c.secret.is_some());
            match clip.as_ref().and_then(|c| super::full_text(c, cx.offline)) {
                Some(t) => texts.push(t),
                None => missing += 1,
            }
        }
        (texts, missing, secret)
    }

    /// Enter or Shift+Enter with several clips picked.
    fn activate_marked(&mut self, cx: &mut Cx, pool: &[klistra_core::Clip], formats: bool) {
        let (texts, missing, secret) = self.marked_texts(cx, pool);
        if texts.is_empty() {
            cx.actions.push(Action::Toast(tr("None of the picked clips has text").into()));
            return;
        }
        if formats {
            if missing > 0 {
                let msg = if missing == 1 { tr("1 picked clip has no text to format") } else { tr("Some picked clips have no text to format") };
                cx.actions.push(Action::Toast(msg.into()));
                return;
            }
            cx.actions.push(Action::FormatsMany(texts, secret));
            return;
        }
        if missing > 0 {
            cx.actions.push(Action::Toast(trf("Skipped {n} without text", &[("n", &missing.to_string())])));
        }
        let sep = klistra_core::config::unescape_separator(&cx.cfg.formats.separator);
        cx.paste_text(texts.join(&sep), 0);
        self.marked.clear();
    }

    fn activate(&self, cx: &mut Cx, pool: &[klistra_core::Clip], item: Item, formats: bool) {
        match item {
            Item::Clip(i) => {
                let c = &pool[i];
                if formats && c.is_image() {
                    cx.actions.push(Action::ImageFormats(Box::new(c.clone())));
                    return;
                }
                if formats && let Some(t) = super::full_text(c, cx.offline) {
                    cx.actions.push(Action::Formats { text: t, clip: Some(c.id), secret: c.secret.is_some() });
                    return;
                }
                cx.actions.push(Action::Paste { content: Content::Clip { id: c.id }, clip: Some(c.id), paste: !cx.nav.copy_only, cursor_back: 0 });
            }
            Item::Template(i) => {
                let t = cx.cfg.plugins.templates.items[i].body.clone();
                let e = templates::expand(&t, &cx.latest_text());
                if formats {
                    cx.actions.push(Action::Formats { text: e.text, clip: None, secret: false });
                } else {
                    cx.paste_text(e.text, e.cursor_back);
                }
            }
        }
    }
}

impl History {
    /// What a delete on this clip removes: every picked clip when it is one
    /// of them, else itself.
    fn delete_targets(&self, id: u64) -> Vec<u64> {
        if self.marked.contains(&id) {
            self.marked.clone()
        } else {
            vec![id]
        }
    }

    /// Below the list while clips are picked: how many, the keys, and Clear.
    fn selection_bar(&mut self, ui: &mut Ui, h: f32) {
        let w = ui.available_width() - 12.0;
        let r = Rect::from_min_size(vec2(ui.next_pos().x, ui.next_pos().y + 4.0), vec2(w, h - 6.0));
        let a = ui.ctx.theme.accent;
        ui.painter().fill(r, Corner::Radius(10.0), a.alpha(0.16));
        let n = self.marked.len();
        let label = trf("{n} picked  ·  Enter pastes them  ·  Del deletes  ·  Esc clears", &[("n", &n.to_string())]);
        let l = ui.layout_text(&label, &TextStyle::new(ui.ctx.theme.caption).weight(Weight::Medium));
        let c = ui.surface.text();
        ui.painter().text(vec2(r.min.x + 12.0, r.center().y - l.size.y * 0.5), &l, c);
        let x_r = Rect::from_center_size(vec2(r.max.x - 16.0, r.center().y), vec2(22.0, 22.0));
        let x = ui.interact(ui.make_id("clear-picked"), x_r, Sense::Click);
        let xc = if x.hovered { a } else { ui.surface.secondary() };
        ui.painter().icon(x_r.center(), 13.0, Icon::Close, xc);
        if x.hovered {
            tooltip(ui.ctx, x.id, x_r, tr("Clear the picked clips"));
        }
        if x.clicked {
            self.marked.clear();
        }
        ui.alloc(vec2(w, h));
    }
}

impl Plugin for History {
    fn id(&self) -> &'static str {
        "history"
    }
    fn title(&self) -> &'static str {
        tr("Clipboard")
    }
    fn description(&self) -> &'static str {
        tr("Everything you copy, newest first. Always on.")
    }
    fn hint(&self) -> &'static str {
        tr("Search  ·  / for templates")
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let now = ui.ctx.time;
        if cx.query_changed {
            self.sel = 0;
            self.typed_at = now;
            set_scroll_offset(ui, "history", Vec2::ZERO);
            self.reveal = true;
        }
        // Text queries go to the daemon's full text index (all of the history,
        // not just what was loaded); capture mode searches locally. The search
        // runs on a worker thread once typing pauses; until its results come
        // the list keeps the last ones (or filters the loaded clips).
        let (q, only_templates) = Self::query(cx);
        let remote = !cx.offline && !q.trim().is_empty() && !only_templates;
        let fuzzy = cx.cfg.plugins.history.fuzzy_search;
        if remote {
            let key: SearchKey = (q.to_string(), fuzzy, cx.generation);
            if let Some((k, rx)) = &self.searching
                && let Ok(found) = rx.try_recv()
            {
                let new_query = self.searched.as_ref().is_none_or(|s| s.0 != k.0 || s.1 != k.1);
                self.results = found;
                self.searched = Some(k.clone());
                self.searching = None;
                if new_query {
                    self.sel = 0;
                    set_scroll_offset(ui, "history", Vec2::ZERO);
                    self.reveal = true;
                }
            }
            let in_flight = self.searching.as_ref().is_some_and(|(k, _)| *k == key);
            if self.searched.as_ref() != Some(&key) && !in_flight {
                let due = self.typed_at + 0.12;
                if now >= due {
                    let (tx, rx) = channel();
                    let waker = ui.ctx.waker.clone();
                    let (query, fuzzy) = (key.0.clone(), key.1);
                    std::thread::spawn(move || {
                        let found = match klistra_core::ipc::send(&klistra_core::ipc::Request::Search { query, limit: 500, fuzzy }) {
                            Ok(klistra_core::ipc::Reply::Clips { clips }) => clips,
                            _ => Vec::new(),
                        };
                        if tx.send(found).is_ok()
                            && let Some(w) = waker
                        {
                            w.wake();
                        }
                    });
                    self.searching = Some((key, rx));
                } else {
                    ui.ctx.request_repaint_at(due);
                }
            }
        } else {
            self.searched = None;
            self.searching = None;
            self.results.clear();
        }
        let remote = remote && self.searched.is_some();
        let results = std::mem::take(&mut self.results);
        let clips = cx.clips;
        let pool: &[klistra_core::Clip] = if remote { &results } else { clips };
        let items = self.items(cx, pool, remote);
        let n = items.len();
        let row_h = rows::height(cx.cfg);
        let stride = row_h + ui.spacing;
        let view = ui.available_height();
        let per_page = (view / stride).floor().max(1.0) as usize;
        let bar_h = if self.marked.is_empty() { 0.0 } else { 34.0 };
        let view = view - bar_h;
        // From the bottom up the newest clip (index 0) is the last row shown:
        // Up goes to older clips, and Home to the oldest at the top.
        let up = cx.cfg.ui.newest_at_bottom;
        let row_of = |i: usize| if up { n.saturating_sub(1).saturating_sub(i) } else { i };
        let mut nav = cx.nav;
        if up {
            nav.rows = -nav.rows;
            nav.page = -nav.page;
            std::mem::swap(&mut nav.home, &mut nav.end);
        }
        // Too few clips to fill the view: they sit at its bottom.
        let lead = if up { (view - (n as f32 * stride - ui.spacing)).max(0.0) } else { 0.0 };
        let before = self.sel.min(n.saturating_sub(1));
        if move_selection(&mut self.sel, n, &nav, per_page, 1) || nav.moved() || std::mem::take(&mut self.reveal) {
            self.sel = self.sel.min(n.saturating_sub(1));
            keep_visible(ui, "history", row_of(self.sel), stride, view - lead);
        }
        self.sel = self.sel.min(n.saturating_sub(1));
        // Up/Down without Shift starts over with one row.
        if nav.moved() && !nav.extend {
            self.marked.clear();
        }
        // Shift+Up/Down picks the rows passed over; going back drops them again.
        if nav.extend && self.sel != before {
            let clip_id = |k: usize| match items.get(k) {
                Some(Item::Clip(ci)) => Some(pool[*ci].id),
                _ => None,
            };
            let (from, to) = (clip_id(before), clip_id(self.sel));
            if let Some(f) = from
                && !self.marked.contains(&f)
            {
                self.marked.push(f);
            }
            if let Some(t) = to {
                if self.marked.contains(&t) {
                    if let Some(f) = from {
                        self.marked.retain(|m| *m != f);
                    }
                } else {
                    self.marked.push(t);
                }
            }
        }
        if (nav.enter || nav.formats || nav.copy_only) && !self.marked.is_empty() {
            self.activate_marked(cx, pool, nav.formats);
        } else if (nav.enter || nav.formats || nav.copy_only) && n > 0 {
            self.activate(cx, pool, items[self.sel], nav.formats);
        }
        if let Some(Item::Clip(i)) = items.get(self.sel).copied() {
            let c = &pool[i];
            if nav.delete {
                let ids = self.delete_targets(c.id);
                cx.actions.push(Action::Delete(ids, !nav.delete_now));
            }
            if nav.pin && c.secret.is_none() {
                cx.actions.push(Action::Pin(c.id, !c.pinned));
            }
            if nav.edit && c.text().is_some() && c.secret.is_none() && let Some(t) = super::full_text(c, cx.offline) {
                cx.actions.push(Action::Edit(c.id, t));
            }
        }

        if n == 0 && self.searching.is_some() {
            // Not "No matches" before the search has answered.
            self.results = results;
            return;
        }
        if n == 0 {
            if cx.query.is_empty() {
                style::empty(ui, tr("Nothing copied yet"), tr("Copy some text or an image and it shows up here."));
            } else {
                style::empty(ui, tr("No matches"), tr("Try fewer letters, or turn on fuzzy search in the settings."));
            }
            self.results = results;
            return;
        }

        let mut clicked = None;
        let mut menu: Option<(u64, Response)> = None;
        let m = ui.ctx.input.modifiers;
        let marking = m.ctrl || m.command;
        if lead > 0.0 {
            ui.space(lead);
        }
        ScrollArea::new().id("history").gutter(12.0).height(view - lead).fade(8.0, 12.0).show_rows(ui, row_h, n, |ui, range| {
            for d in range {
                let i = row_of(d);
                let selected = i == self.sel;
                match items[i] {
                    Item::Clip(ci) => {
                        let clip = &pool[ci];
                        let mark = self.marked.iter().position(|m| *m == clip.id).map(|k| k + 1);
                        let ev = clip_row(ui, cx.cfg, cx.images, cx.data_dir, clip, mark, selected, false);
                        if ev.hovered && ui.ctx.input.delta != Vec2::ZERO {
                            self.sel = i;
                        }
                        if ev.clicked && marking {
                            self.sel = i;
                            self.toggle_mark(clip.id);
                        } else if ev.clicked {
                            clicked = Some(i);
                        }
                        if ev.pin {
                            cx.actions.push(Action::Pin(clip.id, !clip.pinned));
                        }
                        if ev.delete {
                            let ids = self.delete_targets(clip.id);
                            cx.actions.push(Action::Delete(ids, !ui.ctx.input.modifiers.shift));
                        }
                        if self.menu.track(clip.id, &ev) {
                            menu = Some((clip.id, ev.resp));
                        }
                    }
                    Item::Template(ti) => {
                        let t = &cx.cfg.plugins.templates.items[ti];
                        if template_row(ui, &t.name, &t.body, selected, row_h) {
                            clicked = Some(i);
                        }
                    }
                }
            }
        });
        if let Some(i) = clicked {
            self.sel = i;
            let on_marked = matches!(items[i], Item::Clip(ci) if self.marked.contains(&pool[ci].id));
            if on_marked {
                self.activate_marked(cx, pool, m.shift);
            } else {
                self.activate(cx, pool, items[i], m.shift);
            }
        }
        if !self.marked.is_empty() {
            self.selection_bar(ui, bar_h);
        }
        if let Some((cid, resp)) = menu {
            let clip = pool.iter().find(|c| c.id == cid).cloned();
            let ids = self.delete_targets(cid);
            self.menu.show(ui, cx, &resp, clip.as_ref(), ids, false);
        }
        self.results = results;
    }

    fn clear_selection(&mut self) -> bool {
        !std::mem::take(&mut self.marked).is_empty()
    }

    fn reset(&mut self, ctx: &mut Context) {
        self.menu.reset(ctx);
        self.marked.clear();
        self.sel = 0;
        self.reveal = true;
    }

    fn menu_open(&self, ctx: &Context) -> bool {
        self.menu.is_open(ctx)
    }

    fn close_menu(&mut self, ctx: &mut Context) {
        self.menu.close(ctx);
    }

    fn settings(&mut self, ui: &mut Ui, cfg: &mut Config) -> bool {
        let h = &mut cfg.plugins.history;
        let mut changed = false;
        style::row(ui, tr("Image thumbnails"), |ui| changed |= ui.add(Toggle::new(&mut h.thumbnails)).changed());
        style::row(ui, tr("Fuzzy search"), |ui| changed |= ui.add(Toggle::new(&mut h.fuzzy_search)).changed());
        style::row(ui, tr("Templates in search results"), |ui| changed |= ui.add(Toggle::new(&mut h.include_templates)).changed());
        let mut lines = h.preview_lines as i32;
        style::row(ui, tr("Preview lines"), |ui| {
            if style::stepper(ui, &mut lines, 1..=4).changed() {
                changed = true;
            }
        });
        h.preview_lines = lines as u8;
        // What each row shows besides the clip.
        let u = &mut cfg.ui;
        style::row(ui, tr("Show the app a clip came from"), |ui| changed |= ui.add(Toggle::new(&mut u.show_source_app)).changed());
        style::row(ui, tr("Show how long ago"), |ui| changed |= ui.add(Toggle::new(&mut u.show_times)).changed());
        style::row(ui, tr("Show how often a clip was pasted"), |ui| changed |= ui.add(Toggle::new(&mut u.show_use_count)).changed());
        changed
    }
}

/// A template shown among the clips.
fn template_row(ui: &mut Ui, name: &str, body: &str, selected: bool, h: f32) -> bool {
    let w = ui.available_width();
    let r = ui.alloc(vec2(w, h));
    let id = ui.make_id(("tpl-row", name));
    let resp = ui.interact(id, r, Sense::Click);
    style::row_fill(ui, r, selected, resp.hovered);
    let x = r.min.x + 12.0;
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
