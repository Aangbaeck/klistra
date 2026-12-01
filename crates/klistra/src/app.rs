//! The popup window: search field, tabs (plugins), content, footer, and the
//! overlays for formats and editing. It lives for one use: it fetches the
//! history from the daemon when it opens and exits after pasting.

use std::path::PathBuf;
use std::time::Duration;

use klistra_core::config::Config;
use std::io::{BufRead, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use klistra_core::ipc::{self, Content, Reply, Request, Status};
use klistra_core::{Clip, paths};
use rust_glass::context::HostCmd;
use rust_glass::input::Key;
use rust_glass::prelude::*;

use crate::i18n::{tr, trf};
use crate::onboarding::{Done, Onboarding};
use crate::picker::{Picked, Picker};
use crate::plugins::{self, Action, Cx, Nav, Plugin};
use crate::thumbs::Images;
use crate::{settings, style};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Main,
    Onboarding,
}

pub struct KlistraApp {
    page: Page,
    cfg: Config,
    dirty: bool,
    dirty_at: f64,
    dark: bool,
    clips: Vec<Clip>,
    /// Newest text in whole, for templates.
    latest: String,
    status: Status,
    data_dir: PathBuf,
    daemon_ok: bool,
    plugins: Vec<Box<dyn Plugin>>,
    tab: &'static str,
    query: String,
    last_query: String,
    images: Option<Images>,
    picker: Option<Picker>,
    edit: Option<(u64, String)>,
    edit_open: bool,
    /// Clips waiting for the user to confirm their deletion.
    confirm_delete: Option<Vec<u64>>,
    confirm_open: bool,
    actions: Vec<Action>,
    onboarding: Onboarding,
    had_focus: bool,
    /// Pinned with the pin in the header: stays open when focus moves away,
    /// and comes back after pasting.
    pinned: bool,
    /// When the window last lost focus, while it stays without it.
    blur_since: Option<f64>,
    closing: bool,
    first: bool,
    /// Capture mode: no daemon, no closing.
    offline: bool,
    /// Performance mode Fast: hide instead of exiting.
    resident: bool,
    visible: Arc<AtomicBool>,
    remote: Option<Receiver<Remote>>,
    /// Time of the first frame after opening, for the opening animation.
    opened_at: Option<f64>,
    /// The window is widened for the format list's preview.
    widened: bool,
    /// A size the popup asked for itself (widening for the format list and
    /// back), and when: sizes on the way there are not the user's.
    asked_size: Option<((f32, f32), f64)>,
    /// Goes up each time the clips are loaded again (see `Cx::generation`).
    generation: u64,
    /// The list loaded again on a worker thread while the popup is open.
    reloading: Option<Receiver<Option<Fetched>>>,
    /// When the list was last loaded again while open.
    reloaded_at: f64,
    /// Ctrl+Enter in the editor: save.
    edit_save_key: bool,
    /// A modal or the format list was open last frame.
    modal_was_open: bool,
}

type Fetched = (Vec<Clip>, Status, PathBuf, String);

/// How often the open popup loads the list again, in seconds: new clips show
/// up in a pinned window and secrets that expired go away.
const RELOAD_EVERY: f64 = 3.0;

fn fetch() -> Option<Fetched> {
    match ipc::send(&Request::List) {
        Ok(Reply::List { clips, status, data_dir, latest_text }) => Some((clips, status, data_dir.into(), latest_text.unwrap_or_default())),
        _ => None,
    }
}

fn daemon_binary() -> PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("klistrad"))).filter(|p| p.exists()).unwrap_or_else(|| "klistrad".into())
}

fn start_daemon(replace: bool) {
    // Installed as a user service: restart it there, so systemd keeps
    // watching it and the session's environment stays with it.
    let service = std::process::Command::new("systemctl")
        .args(["--user", "--quiet", "is-enabled", "klistra.service"])
        .status()
        .is_ok_and(|s| s.success());
    if service {
        let verb = if replace { "restart" } else { "start" };
        match std::process::Command::new("systemctl").args(["--user", verb, "klistra.service"]).status() {
            Ok(s) if s.success() => return,
            r => log::warn!("systemctl --user {verb} klistra.service: {r:?}; starting klistrad directly"),
        }
    }
    let mut cmd = std::process::Command::new(daemon_binary());
    if replace {
        cmd.arg("--replace");
    }
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    if let Err(e) = cmd.spawn() {
        log::error!("starting klistrad: {e}");
    }
}

/// Sends a request on a background thread, for requests whose reply does not matter.
fn send_later(req: Request) {
    std::thread::spawn(move || {
        let _ = ipc::send(&req);
    });
}

/// Sends a command to a resident popup. True if one answered.
pub fn poke_resident(cmd: &str) -> bool {
    match std::os::unix::net::UnixStream::connect(paths::ui_socket()) {
        Ok(mut s) => s.write_all(format!("{cmd}\n").as_bytes()).is_ok(),
        Err(_) => false,
    }
}

/// Commands from the resident socket to the app.
enum Remote {
    Hide,
    Quit,
}

/// Listens on the resident socket. While the window is hidden the app gets
/// no frames, so showing goes straight to the waker.
fn listen(waker: rust_glass::app::Waker, visible: Arc<AtomicBool>, tx: Sender<Remote>) {
    let path = paths::ui_socket();
    let _ = std::fs::remove_file(&path);
    let listener = match std::os::unix::net::UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            log::error!("resident socket: {e}");
            return;
        }
    };
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    std::thread::Builder::new()
        .name("klistra-resident".into())
        .spawn(move || {
            for conn in listener.incoming().flatten() {
                let mut line = String::new();
                let _ = std::io::BufReader::new(conn).read_line(&mut line);
                match line.trim() {
                    "toggle" if visible.load(Ordering::SeqCst) => {
                        let _ = tx.send(Remote::Hide);
                        waker.wake();
                    }
                    "toggle" | "show" => waker.show(),
                    "quit" => {
                        let _ = std::fs::remove_file(paths::ui_socket());
                        // An open window is torn down by the event loop, so its
                        // Wayland objects go before the connection does.
                        if visible.load(Ordering::SeqCst) {
                            let _ = tx.send(Remote::Quit);
                            waker.wake();
                            std::thread::sleep(std::time::Duration::from_secs(2));
                        }
                        std::process::exit(0);
                    }
                    _ => {}
                }
            }
        })
        .unwrap();
}

/// Sets the language from the setting, unless KLISTRA_LANG names one (as
/// `capture` does for screenshots in a given language).
fn set_lang(setting: &str) {
    crate::i18n::set(&std::env::var("KLISTRA_LANG").unwrap_or_else(|_| setting.to_string()));
}

pub fn run(page: Page, hidden: bool) -> Result<(), String> {
    let pid = std::process::id();
    let cfg = Config::load();
    set_lang(&cfg.ui.language);
    // A resident popup is already loaded: let it open (or close) instead.
    if !hidden && page == Page::Main && poke_resident("toggle") {
        return Ok(());
    }
    let resident = cfg.ui.performance.resident() || hidden;
    let mut daemon_ok = true;
    if hidden {
        daemon_ok = ipc::send(&Request::Status).is_ok();
    } else {
        match ipc::send(&Request::UiOpened { pid }) {
            Ok(Reply::Error { message }) if message == "already_open" => return Ok(()),
            Ok(_) => {}
            Err(_) => {
                // Not running: start it and give it a moment.
                start_daemon(false);
                std::thread::sleep(Duration::from_millis(400));
                daemon_ok = ipc::send(&Request::UiOpened { pid }).is_ok();
            }
        }
    }
    let (clips, status, data_dir, latest) = fetch().unwrap_or_else(|| (Vec::new(), Status::default(), paths::data_dir(), String::new()));
    let page = if !cfg.onboarded && page == Page::Main { Page::Onboarding } else { page };
    let body = style::Body::from(&cfg);
    let options = Options {
        title: "klistra".into(),
        size: (cfg.ui.width.clamp(320.0, 3000.0), cfg.ui.height.clamp(360.0, 2400.0)),
        min_size: (340.0, 420.0),
        vsync: true,
        low_power: true,
        decorations: false,
        always_on_top: true,
        resizable: true,
        app_id: Some("klistra".into()),
        transparent: body.glass,
        blur_behind: body.glass.then_some(body.radius),
        start_hidden: hidden,
        position: None,
    };
    let mut app = KlistraApp::new(page, cfg, clips, status, data_dir, daemon_ok);
    app.latest = latest;
    app.resident = resident;
    app.visible.store(!hidden, Ordering::SeqCst);
    let r = rust_glass::run(options, app);
    let _ = ipc::send_with_timeout(&Request::UiClosed { pid }, Duration::from_millis(300));
    if resident {
        let _ = std::fs::remove_file(paths::ui_socket());
    }
    r
}

