//! klistrad: the part of klistra that always runs.
//!
//! It watches the clipboard, filters secrets, keeps the history, listens for
//! the hotkey and pastes. It has no window and uses no GPU; the popup (`klistra`)
//! is started when the hotkey is pressed and exits after pasting.

mod clipboard;
mod dbus;
mod focused;
mod kde;
mod ocr;
mod tray;
mod paste;
mod wayland;
mod x11;

use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use klistra_core::clip::content_hash;
use klistra_core::config::{Config, PasteKey};
use klistra_core::ipc::{self, Content, Reply, Request, Status};
use klistra_core::secrets::SecretFilter;
use klistra_core::store::Store;
use klistra_core::{ClipData, paths};

use clipboard::{Capture, Data, Offer};

pub struct Inner {
    pub cfg: Config,
    pub store: Store,
    pub filter: SecretFilter,
    paused: bool,
}

pub struct Daemon {
    pub inner: Mutex<Inner>,
    clip: OnceLock<clipboard::Handle>,
    keyboard: Mutex<Option<paste::Keyboard>>,
    /// Whether `keyboard` was set up; read without waiting for a paste.
    paste_ready: std::sync::atomic::AtomicBool,
    /// Counts paste requests; a paste thread sends its key only while its
    /// request is the newest, so two quick pastes paste once.
    paste_gen: std::sync::atomic::AtomicU64,
    /// Window class of the active window, from KWin or X11.
    active: Mutex<Option<String>>,
    ui: Mutex<Option<(u32, Instant)>>,
    hotkey: Mutex<String>,
    backend: Mutex<String>,
    problems: Mutex<Vec<String>>,
    /// Session bus, for reloading the KWin script when settings change.
    bus: OnceLock<zbus::blocking::Connection>,
    /// Keys and tokens kept for a while, in memory only. Newest first.
    secrets: Mutex<Vec<klistra_core::Clip>>,
    next_secret: std::sync::atomic::AtomicU64,
    /// Images waiting for text recognition.
    ocr: OnceLock<std::sync::mpsc::Sender<u64>>,
    ocr_state: Mutex<ocr::State>,
}

impl Daemon {
    fn new() -> Daemon {
        let cfg = Config::load();
        let filter = SecretFilter::new(&cfg.privacy.patterns, cfg.privacy.entropy_check);
        let mut store = Store::open(&paths::data_dir());
        store.set_memory_items(cfg.history.memory_items);
        store.prune(&cfg.history);
        let ocr_state = ocr::State::probe(&cfg.ocr);
        Daemon {
            inner: Mutex::new(Inner { cfg, store, filter, paused: false }),
            clip: OnceLock::new(),
            keyboard: Mutex::new(None),
            paste_ready: std::sync::atomic::AtomicBool::new(false),
            paste_gen: std::sync::atomic::AtomicU64::new(0),
            active: Mutex::new(None),
            ui: Mutex::new(None),
            hotkey: Mutex::new(String::new()),
            backend: Mutex::new("none".into()),
            problems: Mutex::new(Vec::new()),
            ocr: OnceLock::new(),
            ocr_state: Mutex::new(ocr_state),
            secrets: Mutex::new(Vec::new()),
            bus: OnceLock::new(),
            // Far above the history's ids, so the two never collide.
            next_secret: std::sync::atomic::AtomicU64::new(1 << 60),
        }
    }

    /// Keeps a secret in memory until it expires. Copying it again renews it.
    fn keep_secret(&self, text: String, why: String, source: Option<String>, minutes: u32) {
        let now = klistra_core::now_ms();
        let expires = now + minutes as i64 * 60_000;
        let mut v = self.secrets.lock().unwrap();
        v.retain(|c| c.expires.is_some_and(|e| e > now));
        if let Some(c) = v.iter_mut().find(|c| c.text() == Some(text.as_str())) {
            c.last_used = now;
            c.expires = Some(expires);
        } else {
            let id = self.next_secret.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            v.push(klistra_core::Clip {
                id,
                data: ClipData::Text { text },
                hash: id,
                created: now,
                last_used: now,
                uses: 0,
                pinned: false,
                pin_order: 0,
                source,
                truncated: false,
                ocr: None,
                label: None,
                secret: Some(why),
                expires: Some(expires),
            });
        }
        v.sort_by(|a, b| b.last_used.cmp(&a.last_used));
    }

