//! GIFs from Klipy (or another provider behind the same interface).
//! Searches run on a background thread after typing pauses.

use std::sync::mpsc::{Receiver, channel};

use klistra_core::config::{Config, GifPaste};
use klistra_core::ipc::Content;
use rust_glass::prelude::*;

use super::{Action, Cx, Plugin, keep_visible, move_selection};
use crate::gif_api::{self, Gif, Page};
use crate::style;
use crate::i18n::{tr, trf};
use crate::thumbs::{self, Source};

#[derive(Default)]
pub struct Gifs {
    sel: usize,
    query: String,
    typed_at: f64,
    gifs: Vec<Gif>,
    next: Option<String>,
    loading: Option<Receiver<(String, bool, Result<Page, String>)>>,
    error: Option<String>,
    started: bool,
    /// The file, its link and the words that found it; and whether to paste
    /// it (Ctrl+Enter only copies).
    downloading: Option<(Receiver<Result<(std::path::PathBuf, String, String), String>>, bool)>,
    /// Frame in which the tab was last drawn: a download finishing after the
    /// user went to another tab is not pasted.
    last_frame: u64,
}

impl Gifs {
    fn start(&mut self, cfg: &Config, query: String, more: bool, waker: Option<rust_glass::app::Waker>) {
        let provider = match gif_api::provider(&cfg.plugins.gifs) {
            Ok(p) => p,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let (tx, rx) = channel();
        let next = if more { self.next.clone() } else { None };
        std::thread::spawn(move || {
            let r = provider.search(&query, next.as_deref());
            let _ = tx.send((query, more, r));
            if let Some(w) = waker {
                w.wake();
            }
        });
        self.loading = Some(rx);
    }

    fn paste(&mut self, cx: &mut Cx, i: usize, waker: Option<rust_glass::app::Waker>) {
        let g = self.gifs[i].clone();
        // What was searched finds the GIF again in the history; trending ones
        // keep their title.
        let label = if self.query.trim().is_empty() { g.title.clone() } else { self.query.trim().to_string() };
        match cx.cfg.plugins.gifs.paste_as {
            GifPaste::Url => cx.paste_text(g.full, 0),
            GifPaste::File => {
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let _ = tx.send(thumbs::fetch(&g.full).map(|p| (p, g.full.clone(), label)));
                    if let Some(w) = waker {
                        w.wake();
                    }
                });
                self.downloading = Some((rx, !cx.nav.copy_only));
            }
        }
    }
}