impl KlistraApp {
    fn new(page: Page, cfg: Config, clips: Vec<Clip>, status: Status, data_dir: PathBuf, daemon_ok: bool) -> KlistraApp {
        style::set_blur(status.blur);
        // The popup opens on the first tab that is on.
        let start = cfg.plugins.ordered().into_iter().find(|p| cfg.plugins.enabled(p)).unwrap_or("history");
        KlistraApp {
            page,
            dark: style::is_dark(&cfg),
            cfg,
            dirty: false,
            dirty_at: 0.0,
            clips,
            latest: String::new(),
            status,
            data_dir,
            daemon_ok,
            plugins: plugins::all(),
            tab: start,
            query: String::new(),
            last_query: String::new(),
            images: None,
            picker: None,
            edit: None,
            edit_open: false,
            confirm_delete: None,
            confirm_open: false,
            actions: Vec::new(),
            onboarding: Onboarding::default(),
            had_focus: false,
            pinned: false,
            blur_since: None,
            closing: false,
            first: true,
            offline: false,
            resident: false,
            visible: Arc::new(AtomicBool::new(true)),
            remote: None,
            opened_at: None,
            widened: false,
            asked_size: None,
            generation: 0,
            reloading: None,
            reloaded_at: 0.0,
            edit_save_key: false,
            modal_was_open: false,
        }
    }

