//! X11 clipboard: XFixes tells when the CLIPBOARD owner changes, the
//! content is fetched with ConvertSelection (with INCR for large data), and
//! klipp serves its own selections from SelectionRequest events. The same
//! connection grabs the hotkey and reads the active window's class.

use std::collections::{HashMap, VecDeque};
use std::os::fd::AsRawFd;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{self, ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

use crate::clipboard::{self, Capture, Cmd, Commands, Data, OWN_MIME, Offer};
use crate::wayland::Limits;

struct Atoms {
    clipboard: Atom,
    primary: Atom,
    targets: Atom,
    incr: Atom,
    prop: Atom,
    utf8: Atom,
    net_active: Atom,
    wm_class: Atom,
    atom: Atom,
}

pub struct Hotkey {
    pub keysym: u32,
    pub mods: ModMask,
}

/// Parses `SUPER+V`, `CTRL+ALT+V` and similar.
pub fn parse_hotkey(s: &str) -> Option<Hotkey> {
    let mut mods = ModMask::from(0u16);
    let mut keysym = None;
    for part in s.split('+').map(|p| p.trim().to_ascii_uppercase()) {
        match part.as_str() {
            "SUPER" | "META" | "LOGO" | "WIN" => mods |= ModMask::M4,
            "CTRL" | "CONTROL" => mods |= ModMask::CONTROL,
            "ALT" => mods |= ModMask::M1,
            "SHIFT" => mods |= ModMask::SHIFT,
            k if k.chars().count() == 1 => keysym = Some(k.chars().next()?.to_ascii_lowercase() as u32),
            _ => return None,
        }
    }
    Some(Hotkey { keysym: keysym?, mods })
}

fn intern(c: &RustConnection, name: &str) -> Result<Atom, String> {
    Ok(c.intern_atom(false, name.as_bytes()).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?.atom)
}

struct X {
    c: RustConnection,
    win: Window,
    root: Window,
    a: Atoms,
    names: HashMap<Atom, String>,
    /// Formats klipp serves, for CLIPBOARD and PRIMARY separately.
    owned: Option<Vec<Offer>>,
    owned_primary: Option<Vec<Offer>>,
    /// Events that arrived while waiting for a conversion, handled afterwards.
    pending: VecDeque<Event>,
}

impl X {
    fn name(&mut self, atom: Atom) -> String {
        if let Some(n) = self.names.get(&atom) {
            return n.clone();
        }
        let n = self
            .c
            .get_atom_name(atom)
            .ok()
            .and_then(|r| r.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.name).into_owned())
            .unwrap_or_default();
        self.names.insert(atom, n.clone());
        n
    }

    fn active_class(&self) -> Option<String> {
        let w = self.c.get_property(false, self.root, self.a.net_active, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?;
        let w = w.value32()?.next()?;
        let class = self.c.get_property(false, w, self.a.wm_class, AtomEnum::STRING, 0, 256).ok()?.reply().ok()?;
        let parts: Vec<String> = class.value.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect();
        parts.last().cloned()
    }

    /// Waits for the SelectionNotify of a conversion, handling INCR.
    fn convert(&mut self, target: Atom, max: usize) -> Option<Vec<u8>> {
        self.c.convert_selection(self.win, self.a.clipboard, target, self.a.prop, CURRENT_TIME).ok()?;
        self.c.flush().ok()?;
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let ev = self.wait_event(deadline)?;
            if let Event::SelectionNotify(n) = ev
                && n.requestor == self.win
                && n.selection == self.a.clipboard
                && n.target == target
            {
                if n.property == NONE {
                    return None;
                }
                let r = self.c.get_property(true, self.win, self.a.prop, AtomEnum::ANY, 0, u32::MAX / 4).ok()?.reply().ok()?;
                if r.type_ != self.a.incr {
                    return Some(r.value);
                }
                // INCR: chunks arrive as new values of the property.
                let mut out = Vec::new();
                self.c.flush().ok()?;
                loop {
                    let ev = self.wait_event(Instant::now() + Duration::from_secs(3))?;
                    if let Event::PropertyNotify(p) = &ev
                        && p.atom == self.a.prop
                        && p.state == Property::NEW_VALUE
                    {
                        let r = self.c.get_property(true, self.win, self.a.prop, AtomEnum::ANY, 0, u32::MAX / 4).ok()?.reply().ok()?;
                        self.c.flush().ok()?;
                        if r.value.is_empty() {
                            return Some(out);
                        }
                        out.extend_from_slice(&r.value);
                        if out.len() > max {
                            return None;
                        }
                    } else {
                        self.defer(ev);
                    }
                }
            } else {
                self.defer(ev);
            }
        }
    }

    /// While a conversion runs, requests for klipp's own selection are served
    /// right away; owner changes and hotkey presses wait for the main loop.
    fn defer(&mut self, ev: Event) {
        match ev {
            Event::SelectionRequest(_) | Event::SelectionClear(_) => self.other_event(ev),
            Event::SelectionNotify(_) | Event::PropertyNotify(_) => {}
            ev => self.pending.push_back(ev),
        }
    }

    fn wait_event(&mut self, deadline: Instant) -> Option<Event> {
        loop {
            if let Ok(Some(e)) = self.c.poll_for_event() {
                return Some(e);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            clipboard::poll(&[self.c.stream().as_raw_fd()], left.as_millis() as i32);
        }
    }

    /// Serves requests for a selection klipp owns.
    fn other_event(&mut self, ev: Event) {
        match ev {
            Event::SelectionRequest(req) => {
                let mut prop = if req.property == NONE { req.target } else { req.property };
                let offers = if req.selection == self.a.primary { self.owned_primary.clone() } else { self.owned.clone() }.unwrap_or_default();
                if req.target == self.a.targets {
                    let mut atoms = vec![self.a.targets];
                    for o in &offers {
                        if let Ok(a) = intern(&self.c, &o.mime) {
                            atoms.push(a);
                        }
                    }
                    let _ = self.c.change_property32(PropMode::REPLACE, req.requestor, prop, self.a.atom, &atoms);
                } else {
                    let name = self.name(req.target);
                    // Without INCR, a reply must fit in one request.
                    let limit = x11rb::connection::RequestConnection::maximum_request_bytes(&self.c).saturating_sub(4096);
                    match offers.iter().find(|o| o.mime == name) {
                        Some(o) if o.data.len() > limit => {
                            log::warn!("{} bytes is too large to serve without INCR", o.data.len());
                            prop = NONE;
                        }
                        Some(o) => {
                            let _ = self.c.change_property8(PropMode::REPLACE, req.requestor, prop, req.target, &o.data);
                        }
                        None => prop = NONE,
                    }
                }
                let notify = SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: req.time,
                    requestor: req.requestor,
                    selection: req.selection,
                    target: req.target,
                    property: prop,
                };
                let _ = self.c.send_event(false, req.requestor, EventMask::NO_EVENT, notify);
                let _ = self.c.flush();
            }
            Event::SelectionClear(e) => {
                if e.selection == self.a.primary {
                    self.owned_primary = None;
                } else if e.selection == self.a.clipboard {
                    self.owned = None;
                }
            }
            _ => {}
        }
    }

    fn grab(&self, hk: &Hotkey) -> Result<Keycode, String> {
        let setup = self.c.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = self.c.get_keyboard_mapping(min, max - min + 1).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?;
        let per = map.keysyms_per_keycode as usize;
        let code = map
            .keysyms
            .chunks(per)
            .position(|syms| syms.contains(&hk.keysym))
            .map(|i| min + i as u8)
            .ok_or("key not on the keyboard")?;
        // Also grab with Caps Lock and Num Lock, which X counts as modifiers.
        for extra in [0u16, u16::from(ModMask::LOCK), u16::from(ModMask::M2), u16::from(ModMask::LOCK | ModMask::M2)] {
            self.c
                .grab_key(true, self.root, hk.mods | ModMask::from(extra), code, GrabMode::ASYNC, GrabMode::ASYNC)
                .map_err(|e| e.to_string())?
                .check()
                .map_err(|_| "the key is grabbed by another program".to_string())?;
        }
        Ok(code)
    }
}

