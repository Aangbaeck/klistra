//! Tabs of characters to paste: symbols, kaomoji, classic emoticons and
//! Chinese/Japanese characters. One plugin type, four data tables; each tab
//! is off until chosen in the setup guide or the settings.

use klistra_core::config::Config;
use klistra_core::search;
use rust_glass::prelude::*;

use super::chars_data::{self, Entry};
use super::{Cx, Plugin, keep_visible, move_selection};
use crate::style;
use crate::i18n::tr;

/// Cells the size of a character, or wider cells for strings.
#[derive(Clone, Copy)]
enum Cells {
    Square,
    /// Smallest cell width, in pt.
    Wide(f32),
}

pub struct Chars {
    id: &'static str,
    title: &'static str,
    label: &'static str,
    about: &'static str,
    hint: &'static str,
    cells: Cells,
    data: &'static [Entry],
    sel: usize,
}

impl Chars {
    pub fn symbols() -> Chars {
        Chars { id: "symbols", title: "Symbols", label: "→ ©", about: "Arrows, math, currency, quotes and dashes, ©®™, Greek letters, shapes and superscripts.", hint: "Search symbols  ·  arrow, euro, dash…", cells: Cells::Square, data: chars_data::SYMBOLS, sel: 0 }
    }
    pub fn kaomoji() -> Chars {
        Chars { id: "kaomoji", title: "Kaomoji", label: "(◕‿◕)", about: "Japanese text faces: (＾▽＾) ¯\\_(ツ)_/¯ (╯°□°)╯︵ ┻━┻, by mood.", hint: "Search kaomoji  ·  happy, shrug, cat…", cells: Cells::Wide(190.0), data: chars_data::KAOMOJI, sel: 0 }
    }
    pub fn emoticons() -> Chars {
        Chars { id: "emoticons", title: "Emoticons", label: ":-)", about: "Classic text emoticons: :-) ;-) :D <3", hint: "Search emoticons", cells: Cells::Wide(84.0), data: chars_data::EMOTICONS, sel: 0 }
    }
    pub fn cjk() -> Chars {
        Chars { id: "cjk", title: "Chinese/Japanese", label: "字", about: "CJK punctuation, hiragana, katakana and common characters, searchable by pinyin, rōmaji or meaning.", hint: "Search  ·  pinyin, rōmaji or meaning", cells: Cells::Square, data: chars_data::CJK, sel: 0 }
    }
}