    fn tabs(&self) -> Vec<&'static str> {
        self.cfg.plugins.ordered().into_iter().filter(|id| self.cfg.plugins.enabled(id)).collect()
    }

    fn refresh(&mut self) {
        if self.offline {
            return;
        }
        // A reload on its way is older than this one.
        self.reloading = None;
        let f = fetch();
        self.apply_fetched(f, true);
    }

    /// Takes a loaded list. `changed`: the clips changed (a delete, an
    /// edit), so cached searches run again even if the list looks the same.
    fn apply_fetched(&mut self, f: Option<Fetched>, changed: bool) {
        if let Some((clips, status, dir, latest)) = f {
            if changed || clips != self.clips {
                self.clips = clips;
                self.generation += 1;
            }
            self.latest = latest;
            style::set_blur(status.blur);
            self.status = status;
            self.data_dir = dir;
            self.daemon_ok = true;
        } else {
            self.daemon_ok = false;
        }
    }

    /// Loads the list again every few seconds while the popup is open, and
    /// when a secret expires, on a worker thread so typing does not wait.
    fn reload(&mut self, ctx: &mut Context) {
        if self.offline || self.closing || self.page != Page::Main {
            return;
        }
        if let Some(rx) = &self.reloading {
            match rx.try_recv() {
                Ok(f) => {
                    self.reloading = None;
                    self.apply_fetched(f, false);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.reloading = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let now = ctx.time;
        let mut due = self.reloaded_at + RELOAD_EVERY;
        let now_ms = klistra_core::now_ms();
        if let Some(exp) = self.clips.iter().filter_map(|c| c.expires).filter(|e| *e > now_ms).min() {
            let at = now + (exp - now_ms) as f64 / 1000.0 + 0.05;
            due = due.min(at.max(self.reloaded_at + 0.5));
        }
        if now >= due && self.reloading.is_none() {
            self.reloaded_at = now;
            let (tx, rx) = channel();
            let waker = ctx.waker.clone();
            std::thread::spawn(move || {
                if tx.send(fetch()).is_ok()
                    && let Some(w) = waker
                {
                    w.wake();
                }
            });
            self.reloading = Some(rx);
            due = now + RELOAD_EVERY;
        }
        ctx.request_repaint_at(due);
    }

    /// Opens the window again after a paste failed, so its message shows.
    fn show_again(&mut self, ctx: &mut Context) {
        if self.offline {
            return;
        }
        if let Some(w) = ctx.waker.clone() {
            w.show();
        }
    }

    fn save_now(&mut self) {
        if !self.dirty || self.offline {
            return;
        }
        self.dirty = false;
        if let Err(e) = self.cfg.save() {
            log::error!("saving settings: {e}");
        }
        send_later(Request::Reload);
    }

    fn close(&mut self, ctx: &mut Context) {
        if self.closing || self.offline {
            return;
        }
        self.closing = true;
        if self.page == Page::Onboarding {
            self.onboarding.hidden();
        }
        self.save_now();
        // Stay loaded only while the mode is still Fast; a change in the
        // settings takes effect here.
        // The window goes first: focus returns to the app the user came from
        // at once, and the daemon may paste. A popup that exits tears down
        // its GPU device afterwards, which can take a few hundred ms.
        self.visible.store(false, Ordering::SeqCst);
        ctx.host.push(HostCmd::Hide);
        send_later(Request::UiClosed { pid: std::process::id() });
        if !(self.resident && self.cfg.ui.performance.resident()) {
            ctx.host.push(HostCmd::Close);
        }
    }

    /// Just after the format list closed the window is still wide until the
    /// compositor applies the size asked for; that width is not the user's.
    /// The window is on its way to a size the popup asked for, so its size
    /// now is not one the user chose.
    fn resizing_itself(&mut self, s: Rect, now: f64) -> bool {
        let Some(((w, h), at)) = self.asked_size else { return false };
        if ((s.width() - w).abs() < 0.5 && (s.height() - h).abs() < 0.5) || now - at > 1.0 {
            self.asked_size = None;
        }
        true
    }

    /// While the format list is open the window is widened for its preview;
    /// back to the user's size when it closes.
    fn widen(&mut self, ctx: &mut Context) {
        if self.offline {
            return;
        }
        let wide = self.picker.as_ref().is_some_and(|p| p.open);
        let s = ctx.screen;
        let want = if wide { self.cfg.ui.width.max(780.0) } else { self.cfg.ui.width };
        if wide != self.widened && (want - s.width()).abs() > 0.5 {
            ctx.host.push(HostCmd::Resize(want, self.cfg.ui.height));
            self.asked_size = Some(((want, self.cfg.ui.height), ctx.time));
            ctx.request_repaint();
        }
        self.widened = wide;
    }

    /// Deletes clips without asking, and forgets the picked ones.
    fn delete_now(&mut self, ids: &[u64]) {
        for &id in ids {
            let _ = ipc::send(&Request::Delete { id });
        }
        self.clear_marks();
    }

    /// Back to a fresh popup, for each show of a resident one.
    fn reset(&mut self, ctx: &mut Context) {
        self.cfg = Config::load();
        set_lang(&self.cfg.ui.language);
        self.dark = style::is_dark(&self.cfg);
        self.refresh();
        self.page = if self.cfg.onboarded { Page::Main } else { Page::Onboarding };
        self.tab = self.tabs().first().copied().unwrap_or("history");
        self.query.clear();
        self.last_query = "\u{0}".into();
        self.picker = None;
        self.edit = None;
        self.edit_open = false;
        self.confirm_delete = None;
        self.confirm_open = false;
        self.actions.clear();
        self.had_focus = false;
        self.blur_since = None;
        self.closing = false;
        self.first = true;
        self.opened_at = None;
        self.edit_save_key = false;
        self.modal_was_open = false;
        self.reloaded_at = ctx.time;
        self.clear_marks();
        for p in &mut self.plugins {
            p.reset(ctx);
        }
        if let Some(images) = &mut self.images {
            images.forget_failed();
        }
    }

    /// Drops clips picked with Shift in every tab.
    fn clear_marks(&mut self) {
        for p in &mut self.plugins {
            p.clear_selection();
        }
    }

    /// Takes the keys the app handles before the search field sees them.
    fn take_keys(&mut self, ctx: &mut Context) -> Nav {
        let mut nav = Nav::default();
        let m = ctx.input.modifiers;
        if style::recording(ctx) {
            return nav;
        }
        let picker_open = self.picker.as_ref().is_some_and(|p| p.open);
        let tab = self.tab;
        let menu_open = self.page == Page::Main && self.plugins.iter().find(|p| p.id() == tab).is_some_and(|p| p.menu_open(ctx));
        let inp = &mut ctx.input;
        if inp.take_key(Key::Escape) {
            if self.picker.as_ref().is_some_and(|p| p.open) {
                if let Some(p) = &mut self.picker {
                    p.open = false;
                }
            } else if self.edit_open {
                self.edit_open = false;
            } else if self.confirm_open {
                self.confirm_open = false;
            } else if self.page != Page::Main {
                // Esc skips the setup guide for good, as its hint says.
                if self.page == Page::Onboarding {
                    crate::onboarding::finish(&mut self.cfg);
                    self.dirty = true;
                    self.save_now();
                    if std::mem::take(&mut self.onboarding.restart_at_end) {
                        start_daemon(true);
                    }
                }
                self.page = Page::Main;
            } else if menu_open {
                // Esc closes a row's menu, not the popup.
                if let Some(p) = self.plugins.iter_mut().find(|p| p.id() == tab) {
                    p.close_menu(ctx);
                }
            } else if let Some(p) = self.plugins.iter_mut().find(|p| p.id() == self.tab)
                && p.clear_selection()
            {
            } else if !self.query.is_empty() {
                self.query.clear();
            } else {
                self.close(ctx);
            }
            return nav;
        }
        if self.edit_open {
            // Ctrl+Enter saves; plain Enter is a new line.
            if m.command && inp.take_key(Key::Enter) {
                self.edit_save_key = true;
            }
            return nav;
        }
        if self.confirm_open {
            // Enter confirms the delete prompt.
            if inp.take_key(Key::Enter) {
                if let Some(ids) = self.confirm_delete.take() {
                    self.delete_now(&ids);
                    self.refresh();
                }
                self.confirm_open = false;
            }
            return nav;
        }
        if m.command && inp.take_key(Key::Char(',')) {
            self.open_settings(ctx);
            return nav;
        }
        if self.page != Page::Main {
            return nav;
        }
        if menu_open {
            // The keys wait for the menu; typing does not go to the search.
            inp.text.clear();
            return nav;
        }
        // Tab and Shift+Tab, or Shift+Right and Shift+Left, flip between tabs.
        // Not while the format list is open over the tab.
        let step = if picker_open {
            None
        } else if inp.take_key(Key::Tab) {
            Some(if m.shift { -1 } else { 1 })
        } else if m.shift && inp.take_key(Key::Right) {
            Some(1)
        } else if m.shift && inp.take_key(Key::Left) {
            Some(-1)
        } else {
            None
        };
        // Alt+1, Alt+2, … go straight to a tab.
        let mut jump = None;
        if m.alt && !picker_open {
            for d in 1..=9u8 {
                let ch = (b'0' + d) as char;
                if inp.take_key(Key::Char(ch)) {
                    // The digit is not typed into the search field.
                    inp.text.retain(|c| c != ch);
                    jump = Some(d as usize - 1);
                }
            }
        }
        if let Some(j) = jump {
            let tabs = self.tabs();
            if let Some(t) = tabs.get(j) {
                self.tab = t;
                self.last_query.push('\u{0}');
            }
        }
        if let Some(step) = step {
            let tabs = self.tabs();
            let i = tabs.iter().position(|t| *t == self.tab).unwrap_or(0) as i32;
            let n = tabs.len() as i32;
            self.tab = tabs[((i + step).rem_euclid(n)) as usize];
            self.last_query.push('\u{0}');
        }
        let grid = self.plugins.iter().find(|p| p.id() == self.tab).is_some_and(|p| p.grid());
        let inp = &mut ctx.input;
        while inp.take_key(Key::Up) {
            nav.rows -= 1;
        }
        while inp.take_key(Key::Down) {
            nav.rows += 1;
        }
        nav.extend = m.shift && nav.rows != 0;
        while inp.take_key(Key::PageUp) {
            nav.page -= 1;
        }
        while inp.take_key(Key::PageDown) {
            nav.page += 1;
        }
        if grid {
            while inp.take_key(Key::Left) {
                nav.cols -= 1;
            }
            while inp.take_key(Key::Right) {
                nav.cols += 1;
            }
        }
        if self.query.is_empty() || m.ctrl {
            nav.home = inp.take_key(Key::Home);
            nav.end = inp.take_key(Key::End);
        }
        if inp.take_key(Key::Enter) {
            if m.shift {
                nav.formats = true;
            } else if m.command {
                nav.copy_only = true;
            } else {
                nav.enter = true;
            }
        }
        if (m.shift || self.query.is_empty()) && inp.take_key(Key::Delete) {
            nav.delete = true;
            nav.delete_now = m.shift;
        }
        if m.command && inp.take_key(Key::Char('p')) {
            nav.pin = true;
        }
        if m.command && inp.take_key(Key::Char('e')) {
            nav.edit = true;
        }
        nav
    }

    fn header(&mut self, ctx: &mut Context, r: Rect, plugin_hint: &str) {
        let page = self.page;
        let picker_open = self.picker.as_ref().is_some_and(|p| p.open) || self.edit_open || self.confirm_open;
        let mut to_settings = false;
        region(ctx, "header", r, |ui| {
            ui.horizontal(|ui| {
                if page == Page::Main {
                    // Room between the field and the two buttons, and to the
                    // window's edge on the right.
                    let gap = 10.0;
                    let right = 6.0;
                    ui.spacing = gap;
                    let w = ui.available_width() - 2.0 * ui.ctx.theme.control_height - 2.0 * gap - right;
                    let resp = ui.add(TextEdit::new(&mut self.query).hint(plugin_hint).search().icon(Icon::Search).width(w));
                    if !picker_open {
                        ui.ctx.set_focus(Some(resp.id));
                    }
                    let pin = if self.pinned {
                        let a = ui.ctx.theme.accent;
                        ui.add(Button::icon_only(Icon::Pin).tinted(a)).tip(ui, tr("Pinned: stays open and on top. Click to unpin"))
                    } else {
                        ui.icon_button(Icon::Pin).tip(ui, tr("Pin: keep the window open and on top"))
                    };
                    if pin.clicked() {
                        self.pinned = !self.pinned;
                        ui.ctx.host.push(HostCmd::Title(if self.pinned { "klistra (pinned)".into() } else { "klistra".into() }));
                    }
                    if ui.icon_button(Icon::Gear).tip(ui, tr("Settings (Ctrl+,)")).clicked() {
                        to_settings = true;
                    }
                }
                // The setup guide has its own Back and Skip.
            });
        });
        if to_settings {
            match self.page {
                Page::Main => self.open_settings(ctx),
                Page::Onboarding => self.page = Page::Main,
            }
        }
    }

    /// Opens the settings window and closes the popup.
    fn open_settings(&mut self, ctx: &mut Context) {
        if self.offline {
            return;
        }
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).arg("settings").spawn();
        }
        self.close(ctx);
    }

    fn handle_actions(&mut self, ctx: &mut Context) {
        if self.offline {
            for a in std::mem::take(&mut self.actions) {
                match a {
                    Action::Formats { text, clip, secret } => self.picker = Some(Picker::new(text, clip, &self.cfg).secret(secret)),
                    Action::FormatsMany(texts, secret) => self.picker = Some(Picker::new_many(texts, &self.cfg).secret(secret)),
                    Action::ImageFormats(c) => self.picker = Some(Picker::for_image(&c, &self.data_dir, None)),
                    Action::Delete(ids, true) => {
                        self.confirm_delete = Some(ids);
                        self.confirm_open = true;
                    }
                    Action::Edit(id, text) => {
                        self.edit = Some((id, text));
                        self.edit_open = true;
                    }
                    _ => {}
                }
            }
            return;
        }
        let mut refresh = false;
        for a in std::mem::take(&mut self.actions) {
            match a {
                Action::Paste { content, clip, paste, cursor_back } => {
                    // Hide the window and say so before asking for the paste:
                    // the daemon then only waits for focus to return.
                    if !self.offline {
                        self.visible.store(false, Ordering::SeqCst);
                        ctx.host.push(HostCmd::Hide);
                        let _ = ipc::send_with_timeout(&Request::UiClosed { pid: std::process::id() }, Duration::from_millis(300));
                    }
                    match ipc::send(&Request::Paste { content, clip, paste, cursor_back }) {
                    Ok(Reply::Ok) if self.pinned => {
                        // Out of the way so the app gets the paste, then back.
                        // The title tells klistra's KWin script to hand focus
                        // back to that app and keep the window where it was.
                        ctx.host.push(HostCmd::Title("klistra (pinned, back)".into()));
                        self.close(ctx);
                        if let Some(w) = ctx.waker.clone() {
                            let wait = Duration::from_millis(self.cfg.paste.delay_ms + 350);
                            std::thread::spawn(move || {
                                std::thread::sleep(wait);
                                w.show();
                            });
                        }
                    }
                    Ok(Reply::Ok) => {
                        if paste || self.cfg.paste.auto_paste {
                            self.close(ctx);
                        } else {
                            ctx.toast(Some(Icon::Check), tr("Copied"));
                            self.close(ctx);
                        }
                    }
                    // The window went away before the paste: back with the message.
                    Ok(Reply::Error { message }) => {
                        self.show_again(ctx);
                        ctx.toast(Some(Icon::Warning), message);
                    }
                    _ => {
                        self.show_again(ctx);
                        ctx.toast(Some(Icon::Warning), tr("klistrad is not running"));
                    }
                    }
                }
                Action::Formats { text, clip, secret } => self.picker = Some(Picker::new(text, clip, &self.cfg).secret(secret)),
                Action::FormatsMany(texts, secret) => self.picker = Some(Picker::new_many(texts, &self.cfg).secret(secret)),
                Action::ImageFormats(c) => self.picker = Some(Picker::for_image(&c, &self.data_dir, ctx.waker.clone())),
                Action::PasteOcr(id, paste) => match ipc::send(&Request::PasteOcr { id, paste }) {
                    Ok(Reply::Ok) => self.close(ctx),
                    Ok(Reply::Error { message }) => ctx.toast(Some(Icon::Warning), message),
                    _ => ctx.toast(Some(Icon::Warning), tr("klistrad is not running")),
                },
                Action::Pin(id, pinned) => {
                    let _ = ipc::send(&Request::Pin { id, pinned });
                    ctx.toast(Some(Icon::Star), if pinned { tr("Added to favorites") } else { tr("Removed from favorites") });
                    refresh = true;
                }
                Action::Reorder(ids) => {
                    let _ = ipc::send(&Request::ReorderPinned { ids });
                    refresh = true;
                }
                Action::Delete(ids, true) => {
                    self.confirm_delete = Some(ids);
                    self.confirm_open = true;
                }
                Action::Delete(ids, false) => {
                    self.delete_now(&ids);
                    refresh = true;
                }
                Action::Edit(id, text) => {
                    self.edit = Some((id, text));
                    self.edit_open = true;
                }
                Action::Toast(t) => ctx.toast(None, t),
                Action::Ocr(id) => match ipc::send(&Request::Ocr { id }) {
                    Ok(Reply::Error { message }) => ctx.toast(Some(Icon::Warning), message),
                    _ => ctx.toast(Some(Icon::Search), tr("Reading the text…")),
                },
            }
        }
        if refresh {
            self.refresh();
        }
    }

    fn footer(&mut self, ctx: &mut Context, r: Rect) {
        let hints = match self.page {
            // The keys are in each row's menu; the main page shows no hints.
            Page::Main => "",
            Page::Onboarding => tr("Enter next   Esc skip"),
        };
        let problems = self.status.problems.len();
        let ok = self.daemon_ok;
        region(ctx, "footer", r, |ui| {
            let l = ui.layout_text(hints, &TextStyle::new(ui.ctx.theme.caption));
            let c = ui.surface.tertiary();
            ui.painter().text(vec2(r.min.x, r.center().y - l.size.y * 0.5), &l, c);
            let (txt, col) = if !ok {
                (tr("klistrad not running"), Color::RED)
            } else if problems > 0 {
                (tr("see settings"), Color::ORANGE)
            } else {
                ("", c)
            };
            if !txt.is_empty() {
                let s = ui.layout_text(txt, &TextStyle::new(ui.ctx.theme.caption).weight(Weight::Semibold));
                ui.painter().text(vec2(r.max.x - s.size.x, r.center().y - s.size.y * 0.5), &s, col);
            }
        });
    }
}