/// Runs the X11 watcher on this thread. `hotkeys` are tried in order; the
/// first that can be grabbed calls `on_hotkey`.
pub fn run(
    captures: Sender<Capture>,
    cmds: Commands,
    limits: Limits,
    hotkeys: Vec<String>,
    on_hotkey: Arc<dyn Fn() + Send + Sync>,
    grabbed: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<(), String> {
    let (c, screen) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let root = c.setup().roots[screen].root;
    let win = c.generate_id().map_err(|e| e.to_string())?;
    c.create_window(0, win, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE))
        .map_err(|e| e.to_string())?;
    c.xfixes_query_version(5, 0).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?;
    let a = Atoms {
        clipboard: intern(&c, "CLIPBOARD")?,
        primary: AtomEnum::PRIMARY.into(),
        targets: intern(&c, "TARGETS")?,
        incr: intern(&c, "INCR")?,
        prop: intern(&c, "_KLIPP_SELECTION")?,
        utf8: intern(&c, "UTF8_STRING")?,
        net_active: intern(&c, "_NET_ACTIVE_WINDOW")?,
        wm_class: AtomEnum::WM_CLASS.into(),
        atom: AtomEnum::ATOM.into(),
    };
    let _ = a.utf8;
    c.xfixes_select_selection_input(win, a.clipboard, SelectionEventMask::SET_SELECTION_OWNER).map_err(|e| e.to_string())?;
    c.flush().map_err(|e| e.to_string())?;
    let mut x = X { c, win, root, a, names: HashMap::new(), owned: None, owned_primary: None, pending: VecDeque::new() };
    log::info!("watching the clipboard through X11 XFixes");

    let mut hotkey_code = None;
    for h in &hotkeys {
        if let Some(hk) = parse_hotkey(h) {
            match x.grab(&hk) {
                Ok(code) => {
                    hotkey_code = Some((code, hk.mods));
                    grabbed(h.clone());
                    log::info!("hotkey {h} grabbed");
                    break;
                }
                Err(e) => log::warn!("hotkey {h}: {e}"),
            }
        }
    }

    loop {
        let next = match x.pending.pop_front() {
            Some(ev) => Some(ev),
            None => x.c.poll_for_event().map_err(|e| e.to_string())?,
        };
        let ev = match next {
            Some(ev) => ev,
            None => {
                let ready = clipboard::poll(&[x.c.stream().as_raw_fd(), cmds.wake.as_raw_fd()], -1);
                if ready[1] {
                    cmds.drain_wake();
                    while let Ok(Cmd::Set { offers, primary }) = cmds.rx.try_recv() {
                        x.owned = Some(offers.clone());
                        let _ = x.c.set_selection_owner(x.win, x.a.clipboard, CURRENT_TIME);
                        if primary {
                            x.owned_primary = Some(offers);
                            let _ = x.c.set_selection_owner(x.win, x.a.primary, CURRENT_TIME);
                        }
                        let _ = x.c.flush();
                    }
                }
                continue;
            }
        };
        match ev {
            Event::XfixesSelectionNotify(n) if n.owner != x.win && n.owner != NONE => {
                let source = x.active_class();
                let Some(raw) = x.convert(x.a.targets, 64 * 1024) else { continue };
                let mimes: Vec<String> = raw.chunks_exact(4).map(|b| u32::from_ne_bytes(b.try_into().unwrap())).collect::<Vec<_>>().into_iter().map(|t| x.name(t)).collect();
                if mimes.iter().any(|m| m == OWN_MIME) {
                    continue;
                }
                let concealed = limits.respect_hints && klipp_core::secrets::concealed(&mimes);
                let Some((mime, image)) = clipboard::choose(&mimes) else { continue };
                if concealed && (image || !limits.keep_concealed.load(std::sync::atomic::Ordering::Relaxed)) {
                    log::info!("skipped a clip marked secret by its owner");
                    continue;
                }
                if image && !limits.images {
                    continue;
                }
                let target = intern(&x.c, mime)?;
                let max = if image { limits.max_image } else { limits.max_text };
                let Some(bytes) = x.convert(target, max) else { continue };
                let data = if image { Data::Png(bytes) } else { Data::Text(String::from_utf8_lossy(&bytes).into_owned()) };
                let _ = captures.send(Capture { data, mimes, source, concealed });
            }
            Event::KeyPress(k) if hotkey_code.is_some_and(|(code, _)| code == k.detail) => on_hotkey(),
            ev => x.other_event(ev),
        }
    }
}