    /// Secrets that have not expired yet, newest first.
    fn live_secrets(&self) -> Vec<klistra_core::Clip> {
        let now = klistra_core::now_ms();
        let mut v = self.secrets.lock().unwrap();
        v.retain(|c| c.expires.is_some_and(|e| e > now));
        v.clone()
    }

    fn secret(&self, id: u64) -> Option<klistra_core::Clip> {
        self.live_secrets().into_iter().find(|c| c.id == id)
    }

    /// Queues an image for text recognition, if OCR is on.
    fn queue_ocr(&self, id: u64) {
        if let Some(tx) = self.ocr.get() {
            let _ = tx.send(id);
        }
    }

    /// Queues every image without text yet (after OCR is turned on).
    fn backfill_ocr(&self) {
        let ids: Vec<u64> = {
            let g = self.inner.lock().unwrap();
            if !g.cfg.ocr.enabled {
                return;
            }
            g.store.images_without_ocr(500).into_iter().map(|(id, _)| id).collect()
        };
        for id in ids {
            self.queue_ocr(id);
        }
    }

    fn problem(&self, p: impl Into<String>) {
        let p = p.into();
        log::warn!("{p}");
        self.problems.lock().unwrap().push(p);
    }

    fn capture(&self, c: Capture) {
        log::debug!("clip offered as {:?}", c.mimes);
        // Lock order: `active` is never held while taking `inner`.
        let active = self.active.lock().unwrap().clone();
        let source = c.source.or(active).or_else(focused::focused_app);
        let mut g = self.inner.lock().unwrap();
        let inner = &mut *g;
        if inner.paused {
            log::debug!("paused, clip ignored");
            return;
        }
        // What makes a clip a secret; every secret is handled the same way.
        let why = if c.concealed {
            Some("Password manager".to_string())
        } else if source.as_deref().is_some_and(|s| inner.cfg.is_secret_app(s)) {
            Some("Secret app".to_string())
        } else if let Data::Text(text) = &c.data
            && inner.cfg.privacy.filter_patterns
        {
            inner.filter.check(text)
        } else {
            None
        };
        if let Some(why) = why {
            let minutes = inner.cfg.privacy.keep_secrets_minutes;
            drop(g);
            match c.data {
                Data::Text(text) if minutes > 0 && !text.trim().is_empty() => {
                    log::info!("secret ({why}), kept in memory for {minutes} min");
                    self.keep_secret(text, why, source, minutes);
                }
                Data::Text(_) => log::info!("secret ({why}), not kept"),
                _ => log::info!("secret image ({why}), not kept"),
            }
            return;
        }
        match c.data {
            Data::Text(text) => {
                if inner.cfg.history.ignore_blank && text.trim().is_empty() {
                    return;
                }
                if text.len() > inner.cfg.history.max_text_bytes {
                    return;
                }
                inner.store.add_text(text, source, &inner.cfg.history);
            }
            Data::Png(png) => {
                if !inner.cfg.history.save_images || png.len() > inner.cfg.history.max_image_bytes {
                    return;
                }
                let Some((w, h)) = clipboard::png_size(&png) else { return };
                match inner.store.add_image(&png, w, h, content_hash(&png), source, &inner.cfg.history) {
                    Ok(klistra_core::store::Added::New(id)) if inner.cfg.ocr.enabled => {
                        drop(g);
                        self.queue_ocr(id);
                    }
                    Ok(_) => {}
                    Err(e) => log::error!("saving image: {e}"),
                }
            }
        }
    }