impl App for KlistraApp {
    fn setup(&mut self, ctx: &mut Context) {
        ctx.tab_moves_focus = false;
        self.images = Some(Images::new(ctx.waker.clone()));
        if self.resident
            && let Some(w) = ctx.waker.clone()
        {
            let (tx, rx) = channel();
            listen(w, self.visible.clone(), tx);
            self.remote = Some(rx);
        }
    }

    fn shown(&mut self, ctx: &mut Context) {
        self.visible.store(true, Ordering::SeqCst);
        if self.pinned {
            ctx.host.push(HostCmd::Title("klistra (pinned)".into()));
        }
        self.reset(ctx);
        if self.page == Page::Onboarding {
            self.onboarding.shown();
        }
        // A changed size in the settings applies to the reopened window.
        let size = (self.cfg.ui.width.clamp(320.0, 3000.0), self.cfg.ui.height.clamp(360.0, 2400.0));
        ctx.host.push(HostCmd::Resize(size.0, size.1));
        self.asked_size = Some((size, ctx.time));
        send_later(Request::UiOpened { pid: std::process::id() });
    }

    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        if let Some(images) = &mut self.images {
            images.poll(ctx);
        }
        if let Some(rx) = &self.remote {
            match rx.try_recv() {
                Ok(Remote::Hide) => self.close(ctx),
                Ok(Remote::Quit) => ctx.host.push(HostCmd::Close),
                Err(_) => {}
            }
        }
        style::apply(ctx, &self.cfg, self.dark);
        let body = style::Body::from(&self.cfg);
        style::backdrop(ctx, &body);
        let opened_at = *self.opened_at.get_or_insert(ctx.time);

