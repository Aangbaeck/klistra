//! Templates: saved text with variables ({date}, {clipboard}, {cursor}, …).

use klipp_core::config::Config;
use klipp_core::templates::{self, Template};
use rust_glass::prelude::*;

use super::{Action, Cx, Plugin, keep_visible, move_selection};
use crate::{search, style};

#[derive(Default)]
pub struct Templates {
    sel: usize,
}

impl Plugin for Templates {
    fn id(&self) -> &'static str {
        "templates"
    }
    fn title(&self) -> &'static str {
        "Templates"
    }
    fn icon(&self) -> Icon {
        Icon::Layers
    }
    fn description(&self) -> &'static str {
        "Saved text with variables. Also found from the clipboard tab by typing the prefix."
    }
    fn hint(&self) -> &'static str {
        "Search templates"
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if cx.query_changed {
            self.sel = 0;
        }
        let prefix = cx.cfg.plugins.templates.prefix.clone();
        let q = cx.query.trim_start();
        let q = if !prefix.is_empty() { q.strip_prefix(prefix.as_str()).unwrap_or(q) } else { q };
        let words = search::words(q);
        let fuzzy = cx.cfg.plugins.history.fuzzy_search;
        let list: Vec<usize> = cx
            .cfg
            .plugins
            .templates
            .items
            .iter()
            .enumerate()
            .filter(|(_, t)| words.is_empty() || search::score(&format!("{} {} {}", t.name, t.keyword, t.body).to_lowercase(), &words, fuzzy).is_some())
            .map(|(i, _)| i)
            .collect();
        let n = list.len();
        let h = 64.0;
        let stride = h + ui.spacing;
        let view = ui.available_height();
        let nav = cx.nav;
        if move_selection(&mut self.sel, n, &nav, (view / stride) as usize, 1) {
            keep_visible(ui, "templates", self.sel, stride, view);
        }
        let mut pick = nav.digit.filter(|d| *d < n).or((nav.enter || nav.formats || nav.copy_only).then_some(self.sel).filter(|_| n > 0));
        if n == 0 {
            style::empty(ui, "No templates", "Add templates in Settings → Plugins → Templates.");
            return;
        }
        let clip = cx.latest_text();
        let quick = cx.cfg.plugins.history.quick_keys;
        let items = &cx.cfg.plugins.templates.items;
        ScrollArea::new().id("templates").fade(8.0, 12.0).show_rows(ui, h, n, |ui, range| {
            for i in range {
                let t = &items[list[i]];
                let w = ui.available_width();
                let r = ui.alloc(vec2(w, h));
                let resp = ui.interact(ui.make_id(("tpl", list[i])), r, Sense::Click);
                style::row_fill(ui, r, i == self.sel, resp.hovered);
                if resp.clicked {
                    pick = Some(i);
                }
                let mut x = r.min.x + 12.0;
                if quick && i < 9 {
                    style::badge(ui, vec2(x + 9.0, r.min.y + 20.0), &(i + 1).to_string());
                    x += 26.0;
                }
                let body = ui.ctx.theme.body;
                let name = ui.layout_text(&t.name, &TextStyle::new(body).weight(Weight::Semibold));
                let chars = ((r.max.x - x - 16.0) / (body * 0.56)).max(8.0) as usize;
                let preview = templates::expand(&t.body, &clip).text;
                let prev = ui.layout_text(&style::clamp_text(&preview, 1, chars), &TextStyle::new(ui.ctx.theme.caption));
                let kw = (!t.keyword.is_empty()).then(|| ui.layout_text(&format!("{}{}", prefix, t.keyword), &TextStyle::new(ui.ctx.theme.caption).mono()));
                let (fg, sec, acc) = (ui.surface.text(), ui.surface.secondary(), ui.ctx.theme.accent);
                let mut p = ui.painter();
                p.text(vec2(x, r.min.y + 11.0), &name, fg);
                p.text(vec2(x, r.min.y + 17.0 + name.size.y), &prev, sec);
                if let Some(kw) = kw {
                    p.text(vec2(r.max.x - 14.0 - kw.size.x, r.min.y + 12.0), &kw, acc);
                }
            }
        });
        if let Some(i) = pick {
            self.sel = i;
            let e = templates::expand(&cx.cfg.plugins.templates.items[list[i]].body, &clip);
            if nav.formats {
                cx.actions.push(Action::Formats { text: e.text, clip: None });
            } else {
                cx.paste_text(e.text, e.cursor_back);
            }
        }
    }

    fn settings(&mut self, ui: &mut Ui, cfg: &mut Config) -> bool {
        let t = &mut cfg.plugins.templates;
        let mut changed = false;
        Row { icon: None, title: "Search prefix" }.show(ui, |ui| {
            changed |= ui.add(TextEdit::new(&mut t.prefix).width(70.0)).changed();
        });
        ui.caption("Variables: {date}, {time}, {datetime}, {date:%A %e %B}, {week}, {weekday}, {clipboard}, {cursor}. {{ and }} for braces.");
        let mut remove = None;
        for (i, tpl) in t.items.iter_mut().enumerate() {
            ui.scope_id(Id::new(("tpl-edit", i)), |ui| {
                ui.card(|ui| {
                    ui.horizontal(|ui| {
                        changed |= ui.add(TextEdit::new(&mut tpl.name).hint("Name").width(170.0)).changed();
                        changed |= ui.add(TextEdit::new(&mut tpl.keyword).hint("Keyword").width(90.0)).changed();
                        if ui.icon_button(Icon::Trash).tip(ui, "Delete template").clicked() {
                            remove = Some(i);
                        }
                    });
                    let w = ui.available_width();
                    changed |= ui.add(TextEdit::new(&mut tpl.body).hint("Text").rows(3).width(w)).changed();
                });
            });
        }
        if let Some(i) = remove {
            t.items.remove(i);
            changed = true;
        }
        ui.horizontal(|ui| {
            if ui.add(Button::new("Add template").icon(Icon::Plus)).clicked() {
                t.items.push(Template { name: "New template".into(), body: String::new(), keyword: String::new() });
                changed = true;
            }
            if ui.add(Button::new("Restore examples").plain()).clicked() {
                for d in templates::defaults() {
                    if !t.items.iter().any(|x| x.name == d.name) {
                        t.items.push(d);
                    }
                }
                changed = true;
            }
        });
        changed
    }
}