impl Plugin for Gifs {
    fn id(&self) -> &'static str {
        "gifs"
    }
    fn title(&self) -> &'static str {
        tr("GIFs")
    }
    fn description(&self) -> &'static str {
        tr("Search GIFs through Klipy, GIPHY or a Tenor compatible service. Needs an API key.")
    }
    fn hint(&self) -> &'static str {
        tr("Search GIFs")
    }
    fn grid(&self) -> bool {
        true
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let waker = ui.ctx.waker.clone();
        let now = ui.ctx.time;
        if self.last_frame + 1 < ui.ctx.frame {
            // Back from another tab: a download from before is dropped.
            self.downloading = None;
        }
        self.last_frame = ui.ctx.frame;
        if cx.query_changed {
            self.typed_at = now;
        }
        // Search once typing has paused for 350 ms.
        if !self.started || (cx.query != self.query && now - self.typed_at > 0.35 && self.loading.is_none()) {
            self.started = true;
            self.query = cx.query.to_string();
            self.error = None;
            self.start(cx.cfg, self.query.clone(), false, waker.clone());
        } else if cx.query != self.query {
            ui.ctx.request_repaint();
        }
        if let Some(rx) = &self.loading
            && let Ok((q, more, r)) = rx.try_recv()
        {
            self.loading = None;
            match r {
                Ok(page) if q == self.query => {
                    if !more {
                        self.gifs.clear();
                        self.sel = 0;
                    }
                    self.gifs.extend(page.gifs);
                    self.next = page.next;
                }
                Ok(_) => {}
                Err(e) => self.error = Some(e),
            }
        }
        if let Some((rx, paste)) = &self.downloading
            && let Ok(r) = rx.try_recv()
        {
            let paste = *paste;
            self.downloading = None;
            match r {
                Ok((path, url, label)) => cx.actions.push(Action::Paste {
                    content: Content::File { path: path.to_string_lossy().into_owned(), mime: "image/gif".into(), text: Some(url), label: Some(label) },
                    clip: None,
                    paste,
                    cursor_back: 0,
                }),
                Err(e) => cx.actions.push(Action::Toast(trf("Download failed: {error}", &[("error", &e.to_string())]))),
            }
        }

        let provider = match cx.cfg.plugins.gifs.provider.as_str() {
            "giphy" => "GIPHY",
            "tenor_compatible" => tr("Tenor compatible API"),
            _ => "Klipy",
        };
        if let Some(e) = &self.error {
            style::empty(ui, tr("GIFs are not available"), e);
            return;
        }
        // The scroll area keeps 12 pt on the right for its bar.
        let w = ui.available_width() - 12.0;
        let cols = if w > 520.0 { 4 } else { 3 };
        let cell = vec2((w - (cols - 1) as f32 * ui.spacing) / cols as f32, 0.0);
        let cell_h = (cell.x * 0.75).round();
        let n = self.gifs.len();
        let rows = n.div_ceil(cols);
        let stride = cell_h + ui.spacing;
        let footer = 24.0;
        let view = ui.available_height() - footer;
        let nav = cx.nav;
        if move_selection(&mut self.sel, n, &nav, cols * 3, cols) {
            keep_visible(ui, "gifs", self.sel / cols, stride, view);
        }
        let mut pick = (nav.enter || nav.copy_only).then_some(self.sel).filter(|_| n > 0);
        if n == 0 {
            if self.loading.is_some() {
                ui.space(40.0);
                ui.horizontal_centered(|ui| ui.spinner());
            } else {
                style::empty(ui, tr("No GIFs found"), tr("Try another search."));
            }
            return;
        }
        let autoplay = cx.cfg.plugins.gifs.autoplay;
        let sel = self.sel;
        let time = ui.ctx.time;
        let mut need_more = false;
        let mut hovered = None;
        let mut animating = false;
        let images = &mut *cx.images;
        let ppp = ui.ctx.ppp;
        ScrollArea::new().id("gifs").gutter(12.0).height(view).fade(6.0, 10.0).show_rows(ui, cell_h, rows, |ui, range| {
            for row in range {
                if row + 2 >= rows {
                    need_more = true;
                }
                let r = ui.alloc(vec2(w, cell_h));
                for c in 0..cols {
                    let i = row * cols + c;
                    let Some(g) = self.gifs.get(i) else { break };
                    let cr = Rect::from_min_size(vec2(r.min.x + c as f32 * (cell.x + ui.spacing), r.min.y), vec2(cell.x, cell_h));
                    let resp = ui.interact(ui.make_id(("gif", i)), cr, Sense::Click);
                    if resp.clicked {
                        pick = Some(i);
                    }
                    if resp.hovered {
                        hovered = Some(i);
                        if !g.title.is_empty() {
                            tooltip(ui.ctx, resp.id, cr, &g.title);
                        }
                    }
                    let max_px = (cell.x * ppp * 1.2) as u32;
                    let live = autoplay && (i == sel || resp.hovered);
                    let url = g.preview.clone();
                    let still = images.get(&format!("gif:{}", g.preview), || Source::Url(url.clone()), max_px, false).map(|i| i.frame(0.0));
                    let frame = if live {
                        images.get(&format!("anim:{}", g.preview), || Source::Url(url), max_px, true).map(|i| {
                            animating |= i.animated();
                            i.frame(time)
                        })
                    } else {
                        None
                    };
                    let mut p = ui.painter();
                    match frame.or(still) {
                        Some(id) => {
                            // Cover the cell, cropping the longer side.
                            let (gw, gh) = g.preview_size;
                            let ar = if gw > 0.0 && gh > 0.0 { gw / gh } else { cell.x / cell_h };
                            let cr_ar = cell.x / cell_h;
                            let uv = if ar > cr_ar {
                                let f = cr_ar / ar;
                                rect((1.0 - f) * 0.5, 0.0, f, 1.0)
                            } else {
                                let f = ar / cr_ar;
                                rect(0.0, (1.0 - f) * 0.5, 1.0, f)
                            };
                            p.image(cr, Corner::Radius(10.0), id, uv, Color::WHITE);
                        }
                        None => p.fill(cr, Corner::Radius(10.0), Color::gray(0.5).alpha(0.15)),
                    }
                    if i == sel {
                        let a = ui.ctx.theme.accent;
                        ui.painter().stroke(cr, Corner::Radius(10.0), 3.0, a);
                    }
                }
            }
        });
        if animating {
            ui.ctx.request_repaint();
        }
        if let Some(h) = hovered
            && ui.ctx.input.delta != Vec2::ZERO
        {
            self.sel = h;
        }
        if need_more && self.next.is_some() && self.loading.is_none() {
            self.start(cx.cfg, self.query.clone(), true, waker.clone());
        }
        let status = if self.downloading.is_some() { tr("Downloading…").to_string() } else { trf("Powered by {provider}", &[("provider", provider)]) };
        ui.caption(&status);
        if let Some(i) = pick {
            self.sel = i;
            self.paste(cx, i, waker);
        }
    }

    fn reset(&mut self, _ctx: &mut Context) {
        // A download still running from the last use is not pasted later.
        self.downloading = None;
    }

    fn settings(&mut self, ui: &mut Ui, cfg: &mut Config) -> bool {
        let g = &mut cfg.plugins.gifs;
        let mut changed = false;
        let providers = ["klipy", "giphy", "tenor_compatible"];
        let names = ["Klipy", "GIPHY", tr("Tenor compatible")];
        let mut p = providers.iter().position(|x| *x == g.provider).unwrap_or(0);
        style::row(ui, tr("Provider"), |ui| {
            if (ComboBox { selected: &mut p, options: &names, width: 170.0 }).show(ui) {
                g.provider = providers[p].into();
                changed = true;
            }
        });
        style::row(ui, tr("API key"), |ui| changed |= ui.add(TextEdit::new(&mut g.api_key).password().hint(tr("key")).width(200.0)).changed());
        style::row(ui, tr("Base URL (optional)"), |ui| changed |= ui.add(TextEdit::new(&mut g.base_url).hint(tr("provider default")).width(200.0)).changed());
        ui.caption(tr("A base URL pointing at your own proxy lets the proxy hold the key instead."));
        style::row(ui, tr("Customer id"), |ui| {
            changed |= ui.add(TextEdit::new(&mut g.customer_id).hint(tr("anonymous")).width(150.0)).changed();
            if ui.add(Button::icon_only(Icon::Flash).plain().small()).tip(ui, tr("Generate a random id")).clicked() {
                g.customer_id = format!("{:016x}", klistra_core::clip::content_hash(format!("{}{}", klistra_core::now_ms(), std::process::id()).as_bytes()));
                changed = true;
            }
        });
        let ratings = ["g", "pg", "pg-13", "r"];
        let mut r = ratings.iter().position(|x| *x == g.rating).unwrap_or(2);
        style::segmented_row(ui, tr("Content rating"), 260.0, |ui| {
            if ui.add(Segmented::new(&mut r, &["G", "PG", "PG-13", "R"]).width(260.0)).changed() {
                g.rating = ratings[r].into();
                changed = true;
            }
        });
        style::row(ui, tr("Locale"), |ui| changed |= ui.add(TextEdit::new(&mut g.locale).width(90.0)).changed());
        let mut how = if g.paste_as == GifPaste::Url { 0 } else { 1 };
        style::segmented_row(ui, tr("Paste as"), 200.0, |ui| {
            if ui.add(Segmented::new(&mut how, &[tr("Link"), tr("GIF file")]).width(200.0)).changed() {
                g.paste_as = if how == 0 { GifPaste::Url } else { GifPaste::File };
                changed = true;
            }
        });
        let mut limit = g.limit as i32;
        style::row(ui, tr("Results per page"), |ui| changed |= style::stepper(ui, &mut limit, 8..=50).changed());
        g.limit = limit as u32;
        style::row(ui, tr("Play the selected GIF"), |ui| changed |= ui.add(Toggle::new(&mut g.autoplay)).changed());
        if changed {
            self.started = false;
            self.gifs.clear();
            self.error = None;
        }
        changed
    }
}