        // Close when focus has gone elsewhere: not on a short loss, which X11
        // window managers cause while the shortcut's key grab ends, and not
        // in the first moments after opening.
        if !ctx.input.focused && self.had_focus {
            // Minimized or left: a Shift selection does not outlive it.
            self.clear_marks();
        }
        if ctx.input.focused {
            self.had_focus = true;
            self.blur_since = None;
        } else if self.had_focus && self.cfg.ui.close_on_blur && !self.pinned && self.page == Page::Main && !self.first {
            let since = *self.blur_since.get_or_insert(ctx.time);
            if ctx.time - since >= 0.15 && ctx.time - opened_at >= 0.3 {
                self.blur_since = None;
                self.close(ctx);
            } else {
                ctx.request_repaint_at((since + 0.15).max(opened_at + 0.3));
            }
        }
        self.first = false;

        // An image preview shown last frame takes the wheel from the list.
        let wid = style::preview_wheel_id();
        let previewing: bool = ctx.get(wid);
        let wheel = if previewing { std::mem::replace(&mut ctx.input.scroll, Vec2::ZERO).y } else { 0.0 };
        ctx.set(wid.with("amount"), wheel);
        ctx.set(wid, false);
        let nav = self.take_keys(ctx);
        // Arrow keys take over from a still mouse; moving the mouse gives it back.
        if nav.moved() {
            style::set_keyboard_nav(ctx, true);
        } else if ctx.input.delta != Vec2::ZERO {
            style::set_keyboard_nav(ctx, false);
        }
        let kb: bool = ctx.get(Id::new("klistra-keyboard-nav"));
        style::set_keyboard_nav(ctx, kb);
        let s = ctx.screen;
        let pad = 12.0 + body.radius * 0.15;
        let w = s.width() - 2.0 * pad;
        // A strip at the top moves the window; the handle shows where.
        let grab_h = style::TITLE_BAND;
        let grab = Rect::from_min_size(s.min, vec2(s.width(), grab_h));
        // Tabs first, then the search field below them.
        let tabs = if self.page == Page::Main { self.tabs() } else { Vec::new() };
        let tabs_r = Rect::from_min_size(vec2(pad, grab_h + 2.0), vec2(w, 36.0));
        let below_tabs = if tabs.len() > 1 { tabs_r.max.y + 10.0 } else { grab_h };
        let footer_h = 22.0;
        // Inset from the rounded corners, so the hints do not touch the curve.
        let inset = (body.radius * 0.45).max(6.0);
        let footer = Rect::from_min_size(vec2(pad + inset * 0.6, s.max.y - footer_h - inset), vec2(w - inset * 1.2, footer_h));
        // The footer only takes room when it has something to say.
        let bottom = if self.daemon_ok && self.status.problems.is_empty() { s.max.y - inset - 4.0 } else { footer.min.y - 10.0 };
        // Newest at the bottom: the search field goes to the bottom too, next
        // to the newest clip.
        let search_below = self.page == Page::Main && self.cfg.ui.newest_at_bottom;
        let header = if search_below {
            Rect::from_min_size(vec2(pad, bottom - 38.0), vec2(w, 38.0))
        } else {
            Rect::from_min_size(vec2(pad, below_tabs), vec2(w, 38.0))
        };
        let _ = grab;
        style::chrome(ctx, true);
        // While the format list is open the window is widened for its
        // preview; back to the user's size when it closes.
        let wide = self.picker.as_ref().is_some_and(|p| p.open);
        self.widen(ctx);
        // The popup can be resized; it remembers its size.
        if !self.offline && !wide && !self.resizing_itself(s, ctx.time) && ((s.width() - self.cfg.ui.width).abs() > 0.5 || (s.height() - self.cfg.ui.height).abs() > 0.5) {
            self.cfg.ui.width = s.width().round();
            self.cfg.ui.height = s.height().round();
            self.dirty = true;
        }
        style::title_handle(ctx, s.center().x);

        // A modal or the format list takes the keyboard from the search field
        // when it opens; the editor focuses its text below.
        let modal_open = self.picker.as_ref().is_some_and(|p| p.open) || self.edit_open || self.confirm_open;
        if modal_open && !self.modal_was_open {
            ctx.set_focus(None);
        }
        self.modal_was_open = modal_open;
        self.reload(ctx);

        let hint = self.plugins.iter().find(|p| p.id() == self.tab).map_or(tr("Search"), |p| p.hint());
        self.header(ctx, header, hint);

