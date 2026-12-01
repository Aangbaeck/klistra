//! Each tab of the popup is a plugin. A plugin draws its tab, reacts to the
//! keys the app hands it, asks the app to paste through actions, and draws
//! its own section in the settings.

mod chars;
mod chars_data;
mod emoji;
mod favorites;
mod gifs;
mod history;
mod rows;
mod templates;

use std::path::Path;

use klistra_core::Clip;
use klistra_core::config::Config;
use klistra_core::ipc::Content;
use rust_glass::prelude::*;
use rust_glass::widgets::scroll::{scroll_offset, set_scroll_offset};

use crate::thumbs::Images;

/// Requests from a plugin to the app, handled after the frame.
pub enum Action {
    Paste { content: Content, clip: Option<u64>, paste: bool, cursor_back: usize },
    /// Open the Shift+Enter list of formats for this text.
    /// `secret`: shown masked in the list.
    Formats { text: String, clip: Option<u64>, secret: bool },
    /// Open the Shift+Enter list for several texts at once.
    /// The texts, and whether any of them is a secret.
    FormatsMany(Vec<String>, bool),
    /// Open the Shift+Enter list for an image clip.
    ImageFormats(Box<Clip>),
    Pin(u64, bool),
    Reorder(Vec<u64>),
    /// Delete these clips; `ask` first shows a prompt (Enter confirms).
    Delete(Vec<u64>, bool),
    /// Open the editor for a text clip.
    Edit(u64, String),
    /// Read the text in an image clip.
    Ocr(u64),
    /// Read the text in an image (if not yet) and paste it.
    PasteOcr(u64, bool),
    Toast(String),
}

/// The whole text of a clip: lists carry previews, so a cut text is fetched
/// from the daemon. For an image, the text read from it by OCR.
pub fn full_text(c: &Clip, offline: bool) -> Option<String> {
    if c.is_image() {
        return c.ocr.clone().filter(|o| !o.is_empty());
    }
    if !c.truncated || offline {
        return c.text().map(String::from);
    }
    match klistra_core::ipc::send(&klistra_core::ipc::Request::Get { id: c.id }) {
        Ok(klistra_core::ipc::Reply::Clip { clip: Some(full) }) => full.text().map(String::from),
        _ => c.text().map(String::from),
    }
}

/// Navigation keys of this frame, taken by the app before the search field.
#[derive(Default, Clone, Copy, Debug)]
pub struct Nav {
    /// Rows to move, negative is up. Page keys move by a page.
    pub rows: i32,
    /// Shift was held with Up or Down: extend the selection of several clips.
    pub extend: bool,
    pub page: i32,
    /// Columns to move in grids.
    pub cols: i32,
    pub home: bool,
    pub end: bool,
    pub enter: bool,
    /// Shift+Enter: choose a format.
    pub formats: bool,
    /// Ctrl+Enter: copy without pasting.
    pub copy_only: bool,
    pub delete: bool,
    /// Shift was held with Delete: no prompt.
    pub delete_now: bool,
    pub pin: bool,
    pub edit: bool,
}

impl Nav {
    pub fn moved(&self) -> bool {
        self.rows != 0 || self.page != 0 || self.cols != 0 || self.home || self.end
    }
}

pub struct Cx<'a> {
    pub cfg: &'a mut Config,
    /// Set when the plugin changed the config, so the app saves it.
    pub dirty: &'a mut bool,
    pub query: &'a str,
    pub query_changed: bool,
    pub clips: &'a [Clip],
    /// Goes up each time the app reloads the clips from the daemon, so cached
    /// searches are run again.
    pub generation: u64,
    /// Newest text in whole, for the `{clipboard}` template variable.
    pub latest: &'a str,
    /// Capture mode: no daemon.
    pub offline: bool,
    pub data_dir: &'a Path,
    pub nav: Nav,
    pub images: &'a mut Images,
    pub actions: &'a mut Vec<Action>,
}

impl Cx<'_> {
    pub fn paste_text(&mut self, text: String, cursor_back: usize) {
        let paste = !self.nav.copy_only;
        self.actions.push(Action::Paste { content: Content::Text { text }, clip: None, paste, cursor_back });
    }

    /// Newest text in the history, for the `{clipboard}` template variable.
    pub fn latest_text(&self) -> String {
        if !self.latest.is_empty() {
            return self.latest.to_string();
        }
        self.clips.iter().filter(|c| !c.pinned).find_map(|c| c.text()).unwrap_or("").to_string()
    }
}

pub trait Plugin {
    /// Matches the key in `[plugins]` of the config.
    fn id(&self) -> &'static str;
    fn title(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn hint(&self) -> &'static str {
        crate::i18n::tr("Search")
    }
    /// Label of the tab in the popup.
    fn tab_label(&self) -> &'static str {
        self.title()
    }
    /// Grids use Left and Right; lists leave them to the search field.
    fn grid(&self) -> bool {
        false
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx);
    /// Escape: drops a selection of several items. True if there was one.
    fn clear_selection(&mut self) -> bool {
        false
    }
    /// The popup is shown again: drop what belongs to the last use.
    fn reset(&mut self, _ctx: &mut Context) {}
    /// A right-click menu of the tab is open: Esc closes it, list keys wait.
    fn menu_open(&self, _ctx: &Context) -> bool {
        false
    }
    fn close_menu(&mut self, _ctx: &mut Context) {}
    /// The plugin's section in the settings. Returns true if anything changed.
    fn settings(&mut self, ui: &mut Ui, cfg: &mut Config) -> bool;
}

pub fn all() -> Vec<Box<dyn Plugin>> {
    vec![
        Box::new(history::History::default()),
        Box::new(favorites::Favorites::default()),
        Box::new(templates::Templates::default()),
        Box::new(emoji::EmojiPlugin::default()),
        Box::new(gifs::Gifs::default()),
        Box::new(chars::Chars::symbols()),
        Box::new(chars::Chars::kaomoji()),
        Box::new(chars::Chars::emoticons()),
        Box::new(chars::Chars::cjk()),
    ]
}

/// Applies list navigation to `sel`. Returns true if the selection moved.
pub fn move_selection(sel: &mut usize, n: usize, nav: &Nav, per_page: usize, step: usize) -> bool {
    if n == 0 {
        *sel = 0;
        return false;
    }
    let before = *sel;
    let mut s = (*sel).min(n - 1) as i64;
    s += nav.rows as i64 * step as i64 + nav.cols as i64 + nav.page as i64 * per_page.max(1) as i64;
    if nav.home {
        s = 0;
    }
    if nav.end {
        s = n as i64 - 1;
    }
    *sel = s.clamp(0, n as i64 - 1) as usize;
    *sel != before
}

/// Scrolls the area `id` so that row `row` is in view. Call before showing it.
pub fn keep_visible(ui: &mut Ui, id: &'static str, row: usize, stride: f32, view: f32) {
    let off = scroll_offset(ui, id);
    let top = row as f32 * stride;
    let bottom = top + stride;
    let y = if top < off.y {
        top
    } else if bottom > off.y + view {
        bottom - view
    } else {
        return;
    };
    set_scroll_offset(ui, id, vec2(off.x, y.max(0.0)));
}