#[allow(dead_code)]
fn _assert_xfixes(_: xfixes::SelectionNotifyEvent) {}

/// Brings klipp's popup forward on X11 once it is mapped: keeps it off the
/// taskbar and above other windows, and asks for focus the way a taskbar
/// does (source 2). Window managers with focus stealing prevention, such as
/// Cinnamon's Muffin, refuse an app's own request from a background process,
/// and the popup would close again as soon as it lost the focus it never had.
pub fn present(class: &str, timeout: Duration, at_pointer: bool) {
    let Ok((c, screen)) = x11rb::connect(None) else { return };
    let root = c.setup().roots[screen].root;
    let atom = |name: &str| c.intern_atom(false, name.as_bytes()).ok()?.reply().ok().map(|r| r.atom);
    let (Some(list), Some(state), Some(skip_taskbar), Some(skip_pager), Some(above), Some(active)) = (
        atom("_NET_CLIENT_LIST"),
        atom("_NET_WM_STATE"),
        atom("_NET_WM_STATE_SKIP_TASKBAR"),
        atom("_NET_WM_STATE_SKIP_PAGER"),
        atom("_NET_WM_STATE_ABOVE"),
        atom("_NET_ACTIVE_WINDOW"),
    ) else {
        return;
    };
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(w) = find_by_class(&c, root, list, class) {
            if at_pointer {
                move_to_pointer(&c, root, w);
            }
            let send = |kind: Atom, data: [u32; 5]| {
                let ev = ClientMessageEvent::new(32, w, kind, data);
                let _ = c.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev);
            };
            // 1 = add; the last field says the request comes from a pager.
            send(state, [1, skip_taskbar, skip_pager, 2, 0]);
            send(state, [1, above, 0, 2, 0]);
            send(active, [2, CURRENT_TIME, 0, 0, 0]);
            let _ = c.flush();
            log::debug!("presented window {w:#x} ({class})");
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Puts the window's corner near the pointer, inside the screen.
fn move_to_pointer(c: &RustConnection, root: Window, w: Window) {
    let (Some(p), Some(g), Some(r)) = (
        c.query_pointer(root).ok().and_then(|r| r.reply().ok()),
        c.get_geometry(w).ok().and_then(|r| r.reply().ok()),
        c.get_geometry(root).ok().and_then(|r| r.reply().ok()),
    ) else {
        return;
    };
    let (sw, sh, ww, wh) = (r.width as i32, r.height as i32, g.width as i32, g.height as i32);
    let x = (p.root_x as i32 - 24).clamp(8, (sw - ww - 8).max(8));
    let y = (p.root_y as i32 - 24).clamp(8, (sh - wh - 8).max(8));
    let _ = c.configure_window(w, &ConfigureWindowAux::new().x(x).y(y));
}

fn find_by_class(c: &RustConnection, root: Window, list: Atom, class: &str) -> Option<Window> {
    let clients = c.get_property(false, root, list, AtomEnum::WINDOW, 0, 4096).ok()?.reply().ok()?;
    clients.value32()?.find(|&w| {
        c.get_property(false, w, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)
            .ok()
            .and_then(|r| r.reply().ok())
            .is_some_and(|r| r.value.split(|b| *b == 0).any(|part| part == class.as_bytes()))
    })
}