        match self.page {
            Page::Main => {
                if !tabs.contains(&self.tab) {
                    self.tab = tabs[0];
                }
                if tabs.len() > 1 {
                    // Without a color emoji font the smiley would be an empty tab.
                    let no_emoji_font = ctx.text.emoji == ctx.text.sans;
                    let titles: Vec<&str> = tabs
                        .iter()
                        .filter_map(|id| self.plugins.iter().find(|p| p.id() == *id).map(|p| if no_emoji_font && p.id() == "emoji" { p.title() } else { p.tab_label() }))
                        .collect();
                    let mut idx = tabs.iter().position(|t| *t == self.tab).unwrap_or(0);
                    region(ctx, "tabs", tabs_r, |ui| {
                        // A see-through knob: the glass shows at rest too, not only while dragged.
                        let knob = if ui.ctx.theme.dark { Color::white(0.20) } else { Color::white(0.50) };
                        ui.add(Segmented::new(&mut idx, &titles).width(w).knob(knob));
                    });
                    if tabs[idx] != self.tab {
                        self.tab = tabs[idx];
                        self.last_query.push('\u{0}');
                    }
                }
                let mut top = if search_below { below_tabs } else { header.max.y + 10.0 };
                if !self.daemon_ok {
                    let br = Rect::from_min_size(vec2(pad, top), vec2(w, 40.0));
                    let mut start = false;
                    region(ctx, "daemon", br, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(Button::new(tr("klistrad is not running")).icon(Icon::Warning).tinted(Color::RED).plain());
                            start = ui.button(tr("Start")).clicked();
                        });
                    });
                    if start {
                        start_daemon(false);
                        std::thread::sleep(Duration::from_millis(400));
                        self.refresh();
                    }
                    top = br.max.y + 6.0;
                }
                // Lists keep a 12 pt lane on the right for their scroll bar.
                let bottom = if search_below { header.min.y - 10.0 } else { bottom };
                let content = Rect { min: vec2(pad, top), max: vec2(s.max.x - pad + 8.0, bottom) };
                let query_changed = self.query != self.last_query;
                self.last_query = self.query.clone();
                let picker_open = self.picker.as_ref().is_some_and(|p| p.open);
                let tab = self.tab;
                let (cfg, dirty, clips, data_dir, actions) = (&mut self.cfg, &mut self.dirty, &self.clips, &self.data_dir, &mut self.actions);
                let images = self.images.as_mut().expect("images");
                let query = self.query.as_str();
                if let Some(p) = self.plugins.iter_mut().find(|p| p.id() == tab) {
                    region(ctx, ("content", tab), content, |ui| {
                        let mut cx = Cx { cfg, dirty, query, query_changed, clips, generation: self.generation, latest: &self.latest, offline: self.offline, data_dir, nav: if picker_open { Nav::default() } else { nav }, images, actions };
                        p.show(ui, &mut cx);
                    });
                }
                if let Some(p) = &mut self.picker {
                    let paste = !nav.copy_only;
                    let images = self.images.as_mut().expect("images");
                    // A list on its way out takes no keys: a quick Shift+Enter
                    // after Esc opens a new list, it must not pick from this one.
                    let keys = if p.open { nav } else { Nav::default() };
                    match p.show(ctx, keys, &mut self.cfg, &mut self.dirty, images) {
                        Some(Picked::Paste(text)) => {
                            let clip = p.clip;
                            self.actions.push(Action::Paste { content: Content::Text { text }, clip, paste, cursor_back: 0 });
                        }
                        Some(Picked::PasteClip(id)) => self.actions.push(Action::Paste { content: Content::Clip { id }, clip: Some(id), paste, cursor_back: 0 }),
                        Some(Picked::PasteOcr(id)) => self.actions.push(Action::PasteOcr(id, paste)),
                        Some(Picked::PasteStill(id, gif)) => match still_frame(&gif, id) {
                            Ok(path) => self.actions.push(Action::Paste {
                                content: Content::File { path: path.to_string_lossy().into_owned(), mime: "image/png".into(), text: None, label: None },
                                clip: Some(id),
                                paste,
                                cursor_back: 0,
                            }),
                            Err(e) => log::error!("first frame of {}: {e}", gif.display()),
                        },
                        None => {}
                    }
                    if !p.open && !ctx.wants_repaint() {
                        self.picker = None;
                    }
                }
            }
            Page::Onboarding => {
                let content = Rect { min: vec2(pad + 4.0, header.max.y + 8.0), max: vec2(s.max.x - pad - 4.0, footer.min.y - 10.0) };
                let (cfg, plugins, status, clips, ob) = (&mut self.cfg, &self.plugins, &self.status, &self.clips, &mut self.onboarding);
                let mut changed = false;
                let done = region(ctx, "onboarding", content, |ui| ob.show(ui, cfg, plugins, status, clips, &mut changed));
                if changed {
                    self.dirty = true;
                }
                match done {
                    Some(Done::Finished) => {
                        self.save_now();
                        self.page = Page::Main;
                        // A shortcut changed in the guide: klistrad binds it at start.
                        if std::mem::take(&mut self.onboarding.restart_at_end) {
                            start_daemon(true);
                        }
                    }
                    Some(Done::Refresh) => self.refresh(),
                    Some(Done::Reload) => {
                        self.save_now();
                        let _ = ipc::send(&Request::Reload);
                        self.refresh();
                    }
                    None => {}
                }
            }
        }

        // Editing a text clip.
        if self.edit.is_some() {
            let mut open = self.edit_open;
            let mut save = std::mem::take(&mut self.edit_save_key);
            let mut cancel = false;
            let editing = self.edit_open;
            let width = (s.width() - 32.0).min(460.0);
            let (_, text) = self.edit.as_mut().unwrap();
            modal(ctx, Id::new("edit"), &mut open, width, |ui| {
                ui.subheading(tr("Edit clip"));
                let w = ui.available_width();
                let resp = ui.add(TextEdit::new(text).rows(8).width(w));
                if editing {
                    ui.ctx.set_focus(Some(resp.id));
                }
                ui.horizontal_right(|ui| {
                    if ui.prominent_button(tr("Save")).tip(ui, tr("Save (Ctrl+Enter)")).clicked() {
                        save = true;
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        cancel = true;
                    }
                });
            });
            self.edit_open = open && !save && !cancel;
            if save && let Some((id, text)) = self.edit.clone() {
                let _ = ipc::send(&Request::Edit { id, text });
                self.refresh();
            }
            if !self.edit_open && !ctx.wants_repaint() {
                self.edit = None;
            }
        }

        // Asking before a delete (Shift skips this).
        if self.confirm_delete.is_some() {
            let n = self.confirm_delete.as_ref().map_or(0, |v| v.len());
            let title = if n == 1 { tr("Delete this clip?").to_string() } else { trf("Delete {n} clips?", &[("n", &n.to_string())]) };
            let mut open = self.confirm_open;
            let picked = alert(ctx, Id::new("confirm-delete"), &mut open, &title, tr("Enter deletes, Esc keeps.\nHold Shift to delete without asking."), &[tr("Cancel"), tr("Delete")]);
            self.confirm_open = open;
            if picked == Some(1)
                && let Some(ids) = self.confirm_delete.take()
            {
                self.delete_now(&ids);
                self.refresh();
            }
            if !self.confirm_open && !ctx.wants_repaint() {
                self.confirm_delete = None;
            }
        }

        self.footer(ctx, footer);
        self.handle_actions(ctx);
        // A list opened just now widens the window in this frame already.
        self.widen(ctx);

        // Save settings shortly after the last change.
        let now = ctx.time;
        if self.dirty {
            if self.dirty_at == 0.0 {
                self.dirty_at = now;
            }
            if now - self.dirty_at > 0.6 {
                self.dirty_at = 0.0;
                self.save_now();
                self.dark = style::is_dark(&self.cfg);
            } else {
                ctx.request_repaint();
            }
        }
    }
}