enum Line {
    Header(&'static str),
    Cells(usize, usize),
}

impl Plugin for Chars {
    fn id(&self) -> &'static str {
        self.id
    }
    fn title(&self) -> &'static str {
        tr(self.title)
    }
    fn description(&self) -> &'static str {
        tr(self.about)
    }
    fn hint(&self) -> &'static str {
        tr(self.hint)
    }
    fn tab_label(&self) -> &'static str {
        self.label
    }
    fn grid(&self) -> bool {
        true
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if cx.query_changed {
            self.sel = 0;
            rust_glass::widgets::scroll::set_scroll_offset(ui, self.id, Vec2::ZERO);
        }
        let words = search::words(cx.query);
        let fuzzy = cx.cfg.plugins.history.fuzzy_search;
        // The scroll area keeps 12 pt on the right for its bar.
        let w = ui.available_width() - 12.0;
        let (cols, cell) = match self.cells {
            Cells::Square => {
                let c = 46.0;
                let cols = ((w / c).floor() as usize).max(4);
                (cols, vec2(w / cols as f32, c))
            }
            Cells::Wide(min) => {
                let cols = ((w / min).floor() as usize).max(1);
                (cols, vec2(w / cols as f32, 44.0))
            }
        };
        let mut shown: Vec<usize> = Vec::new();
        let mut lines: Vec<Line> = Vec::new();
        let push = |shown: &mut Vec<usize>, lines: &mut Vec<Line>, items: Vec<usize>| {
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
            let mut cats: Vec<&'static str> = Vec::new();
            for e in self.data {
                if !cats.contains(&e.0) {
                    cats.push(e.0);
                }
            }
            for c in cats {
                lines.push(Line::Header(c));
                push(&mut shown, &mut lines, self.data.iter().enumerate().filter(|(_, e)| e.0 == c).map(|(i, _)| i).collect());
            }
        } else {
            let mut scored: Vec<(i32, usize)> = self
                .data
                .iter()
                .enumerate()
                .filter_map(|(i, e)| search::score(&format!("{} {} {}", e.1, e.2, e.0).to_lowercase(), &words, fuzzy).map(|s| (s, i)))
                .collect();
            search::prefer_exact(&mut scored, &words);
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            push(&mut shown, &mut lines, scored.into_iter().map(|s| s.1).collect());
        }
        let n = shown.len();
        let nav = cx.nav;
        let before = self.sel;
        move_selection(&mut self.sel, n, &nav, cols * 5, cols);
        let line_of = |sel: usize| lines.iter().position(|l| matches!(l, Line::Cells(a, b) if sel >= *a && sel < *b)).unwrap_or(0);
        let stride = cell.y + ui.spacing;
        let footer = 30.0;
        let view = ui.available_height() - footer;
        if before != self.sel || nav.moved() {
            keep_visible(ui, self.id, line_of(self.sel), stride, view);
        }
        if n == 0 {
            style::empty(ui, tr("Nothing found"), tr("Try another word, in English or Swedish."));
            return;
        }
        let mut pick = (nav.enter || nav.copy_only).then_some(self.sel);
        let sel = self.sel;
        let mut hover_sel = None;
        let data = self.data;
        let square = matches!(self.cells, Cells::Square);
        ScrollArea::new().id(self.id).gutter(12.0).height(view).fade(6.0, 10.0).show_rows(ui, cell.y, lines.len(), |ui, range| {
            for li in range {
                let r = ui.alloc(vec2(w, cell.y));
                match lines[li] {
                    Line::Header(name) => {
                        let l = ui.layout_text(tr(name), &TextStyle::new(ui.ctx.theme.caption).weight(Weight::Semibold));
                        let c = ui.surface.secondary();
                        ui.painter().text(vec2(r.min.x + 6.0, r.max.y - l.size.y - 6.0), &l, c);
                    }
                    Line::Cells(a, b) => {
                        for (k, idx) in (a..b).enumerate() {
                            let cr = Rect::from_min_size(vec2(r.min.x + k as f32 * cell.x, r.min.y), cell);
                            let e = &data[shown[idx]];
                            let resp = ui.interact(ui.make_id(("c", idx, li)), cr, Sense::Click);
                            if resp.hovered && ui.ctx.input.delta != Vec2::ZERO {
                                hover_sel = Some(idx);
                            }
                            if idx == sel || resp.hovered {
                                style::row_fill(ui, cr.shrink(1.5), idx == sel, resp.hovered);
                            }
                            if resp.clicked {
                                pick = Some(idx);
                            }
                            let size = if square { 22.0 } else { ui.ctx.theme.body + 1.0 };
                            // Multi-line kaomoji show their first line in the cell.
                            let text = e.1.lines().next().unwrap_or(e.1);
                            let l = ui.layout_text(text, &TextStyle::new(size));
                            let c = ui.surface.text();
                            ui.painter().text_centered(cr, &l, c, 1.0);
                            if resp.hovered && !e.2.is_empty() {
                                tooltip(ui.ctx, resp.id, cr, e.2);
                            }
                        }
                    }
                }
            }
        });
        if let Some(h) = hover_sel {
            self.sel = h;
        }
        // The selected item and its words.
        if let Some(&i) = shown.get(self.sel) {
            let e = &data[i];
            let words: String = e.2.split_whitespace().take(6).collect::<Vec<_>>().join(" ");
            ui.caption(&format!("{}   {}", e.1.lines().next().unwrap_or(e.1), words));
        }
        if let Some(i) = pick
            && let Some(&d) = shown.get(i)
        {
            self.sel = i;
            cx.paste_text(data[d].1.to_string(), 0);
        }
    }

    fn settings(&mut self, ui: &mut Ui, _cfg: &mut Config) -> bool {
        ui.caption(tr("Search in English or Swedish. Enter pastes, Ctrl+Enter only copies."));
        false
    }
}