    fn status(&self) -> Status {
        let ocr = self.ocr_state.lock().unwrap().clone();
        let g = self.inner.lock().unwrap();
        Status {
            ocr: ocr.describe(g.cfg.ocr.enabled),
            ocr_languages: ocr.languages,
            disk_bytes: g.store.disk_bytes(),
            paused: g.paused,
            backend: self.backend.lock().unwrap().clone(),
            items: g.store.len(),
            hotkey: self.hotkey.lock().unwrap().clone(),
            paste_ready: self.paste_ready.load(std::sync::atomic::Ordering::Relaxed),
            version: env!("CARGO_PKG_VERSION").into(),
            problems: self.problems.lock().unwrap().clone(),
            blur: self.bus.get().is_some_and(dbus::kwin_blur),
        }
    }

    /// A GIF chosen in the GIF tab also goes into the history, as a GIF.
    fn keep_gif(&self, content: &Content) {
        let Content::File { path, mime, label, text } = content else { return };
        if mime != "image/gif" {
            return;
        }
        let Ok(bytes) = self.read_file(path) else { return };
        // The logical screen size from the GIF header.
        let (w, h) = if bytes.len() >= 10 && bytes.starts_with(b"GIF") {
            (u16::from_le_bytes([bytes[6], bytes[7]]) as u32, u16::from_le_bytes([bytes[8], bytes[9]]) as u32)
        } else {
            return;
        };
        let hash = klistra_core::clip::content_hash(&bytes);
        let mut g = self.inner.lock().unwrap();
        let cfg = g.cfg.history.clone();
        match g.store.add_image_file(&bytes, "gif", w, h, hash, Some("GIFs".into()), label.clone(), &cfg) {
            Ok(klistra_core::store::Added::New(id) | klistra_core::store::Added::Existing(id)) => {
                if let Some(url) = text.as_deref().filter(|t| t.starts_with("http")) {
                    g.store.set_url(id, url);
                }
            }
            Err(e) => log::warn!("keeping the GIF: {e}"),
        }
    }