/// The first frame of a GIF, written as a PNG next to the other runtime
/// files, for pasting it as a still picture.
fn still_frame(gif: &std::path::Path, id: u64) -> Result<std::path::PathBuf, String> {
    let img = image::open(gif).map_err(|e| e.to_string())?;
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join("klistra");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = dir.join(format!("still-{id}.png"));
    img.save(&out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Renders every page with sample data to PNG files, without a window or
/// daemon. Used during development: `klistra --capture DIR`.
pub fn capture(dir: &std::path::Path, dark: bool) -> Result<(), String> {
    if let Ok(l) = std::env::var("KLISTRA_LANG") {
        crate::i18n::set(&l);
    }
    // Renders show the look with blur, as on Plasma.
    style::set_blur(true);
    use klistra_core::ClipData;
    use rust_glass::headless::Headless;
    use rust_glass::input::{Event, Modifiers};
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let now = klistra_core::now_ms();
    let text = |id: u64, t: &str, src: &str, ago_s: i64, pinned: bool| Clip {
        id,
        data: ClipData::Text { text: t.into() },
        hash: id,
        created: now - ago_s * 1000,
        last_used: now - ago_s * 1000,
        uses: if id % 3 == 0 { 2 } else { 0 },
        pinned,
        pin_order: id as i64,
        source: Some(src.into()),
        truncated: false,
        ocr: None,
        label: None,
        secret: None,
        expires: None,
    };
    let sample_png = dir.join("sample.png");
    let img = image::RgbaImage::from_fn(320, 200, |x, y| image::Rgba([(x * 255 / 320) as u8, (y * 255 / 200) as u8, 180, 255]));
    img.save(&sample_png).map_err(|e| e.to_string())?;
    let data_dir = dir.join("data");
    std::fs::create_dir_all(data_dir.join("images")).map_err(|e| e.to_string())?;
    std::fs::copy(&sample_png, data_dir.join("images/sample.png")).map_err(|e| e.to_string())?;
    // An animated GIF: a dot going round.
    {
        let f = std::fs::File::create(data_dir.join("images/sample.gif")).map_err(|e| e.to_string())?;
        let mut enc = image::codecs::gif::GifEncoder::new(f);
        enc.set_repeat(image::codecs::gif::Repeat::Infinite).map_err(|e| e.to_string())?;
        let frames = (0..8).map(|k| {
            let a = k as f32 / 8.0 * std::f32::consts::TAU;
            let (cx, cy) = (80.0 + 40.0 * a.cos(), 60.0 + 35.0 * a.sin());
            let img = image::RgbaImage::from_fn(160, 120, |x, y| {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                if d < 16.0 { image::Rgba([255, 200, 40, 255]) } else { image::Rgba([60, 40, (100 + y) as u8, 255]) }
            });
            image::Frame::from_parts(img, 0, 0, image::Delay::from_numer_denom_ms(90, 1))
        });
        enc.encode_frames(frames).map_err(|e| e.to_string())?;
    }
    let clips = vec![
        text(9, "Meeting moved to Thursday 14:00, room Älvsjö", "org.kde.kmail2", 40, true),
        text(8, "https://github.com/MasterKPG/rust-glass", "firefox", 90, false),
        Clip { id: 7, data: ClipData::Image { file: "sample.png".into(), width: 320, height: 200, bytes: 1000 }, hash: 7, created: now - 300_000, last_used: now - 300_000, uses: 0, pinned: false, pin_order: 0, source: Some("spectacle".into()), truncated: false, ocr: Some("Quarterly report draft, invoice 4711 due Thursday\nAcme AB, Storgatan 12, 111 22 Stockholm\nTotal 12 400 kr incl. VAT".into()), label: None, secret: None, expires: None },
        Clip { id: 10, data: ClipData::Image { file: "sample.gif".into(), width: 160, height: 120, bytes: 9000 }, hash: 10, created: now - 400_000, last_used: now - 400_000, uses: 0, pinned: false, pin_order: 0, source: Some("GIFs".into()), truncated: false, ocr: None, label: Some("dancing cat".into()), secret: None, expires: None },
        Clip { id: 1 << 60, data: ClipData::Text { text: "ghp_aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789".into() }, hash: 11, created: now - 20_000, last_used: now - 20_000, uses: 0, pinned: false, pin_order: 0, source: Some("firefox".into()), truncated: false, ocr: None, label: None, secret: Some("GitHub token".into()), expires: Some(now + 9 * 60_000) },
        text(6, "fn main() {\n    println!(\"Hello, världen\");\n}", "code", 600, false),
        text(5, "hello world", "konsole", 4000, false),
        text(4, "Anna Lindqvist\nSveavägen 12\n113 50 Stockholm", "thunderbird", 9000, true),
        text(3, "SELECT id, name FROM users WHERE active = true ORDER BY created_at DESC;", "dbeaver", 20000, false),
        text(2, "Utklippshanteraren sparar text och bilder lokalt.", "kate", 90000, false),
    ];
    let mut cfg = Config::default();
    cfg.onboarded = true;
    cfg.ui.theme = if dark { klistra_core::config::ThemeMode::Dark } else { klistra_core::config::ThemeMode::Light };
    cfg.plugins.gifs.enabled = true;
    // Two changed settings, so the settings shots show their reset marks.
    cfg.ui.performance = klistra_core::config::Performance::Fast;
    cfg.history.max_items = 250;
    cfg.plugins.emoji.recent = ["👍", "😂", "❤️", "🎉", "🙏", "🔥"].map(String::from).to_vec();
    let status = Status { backend: "wayland".into(), items: clips.len(), hotkey: "Meta+V".into(), paste_ready: true, version: env!("CARGO_PKG_VERSION").into(), ..Default::default() };
    let ppp: f32 = std::env::var("KLISTRA_PPP").ok().and_then(|v| v.parse().ok()).unwrap_or(2.0);
    let (w, h) = (cfg.ui.width as u32, cfg.ui.height as u32);
    let suffix = if dark { "dark" } else { "light" };
    // KLISTRA_CAPTURE_ONLY=text renders only the shots whose name has `text`.
    let only = std::env::var("KLISTRA_CAPTURE_ONLY").unwrap_or_default();
    let wanted = |name: &str| only.is_empty() || name.contains(only.as_str());
    let shot = |name: &str, setup: &dyn Fn(&mut KlistraApp), events: &[Vec<Event>]| -> Result<(), String> {
        if !wanted(name) {
            return Ok(());
        }
        // The format list widens the popup to 780 pt.
        let w = if name.starts_with("formats-many") { 780 } else { w };
        let mut app = KlistraApp::new(Page::Main, cfg.clone(), clips.clone(), status.clone(), data_dir.clone(), true);
        app.offline = true;
        setup(&mut app);
        let mut hl = Headless::new((w as f32 * ppp) as u32, (h as f32 * ppp) as u32, ppp)?;
        app.setup(&mut hl.ctx);
        hl.step(&mut app, 1.0 / 60.0, &[Event::Focus(true)]);
        for ev in events {
            hl.step(&mut app, 1.0 / 60.0, ev);
        }
        hl.settle(&mut app, 1.0);
        std::thread::sleep(std::time::Duration::from_millis(250));
        hl.settle(&mut app, 2.0);
        let px = hl.pixels();
        let out = dir.join(format!("{name}-{suffix}.png"));
        image::RgbaImage::from_raw((w as f32 * ppp) as u32, (h as f32 * ppp) as u32, px).ok_or("bad pixel buffer")?.save(&out).map_err(|e| e.to_string())?;
        println!("{}", out.display());
        Ok(())
    };
    let none = |_: &mut KlistraApp| {};
    let key = |k: Key| vec![Event::Key(k)];
    let shift = Modifiers { shift: true, ..Default::default() };
    shot("history", &none, &[key(Key::Down)])?;
    shot("history-bottom-up", &|a| a.cfg.ui.newest_at_bottom = true, &[key(Key::Down)])?;
    shot("density-compact", &|a| a.cfg.ui.density = klistra_core::config::Density::Compact, &[key(Key::Down)])?;
    shot("density-spacious", &|a| a.cfg.ui.density = klistra_core::config::Density::Spacious, &[key(Key::Down)])?;
    // Right click on a row: its menu, as wide as its longest row.
    let mut menu = vec![vec![Event::PointerMoved(vec2(200.0, 200.0))], vec![Event::SecondaryDown]];
    menu.extend((0..40).map(|_| Vec::new()));
    shot("row-menu", &none, &menu)?;
    // Delete on a row: the prompt (Enter deletes, Shift+Del skips it).
    let mut del = vec![key(Key::Down), key(Key::Delete)];
    del.extend((0..40).map(|_| Vec::new()));
    shot("delete-prompt", &none, &del)?;
    // Ctrl+E on a row, then typing: the text goes into the editor, not the search.
    let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
    let mut edit = vec![key(Key::Down), vec![Event::Modifiers(ctrl)], key(Key::Char('e')), vec![Event::Modifiers(Modifiers::default())]];
    edit.extend((0..10).map(|_| Vec::new()));
    edit.push(vec![Event::Text(" (typed)".into())]);
    edit.extend((0..30).map(|_| Vec::new()));
    shot("edit-typing", &none, &edit)?;
    // Right click, then Esc: the menu closes and the list stays.
    let mut menu_esc = menu.clone();
    menu_esc.push(key(Key::Escape));
    menu_esc.extend((0..40).map(|_| Vec::new()));
    shot("row-menu-esc", &none, &menu_esc)?;
    shot("search", &none, &[vec![Event::Text("wor".into())]])?;
    shot("search-gif", &none, &[vec![Event::Text("cat".into())]])?;
    // The Paste as list of that GIF: the GIF, or its first frame as a still.
    shot("gif-formats", &none, &[vec![Event::Text("cat".into())], vec![], vec![], vec![Event::Modifiers(shift)], key(Key::Enter), vec![Event::Modifiers(Modifiers::default())], vec![], key(Key::Down)])?;
    // Shift+Enter, Esc, quickly three times over: the list opens again each
    // time (a list still fading out once took the Shift+Enter and pasted).
    let mut again = Vec::new();
    for k in 0..3 {
        again.extend([vec![Event::Modifiers(shift)], key(Key::Enter), vec![Event::Modifiers(Modifiers::default())]]);
        again.extend((0..if k < 2 { 4 } else { 30 }).map(|_| Vec::new()));
        if k < 2 {
            again.push(key(Key::Escape));
            again.extend((0..3).map(|_| Vec::new()));
        }
    }
    shot("formats-again", &none, &again)?;
    shot("formats", &none, &[key(Key::Down), key(Key::Down), key(Key::Down), key(Key::Down), vec![Event::Modifiers(shift)], key(Key::Enter), vec![Event::Modifiers(Modifiers::default())]])?;
    shot("formats-moved", &none, &[key(Key::Down), key(Key::Down), key(Key::Down), key(Key::Down), vec![Event::Modifiers(shift)], key(Key::Enter), vec![Event::Modifiers(Modifiers::default())], vec![], key(Key::Down), key(Key::Down), key(Key::Down)])?;
    let pick = vec![vec![Event::Modifiers(shift)], key(Key::Down), key(Key::Down), key(Key::Down), vec![Event::Modifiers(Modifiers::default())]];
    shot("picked", &none, &pick)?;
    let mut many = pick.clone();
    many.extend([vec![Event::Modifiers(shift)], key(Key::Enter), vec![Event::Modifiers(Modifiers::default())]]);
    shot("formats-many", &none, &many)?;
    shot("image-formats", &none, &[key(Key::Down), key(Key::Down), vec![Event::Modifiers(shift)], key(Key::Enter), vec![Event::Modifiers(Modifiers::default())]])?;
    // Rest the pointer on the image thumbnail (third row).
    let mut rest = vec![vec![Event::PointerMoved(vec2(110.0, 300.0))]];
    rest.extend((0..50).map(|_| Vec::new()));
    shot("image-hover", &none, &rest)?;
    // The same, then a wheel turn over the preview: it zooms in.
    rest.push(vec![Event::PointerMoved(vec2(230.0, 290.0)), Event::Scroll(vec2(0.0, 300.0))]);
    rest.extend((0..5).map(|_| Vec::new()));
    shot("image-zoom", &none, &rest)?;
    // Pointer resting on the first row, then arrow keys: only the selected row shows its icons.
    shot("keyboard-nav", &none, &[vec![Event::PointerMoved(vec2(200.0, 150.0))], vec![], key(Key::Down), key(Key::Down)])?;
    shot("favorites", &|a| a.tab = "favorites", &[])?;
    shot("templates", &|a| a.tab = "templates", &[])?;
    shot("emoji", &|a| a.tab = "emoji", &[])?;
    shot("emoji-search", &|a| a.tab = "emoji", &[vec![Event::Text("hjärta".into())]])?;
    // Jump to the food group, then search: the results start at the top.
    let jump = vec2(180.0, 137.0);
    shot("emoji-jump-search", &|a| a.tab = "emoji", &[vec![Event::PointerMoved(jump)], vec![Event::PointerDown], vec![Event::PointerUp], vec![], vec![], vec![Event::Text("bear".into())]])?;
    shot("gifs", &|a| a.tab = "gifs", &[])?;
    // For the README: made-up clips of a working day, with where and when
    // they were copied.
    let find = |id: u64| clips.iter().find(|c| c.id == id).cloned().expect("sample clip");
    let mut readme = vec![
        text(109, "Can we move the design review to Thursday at 14:00?", "slack", 8, false),
        find(1 << 60),
        text(108, "https://www.rust-lang.org/learn", "firefox", 180, false),
        find(7),
        text(107, "git rebase -i origin/main", "konsole", 720, false),
        find(10),
        text(106, "{ \"order\": 4711, \"status\": \"shipped\", \"items\": 3 }", "code", 2400, false),
        text(105, "Anna Lindqvist\nSveavägen 12\n113 50 Stockholm", "thunderbird", 7200, true),
        text(104, "Thanks, I'll send the invoice tomorrow.", "thunderbird", 86_400, false),
    ];
    readme[3].created = now - 300_000;
    readme[5].created = now - 1_200_000;
    // The default look; only the clips are different.
    let readme_setup = |a: &mut KlistraApp| a.clips = readme.clone();
    shot("readme-hero", &readme_setup, &[])?;
    let mut fmt = vec![key(Key::Down); 6];
    fmt.extend([vec![Event::Modifiers(shift)], key(Key::Enter), vec![Event::Modifiers(Modifiers::default())], vec![], vec![]]);
    // Down to "JSON, indented", so the preview shows it laid out.
    fmt.extend(std::iter::repeat_n(key(Key::Down), 10));
    shot("readme-paste-as", &readme_setup, &fmt)?;
    shot("readme-search", &readme_setup, &[vec![Event::Text("invoice".into())]])?;
    shot("readme-picked", &readme_setup, &[vec![Event::Modifiers(shift)], key(Key::Down), key(Key::Down), key(Key::Down), vec![Event::Modifiers(Modifiers::default())]])?;
    shot("readme-emoji", &|a: &mut KlistraApp| {
        readme_setup(a);
        a.tab = "emoji";
    }, &[])?;
    shot("symbols", &|a| {
        a.cfg.plugins.symbols.enabled = true;
        a.tab = "symbols";
    }, &[])?;
    shot("kaomoji", &|a| {
        a.cfg.plugins.kaomoji.enabled = true;
        a.tab = "kaomoji";
    }, &[])?;
    shot("cjk", &|a| {
        a.cfg.plugins.cjk.enabled = true;
        a.tab = "cjk";
    }, &[])?;
    // Each theme, on the history.
    for t in crate::themes::THEMES {
        let id = t.id;
        let accent = t.accent;
        shot(&format!("theme-{id}"), &move |a: &mut KlistraApp| {
            a.cfg.ui.look = id.into();
            a.cfg.ui.accent = accent.into();
        }, &[key(Key::Down)])?;
    }
    // The settings window, a few pages.
    for (name, page) in [("settings-general", settings::Page::General), ("settings-appearance", settings::Page::Appearance), ("settings-clipboard", settings::Page::Plugin("history")), ("settings-emoji", settings::Page::Plugin("emoji")), ("settings-privacy", settings::Page::Privacy), ("settings-font", settings::Page::Appearance)] {
        if !wanted(name) {
            continue;
        }
        let mut c = cfg.clone();
        if name == "settings-font" {
            c.ui.font = "DejaVu Serif".into();
        }
        let mut app = settings::SettingsApp::new(c, status.clone(), page).offline();
        let (sw, sh) = (920u32, 660u32);
        let mut hl = Headless::new((sw as f32 * ppp) as u32, (sh as f32 * ppp) as u32, ppp)?;
        app.setup(&mut hl.ctx);
        hl.settle(&mut app, 1.0);
        // Scroll a little, so the scroll bar shows in the picture.
        let scroll = match name {
            "settings-appearance" | "settings-privacy" => 0.0,
            "settings-font" => -700.0,
            _ => -160.0,
        };
        hl.step(&mut app, 1.0 / 60.0, &[Event::PointerMoved(vec2(600.0, 400.0)), Event::Scroll(vec2(0.0, scroll))]);
        for _ in 0..20 {
            hl.step(&mut app, 1.0 / 60.0, &[]);
        }
        let px = hl.pixels();
        let out = dir.join(format!("{name}-{suffix}.png"));
        image::RgbaImage::from_raw((sw as f32 * ppp) as u32, (sh as f32 * ppp) as u32, px).ok_or("bad pixel buffer")?.save(&out).map_err(|e| e.to_string())?;
        println!("{}", out.display());
    }
    shot("onboarding", &|a| a.page = Page::Onboarding, &[])?;
    shot("onboarding-shortcut", &|a| {
        a.page = Page::Onboarding;
        a.onboarding.step = 1;
    }, &[])?;
    shot("onboarding-practice", &|a| {
        a.page = Page::Onboarding;
        a.onboarding.step = 2;
    }, &[key(Key::Down), key(Key::Down), key(Key::Enter)])?;
    shot("onboarding-tabs", &|a| {
        a.page = Page::Onboarding;
        a.onboarding.step = 3;
    }, &[])?;
    // The permissions step with Tesseract in English only, on a desktop with
    // Swedish formats: it offers the Swedish language data.
    // SAFETY: capture runs single threaded, before any other thread reads the environment.
    unsafe { std::env::set_var("LC_TIME", "sv_SE.UTF-8") };
    shot("onboarding-ocr", &|a| {
        a.page = Page::Onboarding;
        a.onboarding.step = 4;
        a.cfg.onboarded = false;
        a.status.ocr_languages = vec!["eng".into()];
    }, &[])?;
    Ok(())
}
