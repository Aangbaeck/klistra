//! Favorites: pinned clips, never pruned. Drag to reorder.

use klistra_core::config::Config;
use klistra_core::ipc::Content;
use rust_glass::prelude::*;
use rust_glass::widgets::scroll::set_scroll_offset;

use super::rows::{self, ClipMenu, clip_row};
use super::{Action, Cx, Plugin, keep_visible, move_selection};
use crate::style;
use crate::i18n::tr;
use klistra_core::search;

#[derive(Default)]
pub struct Favorites {
    sel: usize,
    menu: ClipMenu,
}

impl Plugin for Favorites {
    fn id(&self) -> &'static str {
        "favorites"
    }
    fn title(&self) -> &'static str {
        tr("Favorites")
    }
    fn description(&self) -> &'static str {
        tr("Pinned clips. They are never removed and can be reordered by dragging.")
    }
    fn hint(&self) -> &'static str {
        tr("Search favorites")
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if cx.query_changed {
            self.sel = 0;
            set_scroll_offset(ui, "favorites", Vec2::ZERO);
        }
        let words = search::words(cx.query);
        let fuzzy = cx.cfg.plugins.history.fuzzy_search;
        let pinned: Vec<usize> = cx
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| c.pinned && (words.is_empty() || search::score(&c.search_text().to_lowercase(), &words, fuzzy).is_some()))
            .map(|(i, _)| i)
            .collect();
        let n = pinned.len();
        let nav = cx.nav;
        let row_h = rows::height(cx.cfg);
        let stride = row_h + ui.spacing;
        let view = ui.available_height();
        let per_page = (view / stride).floor().max(1.0) as usize;
        if move_selection(&mut self.sel, n, &nav, per_page, 1) || nav.moved() {
            keep_visible(ui, "favorites", self.sel, stride, view);
        }
        self.sel = self.sel.min(n.saturating_sub(1));
        let pick = (nav.enter || nav.formats || nav.copy_only).then_some(self.sel).filter(|_| n > 0);
        if let Some(i) = pick {
            let c = &cx.clips[pinned[i]];
            match super::full_text(c, cx.offline) {
                _ if nav.formats && c.is_image() => cx.actions.push(Action::ImageFormats(Box::new(c.clone()))),
                Some(t) if nav.formats => cx.actions.push(Action::Formats { text: t, clip: Some(c.id), secret: false }),
                _ => cx.actions.push(Action::Paste { content: Content::Clip { id: c.id }, clip: Some(c.id), paste: !nav.copy_only, cursor_back: 0 }),
            }
        }
        if let Some(&i) = pinned.get(self.sel) {
            let c = &cx.clips[i];
            // Del (like Ctrl+P) takes the clip out of the favorites; it stays in the history.
            if nav.delete || nav.pin {
                cx.actions.push(Action::Pin(c.id, false));
            }
            if nav.edit
                && c.text().is_some()
                && c.secret.is_none()
                && let Some(t) = super::full_text(c, cx.offline)
            {
                cx.actions.push(Action::Edit(c.id, t));
            }
        }
        if n == 0 {
            style::empty(ui, tr("No favorites"), tr("Star a clip with Ctrl+P or the star on its row."));
            return;
        }
        let mut ids: Vec<u64> = pinned.iter().map(|i| cx.clips[*i].id).collect();
        let before = ids.clone();
        let mut clicked = None;
        let mut unpin = None;
        let mut hovered = None;
        let mut menu: Option<(u64, Response)> = None;
        let sel = self.sel;
        let menu_state = &mut self.menu;
        let (cfg, images, data_dir, clips) = (&*cx.cfg, &mut *cx.images, cx.data_dir, cx.clips);
        let mut reordered = false;
        ScrollArea::new().id("favorites").gutter(12.0).fade(8.0, 12.0).show(ui, |ui| {
            reordered = ui.reorder("fav-order", &mut ids, |ui, id| {
                let Some(clip) = clips.iter().find(|c| c.id == *id) else { return };
                let pos = before.iter().position(|b| b == id).unwrap_or(0);
                let ev = clip_row(ui, cfg, images, data_dir, clip, None, pos == sel, true);
                // The row under a moving pointer is selected, as in the clipboard tab.
                if ev.hovered && ui.ctx.input.delta != Vec2::ZERO {
                    hovered = Some(pos);
                }
                if ev.clicked {
                    clicked = Some(pos);
                }
                if ev.pin || ev.delete {
                    unpin = Some(clip.id);
                }
                if menu_state.track(clip.id, &ev) {
                    menu = Some((clip.id, ev.resp));
                }
            });
        });
        if reordered && words.is_empty() {
            cx.actions.push(Action::Reorder(ids.clone()));
        }
        if let Some(pos) = hovered {
            self.sel = pos;
        }
        if let Some(pos) = clicked {
            self.sel = pos;
            let c = &cx.clips[pinned[pos]];
            cx.actions.push(Action::Paste { content: Content::Clip { id: c.id }, clip: Some(c.id), paste: true, cursor_back: 0 });
        }
        if let Some(id) = unpin {
            cx.actions.push(Action::Pin(id, false));
        }
        if let Some((cid, resp)) = menu {
            let clip = cx.clips.iter().find(|c| c.id == cid).cloned();
            self.menu.show(ui, cx, &resp, clip.as_ref(), vec![cid], true);
        }
    }

    fn reset(&mut self, ctx: &mut Context) {
        self.menu.reset(ctx);
    }

    fn menu_open(&self, ctx: &Context) -> bool {
        self.menu.is_open(ctx)
    }

    fn close_menu(&mut self, ctx: &mut Context) {
        self.menu.close(ctx);
    }

    fn settings(&mut self, ui: &mut Ui, cfg: &mut Config) -> bool {
        let mut changed = false;
        style::row(ui, tr("Also show them in the clipboard tab"), |ui| changed |= ui.add(Toggle::new(&mut cfg.plugins.favorites.show_in_history)).changed());
        changed
    }
}
