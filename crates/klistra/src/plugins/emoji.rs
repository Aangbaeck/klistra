//! Emoji: a grid searchable in the languages chosen in the settings, with
//! recently used ones first and an optional skin tone.

use klistra_core::config::{Config, SkinTone};
use rust_glass::prelude::*;
use rust_glass::widgets::scroll::{scroll_offset, set_scroll_offset};

use super::{Cx, Plugin, move_selection};
use crate::emoji::{self, EmojiData, GROUPS};
use crate::style;
use crate::i18n::{tr, trf};
use klistra_core::search;

#[derive(Clone, Copy)]
enum Line {
    Header(usize),
    /// Range in `shown`.
    Cells(usize, usize),
}

#[derive(Default)]
pub struct EmojiPlugin {
    data: Option<EmojiData>,
    loaded_for: Vec<String>,
    sel: usize,
    available: Option<Vec<String>>,
    /// Text in the language search field of the settings.
    lang_query: String,
}

const RECENT: usize = usize::MAX;

impl EmojiPlugin {
    fn ensure_data(&mut self, langs: &[String]) {
        if self.data.is_none() || self.loaded_for != langs {
            self.data = Some(EmojiData::load(langs));
            self.loaded_for = langs.to_vec();
        }
    }
}

impl Plugin for EmojiPlugin {
    fn id(&self) -> &'static str {
        "emoji"
    }
    fn title(&self) -> &'static str {
        tr("Emoji")
    }
    fn description(&self) -> &'static str {
        tr("Pastes the emoji character. Search uses Unicode CLDR names in the languages you choose.")
    }
    fn hint(&self) -> &'static str {
        tr("Search emoji")
    }
    fn tab_label(&self) -> &'static str {
        "😊"
    }
    fn grid(&self) -> bool {
        true
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if cx.query_changed {
            // Results start at the top, also after a jump to a group.
            self.sel = 0;
            set_scroll_offset(ui, "emoji", Vec2::ZERO);
        }
        let ecfg = cx.cfg.plugins.emoji.clone();
        let words = search::words(cx.query);
        let fuzzy = cx.cfg.plugins.history.fuzzy_search;
        self.ensure_data(&ecfg.languages);
        let data = self.data.as_ref().unwrap();
        // Indexes into data.list; groups as they come, or by score when searching.
        let mut shown: Vec<usize> = Vec::new();
        let mut lines: Vec<Line> = Vec::new();
        let cell = ecfg.cell_size.clamp(30.0, 72.0);
        // The scroll area keeps 12 pt on the right for its bar.
        let w = ui.available_width() - 12.0;
        let cols = ((w / cell).floor() as usize).max(4);
        let push_cells = |shown: &mut Vec<usize>, lines: &mut Vec<Line>, items: Vec<usize>| {
            let start = shown.len();
            shown.extend(items);
            let mut i = start;
            while i < shown.len() {
                let e = (i + cols).min(shown.len());
                lines.push(Line::Cells(i, e));
                i = e;
            }
        };
        if words.is_empty() {
            if ecfg.recents && !ecfg.recent.is_empty() {
                let rec: Vec<usize> = ecfg.recent.iter().filter_map(|r| data.list.iter().position(|e| &e.ch == r)).collect();
                if !rec.is_empty() {
                    lines.push(Line::Header(RECENT));
                    push_cells(&mut shown, &mut lines, rec);
                }
            }
            for g in 0..GROUPS.len() {
                let items: Vec<usize> = data.list.iter().enumerate().filter(|(_, e)| e.group == g).map(|(i, _)| i).collect();
                if items.is_empty() {
                    continue;
                }
                lines.push(Line::Header(g));
                push_cells(&mut shown, &mut lines, items);
            }
        } else {
            let mut scored: Vec<(i32, usize)> = data.list.iter().enumerate().filter_map(|(i, e)| search::score(&e.search, &words, fuzzy).map(|s| (s, i))).collect();
            search::prefer_exact(&mut scored, &words);
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            push_cells(&mut shown, &mut lines, scored.into_iter().map(|s| s.1).collect());
        }
        let n = shown.len();

        // Keyboard: arrows move in the grid; Enter pastes.
        let nav = cx.nav;
        let before = self.sel;
        move_selection(&mut self.sel, n, &nav, cols * 5, cols);
        let line_of = |sel: usize| lines.iter().position(|l| matches!(l, Line::Cells(a, b) if sel >= *a && sel < *b)).unwrap_or(0);
        let stride = cell + ui.spacing;

        // Jump bar: one emoji per group, in a bar of its own, the group in
        // view marked.
        if words.is_empty() {
            let bar_h = 36.0;
            let r = ui.alloc(vec2(w, bar_h));
            let dark = ui.ctx.theme.dark;
            ui.painter().fill(r, Corner::Capsule, if dark { Color::white(0.06) } else { Color::black(0.05) });
            let off = scroll_offset(ui, "emoji").y;
            let current = lines
                .iter()
                .enumerate()
                .filter_map(|(li, l)| match l {
                    Line::Header(g) if *g != RECENT && li as f32 * stride <= off + stride * 0.5 => Some(*g),
                    _ => None,
                })
                .last();
            let bw = w / GROUPS.len() as f32;
            for (g, (name, ch)) in GROUPS.iter().enumerate() {
                let br = Rect::from_min_size(vec2(r.min.x + bw * g as f32, r.min.y), vec2(bw, bar_h));
                let resp = ui.interact(ui.make_id(("jump", g)), br, Sense::Click);
                let on = current == Some(g);
                if on || resp.hovered {
                    let f = if on { ui.ctx.theme.accent.alpha(if dark { 0.30 } else { 0.18 }) } else { ui.surface.fill() };
                    ui.painter().fill(br.shrink(3.0), Corner::Capsule, f);
                }
                let l = ui.layout_text(ch, &TextStyle::new(17.0).emoji());
                ui.painter().text_centered(br, &l, Color::WHITE.alpha(if on || resp.hovered { 1.0 } else { 0.75 }), 1.0);
                if resp.hovered {
                    tooltip(ui.ctx, resp.id, br, tr(name));
                }
                if resp.clicked
                    && let Some(li) = lines.iter().position(|l| matches!(l, Line::Header(x) if *x == g))
                {
                    let o = scroll_offset(ui, "emoji");
                    set_scroll_offset(ui, "emoji", vec2(o.x, li as f32 * stride));
                    if let Some(Line::Cells(a, _)) = lines.get(li + 1) {
                        self.sel = *a;
                    }
                }
            }
            ui.space(4.0);
        }

        let footer = 30.0;
        let view = ui.available_height() - footer;
        if before != self.sel || nav.moved() {
            super::keep_visible(ui, "emoji", line_of(self.sel), stride, view);
        }
        let mut pick = (nav.enter || nav.copy_only).then_some(self.sel).filter(|_| n > 0);
        if n == 0 {
            style::empty(ui, tr("No emoji found"), tr("Search covers the languages chosen in Settings → Emoji."));
            return;
        }
        let sel = self.sel;
        let mut hover_sel = None;
        ScrollArea::new().id("emoji").gutter(12.0).height(view).fade(6.0, 10.0).show_rows(ui, cell, lines.len(), |ui, range| {
            for li in range {
                let r = ui.alloc(vec2(w, cell));
                match lines[li] {
                    Line::Header(g) => {
                        let name = if g == RECENT { tr("Recently used") } else { tr(GROUPS[g].0) };
                        let l = ui.layout_text(name, &TextStyle::new(ui.ctx.theme.caption).weight(Weight::Semibold));
                        let c = ui.surface.secondary();
                        ui.painter().text(vec2(r.min.x + 6.0, r.max.y - l.size.y - 6.0), &l, c);
                    }
                    Line::Cells(a, b) => {
                        for (k, idx) in (a..b).enumerate() {
                            let cr = Rect::from_min_size(vec2(r.min.x + k as f32 * cell, r.min.y), vec2(cell, cell));
                            let e = &data.list[shown[idx]];
                            let resp = ui.interact(ui.make_id(("e", idx, li)), cr, Sense::Click);
                            if resp.hovered && ui.ctx.input.delta != Vec2::ZERO {
                                hover_sel = Some(idx);
                            }
                            if idx == sel || resp.hovered {
                                style::row_fill(ui, cr.shrink(1.5), idx == sel, resp.hovered);
                            }
                            if resp.clicked {
                                pick = Some(idx);
                            }
                            let ch = emoji::with_tone(&e.ch, e.tone, ecfg.skin_tone);
                            let l = ui.layout_text(&ch, &TextStyle::new(cell * 0.6).emoji());
                            ui.painter().text_centered(cr, &l, Color::WHITE, 1.0);
                        }
                    }
                }
            }
        });
        if let Some(h) = hover_sel {
            self.sel = h;
        }
        // Name of the selected emoji.
        if let Some(&i) = shown.get(self.sel) {
            let e = &data.list[i];
            let big = ui.layout_text(&emoji::with_tone(&e.ch, e.tone, ecfg.skin_tone), &TextStyle::new(18.0).emoji());
            let l = ui.layout_text(&e.name, &TextStyle::new(ui.ctx.theme.caption));
            let r = ui.alloc(vec2(w, footer));
            let c = ui.surface.secondary();
            let mut p = ui.painter();
            p.text(vec2(r.min.x + 4.0, r.center().y - big.size.y * 0.5), &big, Color::WHITE);
            p.text(vec2(r.min.x + 12.0 + big.size.x, r.center().y - l.size.y * 0.5), &l, c);
        }
        if !data.missing.is_empty() {
            ui.caption(&trf("No keyword data for: {languages}", &[("languages", &data.missing.join(", "))]));
        }
        if let Some(i) = pick {
            self.sel = i;
            let e = &data.list[shown[i]];
            let ch = emoji::with_tone(&e.ch, e.tone, ecfg.skin_tone);
            let base = e.ch.clone();
            cx.paste_text(ch, 0);
            if ecfg.recents {
                let r = &mut cx.cfg.plugins.emoji.recent;
                r.retain(|x| *x != base);
                r.insert(0, base);
                r.truncate(ecfg.recent_max.max(1));
                *cx.dirty = true;
            }
        }
    }

    fn settings(&mut self, ui: &mut Ui, cfg: &mut Config) -> bool {
        let e = &mut cfg.plugins.emoji;
        let mut changed = false;
        ui.strong(tr("Search languages"));
        ui.caption(tr("Emoji are found by their names and keywords in every checked language. Names are shown in the first one."));
        let available = self.available.get_or_insert_with(emoji::available_languages).clone();
        // Chosen languages first, in their order, with buttons to move them.
        let mut order: Vec<String> = e.languages.iter().filter(|l| available.contains(l)).cloned().collect();
        let mut rest: Vec<String> = available.iter().filter(|l| !order.contains(l)).cloned().collect();
        rest.sort_by_key(|l| emoji::language_name(l).to_lowercase());
        let mut new_order = order.clone();
        for (i, lang) in order.iter().enumerate() {
            ui.scope_id(Id::new(("lang-on", lang.as_str())), |ui| {
                ui.horizontal(|ui| {
                    let mut on = true;
                    if ui.checkbox(&mut on, &format!("{}  ({lang})", emoji::language_name(lang))).changed() && !on {
                        new_order.retain(|l| l != lang);
                        changed = true;
                    }
                    if i > 0 && ui.add(Button::icon_only(Icon::ChevronUp).plain().small()).clicked() {
                        new_order.swap(i, i - 1);
                        changed = true;
                    }
                    if i + 1 < order.len() && ui.add(Button::icon_only(Icon::ChevronDown).plain().small()).clicked() {
                        new_order.swap(i, i + 1);
                        changed = true;
                    }
                });
            });
        }
        ui.space(4.0);
        let w = ui.available_width().min(360.0);
        ui.add(TextEdit::new(&mut self.lang_query).hint(tr("Search languages, such as tyska, german or de")).search().icon(Icon::Search).width(w));
        let q = self.lang_query.trim().to_lowercase();
        let searching = !q.is_empty();
        if searching {
            rest.retain(|l| emoji::language_matches(l, &q));
            if rest.is_empty() {
                ui.caption(tr("No other language matches."));
            }
        }
        let list = |ui: &mut Ui, rest: &mut Vec<String>, new_order: &mut Vec<String>, changed: &mut bool| {
            for lang in rest.drain(..) {
                ui.scope_id(Id::new(("lang-off", lang.as_str())), |ui| {
                    let mut on = false;
                    let label = format!("{}  ·  {}  ({lang})", emoji::language_name(&lang), emoji::language_name_sv(&lang));
                    if ui.checkbox(&mut on, &label).changed() && on {
                        new_order.push(lang.clone());
                        *changed = true;
                    }
                });
            }
        };
        // While searching, matches show directly; otherwise they fold away.
        if searching {
            list(ui, &mut rest, &mut new_order, &mut changed);
        } else {
            ui.collapsing(tr("More languages"), |ui| list(ui, &mut rest, &mut new_order, &mut changed));
        }
        order = new_order;
        if changed {
            e.languages = order;
        }
        ui.space(8.0);
        // A hand in each tone, in full colour; the bare tone marks draw as
        // pale squares. The chosen one sits on the accent.
        let labels = ["👋", "👋🏻", "👋🏼", "👋🏽", "👋🏾", "👋🏿"];
        let tips = [tr("No skin tone (yellow)"), tr("Light"), tr("Medium-light"), tr("Medium"), tr("Medium-dark"), tr("Dark")];
        let tone = SkinTone::ALL.iter().position(|t| *t == e.skin_tone).unwrap_or(0);
        style::row(ui, tr("Skin tone"), |ui| {
            for (k, l) in labels.iter().enumerate() {
                let r = ui.alloc(vec2(36.0, 36.0));
                let resp = ui.interact(ui.make_id(("tone", k)), r, Sense::Click);
                if k == tone {
                    let a = ui.ctx.theme.accent;
                    ui.painter().fill(r, Corner::Radius(10.0), a.alpha(0.22));
                    ui.painter().stroke(r, Corner::Radius(10.0), 2.0, a);
                } else if resp.hovered {
                    let f = ui.surface.fill();
                    ui.painter().fill(r, Corner::Radius(10.0), f);
                }
                let t = ui.layout_text(l, &TextStyle::new(20.0).emoji());
                ui.painter().text_centered(r, &t, Color::WHITE, 1.0);
                if resp.hovered {
                    tooltip(ui.ctx, resp.id, r, tips[k]);
                }
                if resp.clicked {
                    e.skin_tone = SkinTone::ALL[k];
                    changed = true;
                }
            }
        });
        style::row(ui, tr("Cell size"), |ui| {
            changed |= ui.add(Slider::new(&mut e.cell_size, 30.0..=72.0).step(2.0).width(160.0)).changed();
            let st = TextStyle::new(ui.ctx.theme.body).weight(Weight::Medium);
            let l = ui.layout_text(&format!("{:.0} pt", e.cell_size), &st);
            let r = ui.alloc(vec2(52.0, ui.ctx.theme.control_height));
            let c = ui.surface.text();
            ui.painter().text(vec2(r.max.x - l.size.x, r.center().y - l.size.y * 0.5), &l, c);
        });
        cell_preview(ui, e.cell_size, e.skin_tone);
        style::row(ui, tr("Show recently used first"), |ui| changed |= ui.add(Toggle::new(&mut e.recents)).changed());
        let mut max = e.recent_max as i32;
        style::row(ui, tr("Recent emoji kept"), |ui| changed |= style::stepper(ui, &mut max, 4..=64).changed());
        e.recent_max = max as usize;
        if !e.recent.is_empty() && ui.add(Button::new(tr("Forget recent emoji")).plain()).clicked() {
            e.recent.clear();
            changed = true;
        }
        changed
    }
}