    /// Reads a file named in a request: only a regular file, and no larger
    /// than the image size limit.
    fn read_file(&self, path: &str) -> Result<Vec<u8>, String> {
        use std::io::Read;
        let max = self.inner.lock().unwrap().cfg.history.max_image_bytes;
        let f = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
        let meta = f.metadata().map_err(|e| format!("{path}: {e}"))?;
        if !meta.is_file() {
            return Err(format!("{path}: not a file"));
        }
        if meta.len() > max as u64 {
            return Err(format!("{path}: larger than the image size limit ({} MB)", max / (1024 * 1024)));
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        f.take(max as u64 + 1).read_to_end(&mut bytes).map_err(|e| format!("{path}: {e}"))?;
        if bytes.len() > max {
            return Err(format!("{path}: larger than the image size limit"));
        }
        Ok(bytes)
    }

    fn offers_for(&self, content: &Content) -> Result<Vec<Offer>, String> {
        Ok(match content {
            Content::Text { text } => clipboard::text_offers(text),
            Content::Clip { id } if let Some(secret) = self.secret(*id) => {
                let mut v = clipboard::text_offers(secret.text().unwrap_or(""));
                // Asks other clipboard managers not to keep it.
                v.push(Offer { mime: "x-kde-passwordManagerHint".into(), data: Arc::new(b"secret".to_vec()) });
                v
            }
            Content::Clip { id } => {
                let g = self.inner.lock().unwrap();
                let clip = g.store.get(*id).ok_or("no such clip")?;
                match &clip.data {
                    ClipData::Text { text } => clipboard::text_offers(text),
                    ClipData::Image { file, .. } if file.ends_with(".gif") => {
                        // A kept GIF pastes as the GIFs tab pastes it: the GIF,
                        // the file (apps that upload files take this) and its
                        // web address when known (chats show it as the GIF).
                        let path = g.store.image_path(file);
                        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                        let mut v = vec![
                            Offer { mime: "image/gif".into(), data: Arc::new(bytes) },
                            Offer { mime: "text/uri-list".into(), data: Arc::new(format!("file://{}\r\n", path.display()).into_bytes()) },
                        ];
                        if let Some(url) = g.store.url(*id) {
                            v.extend(clipboard::text_offers(&url));
                        }
                        v
                    }
                    ClipData::Image { file, .. } => {
                        let bytes = std::fs::read(g.store.image_path(file)).map_err(|e| e.to_string())?;
                        vec![Offer { mime: "image/png".into(), data: Arc::new(bytes) }]
                    }
                }
            }
            Content::File { path, mime, text, .. } => {
                let bytes = self.read_file(path)?;
                let mut v = vec![
                    Offer { mime: mime.clone(), data: Arc::new(bytes) },
                    Offer { mime: "text/uri-list".into(), data: Arc::new(format!("file://{path}\r\n").into_bytes()) },
                ];
                if let Some(t) = text {
                    v.extend(clipboard::text_offers(t));
                }
                v
            }
        })
    }

    fn paste(self: &Arc<Self>, content: Content, clip: Option<u64>, paste: bool, cursor_back: usize) -> Result<(), String> {
        let offers = self.offers_for(&content)?;
        let (primary, auto, key, delay, move_top) = {
            let g = self.inner.lock().unwrap();
            let c = &g.cfg;
            (c.paste.set_primary, c.paste.auto_paste, c.paste.key, c.paste.delay_ms, c.history.move_to_top_on_paste)
        };
        let handle = self.clip.get().ok_or("no clipboard backend")?;
        let generation = self.paste_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        handle.set(offers, primary);
        if let Some(id) = clip {
            self.inner.lock().unwrap().store.mark_used(id, move_top);
        }
        if !(paste && auto) {
            return Ok(());
        }
        let me = self.clone();
        let asked = Instant::now();
        std::thread::spawn(move || {
            // The popup closes after asking; wait until its window is gone and
            // focus is back on the window the user came from.
            // A resident popup only hides, so wait for it to report closed
            // (UiClosed) rather than for the process to end.
            let until = Instant::now() + Duration::from_millis(250);
            while let Some((pid, _)) = *me.ui.lock().unwrap() {
                if !alive(pid) || Instant::now() >= until {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let waited = asked.elapsed();
            std::thread::sleep(Duration::from_millis(delay));
            let active = me.active.lock().unwrap().clone().or_else(focused::focused_app);
            let terminal = active.is_some_and(|a| me.inner.lock().unwrap().cfg.is_terminal(&a));
            let key = if terminal && key == PasteKey::CtrlV { PasteKey::CtrlShiftV } else { key };
            let mut kb = me.keyboard.lock().unwrap();
            // A newer request has set the clipboard since: it pastes, not this one.
            if me.paste_gen.load(std::sync::atomic::Ordering::SeqCst) != generation {
                log::info!("paste skipped: a newer paste request came in");
                return;
            }
            if let Some(kb) = kb.as_mut() {
                if let Err(e) = kb.paste(key) {
                    log::error!("paste key: {e}");
                }
                log::info!("pasted {} ms after the request (popup gone after {} ms, then {delay} ms delay)", asked.elapsed().as_millis(), waited.as_millis());
                if cursor_back > 0 {
                    std::thread::sleep(Duration::from_millis(30));
                    let _ = kb.left(cursor_back);
                }
            }
        });
        Ok(())
    }

    /// Opens the popup, or closes it when it is open.
    fn toggle(self: &Arc<Self>) {
        // X11: help the window to the front once it is up (see x11::present).
        if self.backend.lock().unwrap().as_str() == "x11" {
            let at_pointer = self.inner.lock().unwrap().cfg.ui.follow_mouse;
            std::thread::spawn(move || x11::present("klistra", Duration::from_millis(1500), at_pointer));
        }
        // Performance mode Fast: the popup is loaded and toggles itself.
        if poke_resident("toggle") {
            return;
        }
        let mut ui = self.ui.lock().unwrap();
        if let Some((pid, started)) = *ui {
            if alive(pid) {
                // A second press while it starts up is a bounce, not a close.
                if started.elapsed() > Duration::from_millis(400) {
                    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
                    *ui = None;
                }
                return;
            }
        }
        let exe = ui_binary();
        match std::process::Command::new(&exe).spawn() {
            Ok(mut child) => {
                let pid = child.id();
                *ui = Some((pid, Instant::now()));
                let me = self.clone();
                std::thread::spawn(move || {
                    let _ = child.wait();
                    // Forget the pid once the process is gone, so a reused pid
                    // is never signalled.
                    let mut ui = me.ui.lock().unwrap();
                    if ui.is_some_and(|(p, _)| p == pid) {
                        *ui = None;
                    }
                });
            }
            Err(e) => log::error!("starting {}: {e}", exe.display()),
        }
    }

    fn handle(self: &Arc<Self>, req: Request) -> Reply {
        match req {
            Request::List => {
                let g = self.inner.lock().unwrap();
                let mut clips = self.live_secrets();
                clips.extend(g.store.list(500));
                let latest_text = g.store.latest_text().map(|t| t.chars().take(64 * 1024).collect());
                drop(g);
                Reply::List { clips, status: self.status(), data_dir: paths::data_dir().to_string_lossy().into_owned(), latest_text }
            }
            Request::Search { query, limit, fuzzy } => {
                let words = klistra_core::search::words(&query);
                let mut clips: Vec<_> = self
                    .live_secrets()
                    .into_iter()
                    .filter(|c| {
                        let hay = format!("{} {} {}", c.text().unwrap_or(""), c.secret.as_deref().unwrap_or(""), c.source.as_deref().unwrap_or("")).to_lowercase();
                        klistra_core::search::score(&hay, &words, false).is_some()
                    })
                    .collect();
                clips.extend(self.inner.lock().unwrap().store.search(&query, limit.clamp(1, 5000), fuzzy));
                Reply::Clips { clips }
            }
            Request::Get { id } => Reply::Clip { clip: self.secret(id).or_else(|| self.inner.lock().unwrap().store.get(id)) },
            Request::ReadText { id } => match ocr::text_of(self, id) {
                Ok(text) => Reply::Text { text },
                Err(message) => Reply::Error { message },
            },
            Request::PasteOcr { id, paste } => {
                // Reading can take a moment: answer now, paste when done.
                let me = self.clone();
                std::thread::spawn(move || match ocr::text_of(&me, id) {
                    Ok(text) if !text.trim().is_empty() => {
                        if let Err(e) = me.paste(Content::Text { text }, None, paste, 0) {
                            log::warn!("pasting the text of an image: {e}");
                        }
                    }
                    Ok(_) => log::info!("no text found in image {id}"),
                    Err(e) => log::warn!("reading image {id}: {e}"),
                });
                Reply::Ok
            }
            Request::Ocr { id } => {
                if self.ocr.get().is_none() || !self.ocr_state.lock().unwrap().available {
                    return Reply::Error { message: "OCR needs Tesseract (sudo apt install tesseract-ocr)".into() };
                }
                if let Some(tx) = self.ocr.get() {
                    let _ = tx.send(id);
                }
                Reply::Ok
            }
            Request::Paste { content, clip, paste, cursor_back } => match {
                self.keep_gif(&content);
                self.paste(content, clip, paste, cursor_back)
            } {
                Ok(()) => Reply::Ok,
                Err(message) => Reply::Error { message },
            },
            Request::Pin { id, .. } if self.secret(id).is_some() => {
                Reply::Error { message: "Keys and tokens are kept only for a while and cannot be favorites.".into() }
            }
            Request::Pin { id, pinned } => {
                self.inner.lock().unwrap().store.set_pinned(id, pinned);
                Reply::Ok
            }
            Request::ReorderPinned { ids } => {
                self.inner.lock().unwrap().store.reorder_pinned(&ids);
                Reply::Ok
            }
            Request::Edit { id, text } => {
                self.inner.lock().unwrap().store.edit_text(id, text);
                Reply::Ok
            }
            Request::Delete { id } if id >= 1 << 60 => {
                self.secrets.lock().unwrap().retain(|c| c.id != id);
                Reply::Ok
            }
            Request::Delete { id } => {
                self.inner.lock().unwrap().store.delete(id);
                Reply::Ok
            }
            Request::Clear { keep_pinned } => {
                self.secrets.lock().unwrap().clear();
                self.inner.lock().unwrap().store.clear(keep_pinned);
                Reply::Ok
            }
            Request::SetPaused { paused } => {
                self.inner.lock().unwrap().paused = paused;
                log::info!("recording {}", if paused { "paused" } else { "resumed" });
                Reply::Ok
            }
            Request::Toggle => {
                self.toggle();
                Reply::Ok
            }
            Request::UiOpened { pid } => {
                let mut ui = self.ui.lock().unwrap();
                if let Some((other, _)) = *ui
                    && other != pid
                    && alive(other)
                {
                    // Started again while open: treat as a toggle and close both.
                    unsafe { libc::kill(other as i32, libc::SIGTERM) };
                    *ui = None;
                    return Reply::Error { message: "already_open".into() };
                }
                *ui = Some((pid, Instant::now()));
                Reply::Ok
            }
            Request::UiClosed { pid } => {
                log::debug!("popup {pid} closed");
                let mut ui = self.ui.lock().unwrap();
                if ui.is_some_and(|(p, _)| p == pid) {
                    *ui = None;
                }
                Reply::Ok
            }
            Request::Reload => {
                let cfg = Config::load();
                *self.ocr_state.lock().unwrap() = ocr::State::probe(&cfg.ocr);
                let mut g = self.inner.lock().unwrap();
                g.filter = SecretFilter::new(&cfg.privacy.patterns, cfg.privacy.entropy_check);
                g.store.set_memory_items(cfg.history.memory_items);
                if cfg.privacy.keep_secrets_minutes == 0 {
                    self.secrets.lock().unwrap().clear();
                }
                wayland::LIMITS.set(&cfg);
                g.store.prune(&cfg.history);
                let fast = cfg.ui.performance.resident();
                // Placement and close animation live in the KWin script.
                let kwin = (cfg.ui.follow_mouse, cfg.ui.instant_close);
                g.cfg = cfg;
                drop(g);
                if fast {
                    preload_popup();
                }
                let on_kde = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase().contains("KDE");
                if on_kde
                    && std::env::var_os("WAYLAND_DISPLAY").is_some()
                    && let Some(bus) = self.bus.get()
                    && let Err(e) = dbus::load_kwin_script(bus, kwin.0, kwin.1)
                {
                    log::warn!("reloading the KWin script: {e}");
                }
                self.backfill_ocr();
                log::info!("configuration reloaded");
                Reply::Ok
            }
            Request::Status => Reply::Status(self.status()),
            Request::Quit => Reply::Ok,
        }
    }
}

struct TrayActions(Arc<Daemon>);

/// Starts the popup binary with arguments, detached.
fn spawn_ui(args: &[&str]) {
    match std::process::Command::new(ui_binary()).args(args).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => log::error!("starting the popup: {e}"),
    }
}

impl tray::Actions for TrayActions {
    fn toggle(&self) {
        self.0.toggle();
    }
    fn settings(&self) {
        spawn_ui(&["settings"]);
    }
    fn setup(&self) {
        spawn_ui(&["setup"]);
    }
    fn quit(&self) {
        poke_resident("quit");
        let _ = std::fs::remove_file(paths::socket());
        log::info!("quit from the tray");
        std::process::exit(0);
    }
}

struct DbusHooks(Arc<Daemon>);

impl dbus::Hooks for DbusHooks {
    fn active_window(&self, class: String, _caption: String) {
        *self.0.active.lock().unwrap() = Some(class);
    }
    fn toggle(&self) {
        self.0.toggle();
    }
    fn set_paused(&self, paused: bool) {
        self.0.inner.lock().unwrap().paused = paused;
    }
    fn paused(&self) -> bool {
        self.0.inner.lock().unwrap().paused
    }
    fn hotkey_bound(&self, description: String) {
        *self.0.hotkey.lock().unwrap() = description;
    }
}

/// Sends a command to a resident popup. True if one is listening.
fn poke_resident(cmd: &str) -> bool {
    use std::io::Write;
    match UnixStream::connect(paths::ui_socket()) {
        Ok(mut s) => s.write_all(format!("{cmd}\n").as_bytes()).is_ok(),
        Err(_) => false,
    }
}

/// In performance mode Fast, keeps a hidden popup loaded so the first
/// shortcut press is as fast as the rest.
fn preload_popup() {
    if poke_resident("ping") {
        return;
    }
    match std::process::Command::new(ui_binary()).arg("--hidden").spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => log::warn!("preloading the popup: {e}"),
    }
}

fn alive(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
        && std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
}

/// The popup binary: next to this one, else on the PATH.
fn ui_binary() -> PathBuf {
    if let Ok(p) = std::env::var("KLISTRA_UI") {
        return p.into();
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("klistra")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| "klistra".into())
}

fn serve(d: Arc<Daemon>, s: UnixStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let reply = match ipc::read_request(&s) {
        Ok(Request::Quit) => {
            let _ = ipc::write_reply(&s, &Reply::Ok);
            log::info!("quitting");
            let _ = std::fs::remove_file(paths::socket());
            std::process::exit(0);
        }
        Ok(req) => d.handle(req),
        Err(e) => Reply::Error { message: e.to_string() },
    };
    let _ = ipc::write_reply(&s, &reply);
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("klistrad {}: clipboard history daemon\n\nUsage: klistrad [--replace]\n\nControl it with `klistra <command>`; see `klistra --help`.", env!("CARGO_PKG_VERSION"));
        return;
    }
    paths::migrate_from_klipp();
    let sock = paths::socket();
    if UnixStream::connect(&sock).is_ok() {
        if args.iter().any(|a| a == "--replace") {
            let _ = ipc::send(&Request::Quit);
            std::thread::sleep(Duration::from_millis(200));
        } else {
            eprintln!("klistrad is already running");
            std::process::exit(1);
        }
    }
    let _ = std::fs::remove_file(&sock);
    let listener = match UnixListener::bind(&sock) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("cannot listen on {}: {e}", sock.display());
            std::process::exit(1);
        }
    };
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600));

    let d = Arc::new(Daemon::new());
    match paste::Keyboard::new() {
        Ok(k) => {
            *d.keyboard.lock().unwrap() = Some(k);
            d.paste_ready.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        Err(e) => d.problem(format!("uinput: {e}. Pasting needs write access to /dev/uinput; klistra will only copy.")),
    }

    {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = d.ocr.set(tx);
        let d2 = d.clone();
        std::thread::Builder::new().name("ocr".into()).spawn(move || ocr::worker(d2, rx)).unwrap();
        d.backfill_ocr();
    }

    {
        // Expired keys leave memory within half a minute, whether or not
        // anyone looks at the list.
        let d = d.clone();
        std::thread::Builder::new()
            .name("secrets".into())
            .spawn(move || loop {
                std::thread::sleep(Duration::from_secs(30));
                d.live_secrets();
            })
            .unwrap();
    }

    let (handle, cmds) = clipboard::channel();
    let _ = d.clip.set(handle);
    let (cap_tx, cap_rx) = std::sync::mpsc::channel::<Capture>();
    {
        let d = d.clone();
        std::thread::Builder::new().name("capture".into()).spawn(move || {
            for c in cap_rx {
                d.capture(c);
            }
        }).unwrap();
    }

    let cfg = d.inner.lock().unwrap().cfg.clone();
    wayland::LIMITS.set(&cfg);
    let limits = &wayland::LIMITS;
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let kde = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase().contains("KDE");

    // Session bus: service, KWin script, portal shortcut.
    match dbus::connect(Arc::new(DbusHooks(d.clone()))) {
        Ok(conn) => {
            let _ = d.bus.set(conn.clone());
            if wayland && kde && let Err(e) = dbus::load_kwin_script(&conn, cfg.ui.follow_mouse, cfg.ui.instant_close) {
                d.problem(format!("KWin script: {e}"));
            }
            if kde && let Err(e) = kde::ensure_window_rule(&conn) {
                log::warn!("KWin window rule: {e}");
            }
            if cfg.ui.tray_icon && let Err(e) = tray::start(&conn, Arc::new(TrayActions(d.clone()))) {
                log::warn!("tray icon: {e}");
            }
            // Sway and Hyprland bind keys in their own config and have no
            // shortcut portal; the onboarding adds the binding there.
            let own_config = if std::env::var_os("SWAYSOCK").is_some() {
                Some("Sway")
            } else if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
                Some("Hyprland")
            } else {
                None
            };
            if let Some(wm) = own_config {
                *d.hotkey.lock().unwrap() = format!("set in {wm}'s config");
            } else if wayland && cfg.hotkey.use_portal {
                let d2 = d.clone();
                let trigger = cfg.hotkey.trigger.clone();
                let portal_conn = conn.clone();
                std::thread::Builder::new().name("portal".into()).spawn(move || {
                    if let Err(e) = dbus::global_shortcut(&portal_conn, &trigger, Arc::new(DbusHooks(d2.clone()))) {
                        d2.problem(format!("global shortcut: {e}. Bind `klistra toggle` to a key in the system settings."));
                    }
                }).unwrap();
            }
            // Keep the connection, and with it the service, alive for the
            // whole run, whatever happens to the portal session.
            std::mem::forget(conn);
        }
        Err(e) => d.problem(format!("session bus: {e}")),
    }

    {
        let d = d.clone();
        std::thread::Builder::new().name("clipboard".into()).spawn(move || {
            let active: wayland::ActiveApp = { Arc::new(|| None) };
            // GNOME has no data control protocol; its X11 bridge (XWayland)
            // still sees every copy, so watch that instead.
            let xwayland = wayland && std::env::var_os("DISPLAY").is_some() && !wayland::has_data_control();
            let result = if wayland && !xwayland {
                *d.backend.lock().unwrap() = "wayland".into();
                wayland::run(cap_tx.clone(), cmds, limits, active)
            } else if xwayland {
                *d.backend.lock().unwrap() = "xwayland".into();
                log::info!("no data control protocol: watching the clipboard through XWayland");
                // Key grabs on XWayland only work while an X window has focus,
                // so the shortcut comes from the portal or the desktop.
                x11::run(cap_tx, cmds, limits, Vec::new(), Arc::new(|| {}), Arc::new(|_| {}))
            } else {
                *d.backend.lock().unwrap() = "x11".into();
                let d2 = d.clone();
                let d3 = d.clone();
                x11::run(cap_tx, cmds, limits, vec![cfg.hotkey.trigger.clone(), cfg.hotkey.fallback.clone()], Arc::new(move || d2.toggle()), Arc::new(move |h| *d3.hotkey.lock().unwrap() = h))
            };
            if let Err(e) = result {
                *d.backend.lock().unwrap() = "none".into();
                d.problem(format!("clipboard watcher stopped: {e}"));
            }
        }).unwrap();
    }

    // A popup loaded by an earlier daemon may be an older build: replace it.
    if poke_resident("quit") {
        std::thread::sleep(Duration::from_millis(150));
    }
    if cfg.ui.performance.resident() {
        preload_popup();
    }
    log::info!("klistrad {} listening on {}", env!("CARGO_PKG_VERSION"), sock.display());
    for s in listener.incoming().flatten() {
        let d = d.clone();
        std::thread::spawn(move || serve(d, s));
    }
}