/// A row of emoji at the chosen cell size, as the grid in the popup draws them.
fn cell_preview(ui: &mut Ui, cell: f32, tone: SkinTone) {
    let cell = cell.clamp(30.0, 72.0);
    let samples = [("😀", false), ("👋", true), ("🐻", false), ("🍔", false), ("🚗", false), ("⚽", false), ("💡", false), ("❤️", false), ("🎉", false), ("👍", true)];
    let w = ui.available_width();
    let n = ((w - 40.0) / cell).floor().clamp(1.0, samples.len() as f32) as usize;
    let r = ui.alloc(vec2(w, cell + 12.0));
    let x0 = r.min.x + 40.0;
    let line = ui.surface.separator();
    for (i, (ch, toned)) in samples.iter().take(n).enumerate() {
        let cr = Rect::from_min_size(vec2(x0 + i as f32 * cell, r.min.y + 6.0), vec2(cell, cell));
        if i == 0 {
            style::row_fill(ui, cr.shrink(1.5), true, false);
        } else {
            ui.painter().stroke(cr.shrink(1.5), Corner::Radius(12.0), 1.0, line);
        }
        let l = ui.layout_text(&emoji::with_tone(ch, *toned, tone), &TextStyle::new(cell * 0.6).emoji());
        ui.painter().text_centered(cr, &l, Color::WHITE, 1.0);
    }
}
