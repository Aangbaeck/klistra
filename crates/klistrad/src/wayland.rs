//! Wayland clipboard through `ext-data-control-v1`, with
//! `wlr-data-control-unstable-v1` as fallback for older compositors.
//!
//! The two protocols are identical apart from their names, so the code is
//! written once in a macro and instantiated for each.

use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::mpsc::Sender;

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};

use crate::clipboard::{self, Capture, Cmd, Commands, Data, OWN_MIME, Offer};

/// Limits for reading, from the config. Shared with the watcher threads and
/// updated when the settings are reloaded.
pub struct Limits {
    max_text: AtomicUsize,
    max_image: AtomicUsize,
    images: AtomicBool,
    /// Clips flagged by password managers are treated as secrets (config
    /// `respect_password_hints`).
    respect_hints: AtomicBool,
    /// Read flagged clips, to keep them for a while in memory. False while
    /// secrets are not kept at all: then flagged clips are never read.
    keep_concealed: AtomicBool,
}

/// The limits the watchers read; set from the config at start and on reload.
pub static LIMITS: Limits = Limits {
    max_text: AtomicUsize::new(0),
    max_image: AtomicUsize::new(0),
    images: AtomicBool::new(false),
    respect_hints: AtomicBool::new(true),
    keep_concealed: AtomicBool::new(false),
};

impl Limits {
    pub fn set(&self, cfg: &klistra_core::config::Config) {
        self.max_text.store(cfg.history.max_text_bytes, Relaxed);
        self.max_image.store(cfg.history.max_image_bytes, Relaxed);
        self.images.store(cfg.history.save_images, Relaxed);
        self.respect_hints.store(cfg.privacy.respect_password_hints, Relaxed);
        self.keep_concealed.store(cfg.privacy.keep_secrets_minutes > 0, Relaxed);
    }

    pub fn max_text(&self) -> usize {
        self.max_text.load(Relaxed)
    }

    pub fn max_image(&self) -> usize {
        self.max_image.load(Relaxed)
    }

    pub fn images(&self) -> bool {
        self.images.load(Relaxed)
    }

    pub fn respect_hints(&self) -> bool {
        self.respect_hints.load(Relaxed)
    }

    pub fn keep_concealed(&self) -> bool {
        self.keep_concealed.load(Relaxed)
    }
}

pub type ActiveApp = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// Shared state of the event loop.
struct St<O, S> {
    /// MIME types of offers as they arrive, by object id.
    offers: HashMap<wayland_client::backend::ObjectId, Vec<String>>,
    captures: Sender<Capture>,
    limits: &'static Limits,
    active: ActiveApp,
    /// Selection that klistra owns, kept alive until replaced or cancelled.
    current: Option<S>,
    current_primary: Option<S>,
    _o: std::marker::PhantomData<O>,
    finished: bool,
}

fn handle_selection<O: Proxy + Send + 'static>(
    offers: &mut HashMap<wayland_client::backend::ObjectId, Vec<String>>,
    offer: O,
    receive: impl FnOnce(&O, &str, std::os::fd::BorrowedFd<'_>),
    destroy: impl FnOnce(&O) + Send + 'static,
    conn_flush: impl FnOnce(),
    captures: &Sender<Capture>,
    limits: &'static Limits,
    source: Option<String>,
) {
    let mimes = offers.remove(&offer.id()).unwrap_or_default();
    if mimes.iter().any(|m| m == OWN_MIME) || mimes.is_empty() {
        destroy(&offer);
        return;
    }
    let Some((mime, image)) = clipboard::choose(&mimes) else {
        log::debug!("no readable format in {mimes:?}");
        destroy(&offer);
        return;
    };
    // A secret marked by a password manager is read only when secrets are
    // kept for a while, and then only as text.
    let concealed = limits.respect_hints() && klistra_core::secrets::concealed(&mimes);
    if concealed && (image || !limits.keep_concealed()) {
        log::info!("skipped a clip marked secret by its owner");
        destroy(&offer);
        return;
    }
    if image && !limits.images() {
        destroy(&offer);
        return;
    }
    let Ok((r, w)) = clipboard::pipe() else {
        destroy(&offer);
        return;
    };
    receive(&offer, mime, w.as_fd());
    drop(w);
    conn_flush();
    let captures = captures.clone();
    let max = if image { limits.max_image() } else { limits.max_text() };
    std::thread::spawn(move || {
        let bytes = clipboard::read_all(r, max, 3000);
        destroy(&offer);
        let Some(bytes) = bytes else { return };
        let data = if image {
            Data::Png(bytes)
        } else {
            match String::from_utf8(bytes) {
                Ok(s) => Data::Text(s),
                Err(e) => Data::Text(String::from_utf8_lossy(e.as_bytes()).into_owned()),
            }
        };
        let _ = captures.send(Capture { data, mimes, source, concealed });
    });
}

macro_rules! impl_protocol {
    ($name:ident, $proto:literal, $maxv:literal, $primary_since:literal, $mgr:ty, $dev:ty, $off:ty, $src:ty, $devmod:ident, $offmod:ident, $srcmod:ident) => {
        pub fn $name(conn: Connection, captures: Sender<Capture>, cmds: Commands, limits: &'static Limits, active: ActiveApp) -> Result<(), String> {
            let (globals, mut queue): (_, EventQueue<St<$off, $src>>) = registry_queue_init(&conn).map_err(|e| e.to_string())?;
            let qh = queue.handle();
            let mgr: $mgr = globals.bind(&qh, 1..=$maxv, ()).map_err(|_| concat!($proto, " is not offered by the compositor").to_string())?;
            let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=9, ()).map_err(|_| "no seat".to_string())?;
            let _device = mgr.get_data_device(&seat, &qh, ());
            log::info!("watching the clipboard through {}", $proto);
            let mut st = St::<$off, $src> {
                offers: HashMap::new(),
                captures,
                limits,
                active,
                current: None,
                current_primary: None,
                _o: std::marker::PhantomData,
                finished: false,
            };
            loop {
                queue.flush().map_err(|e| e.to_string())?;
                queue.dispatch_pending(&mut st).map_err(|e| e.to_string())?;
                if st.finished {
                    return Err("the data control device was destroyed".into());
                }
                let Some(guard) = queue.prepare_read() else { continue };
                let ready = clipboard::poll(&[guard.connection_fd().as_raw_fd(), cmds.wake.as_raw_fd()], -1);
                if ready[0] {
                    if let Err(e) = guard.read() {
                        if !matches!(e, wayland_client::backend::WaylandError::Io(ref io) if io.kind() == std::io::ErrorKind::WouldBlock) {
                            return Err(e.to_string());
                        }
                    }
                } else {
                    drop(guard);
                }
                if ready[1] {
                    cmds.drain_wake();
                }
                while let Ok(cmd) = cmds.rx.try_recv() {
                    match cmd {
                        Cmd::Set { offers, primary } => {
                            let make = || {
                                let s = mgr.create_data_source(&qh, Arc::new(offers.clone()));
                                for o in &offers {
                                    s.offer(o.mime.clone());
                                }
                                s
                            };
                            let s = make();
                            _device.set_selection(Some(&s));
                            if let Some(old) = st.current.replace(s) {
                                old.destroy();
                            }
                            if primary && mgr.version() >= $primary_since {
                                let p = make();
                                _device.set_primary_selection(Some(&p));
                                if let Some(old) = st.current_primary.replace(p) {
                                    old.destroy();
                                }
                            }
                        }
                    }
                }
            }
        }

        impl Dispatch<$mgr, ()> for St<$off, $src> {
            fn event(_: &mut Self, _: &$mgr, _: <$mgr as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }

        impl Dispatch<$dev, ()> for St<$off, $src> {
            fn event(st: &mut Self, _: &$dev, ev: <$dev as Proxy>::Event, _: &(), conn: &Connection, _: &QueueHandle<Self>) {
                use $devmod::Event;
                match ev {
                    Event::DataOffer { id } => {
                        st.offers.insert(id.id(), Vec::new());
                    }
                    Event::Selection { id: Some(offer) } => {
                        let source = (st.active)();
                        let c = conn.clone();
                        handle_selection(
                            &mut st.offers,
                            offer,
                            |o, mime, fd| o.receive(mime.to_string(), fd),
                            |o| o.destroy(),
                            move || {
                                let _ = c.flush();
                            },
                            &st.captures,
                            st.limits,
                            source,
                        );
                    }
                    Event::Selection { id: None } => {}
                    Event::PrimarySelection { id: Some(offer) } => {
                        st.offers.remove(&offer.id());
                        offer.destroy();
                    }
                    Event::Finished => st.finished = true,
                    _ => {}
                }
            }

            event_created_child!(St<$off, $src>, $dev, [
                $devmod::EVT_DATA_OFFER_OPCODE => ($off, ()),
            ]);
        }

        impl Dispatch<$off, ()> for St<$off, $src> {
            fn event(st: &mut Self, offer: &$off, ev: <$off as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                if let $offmod::Event::Offer { mime_type } = ev {
                    st.offers.entry(offer.id()).or_default().push(mime_type);
                }
            }
        }

        impl Dispatch<$src, Arc<Vec<Offer>>> for St<$off, $src> {
            fn event(st: &mut Self, src: &$src, ev: <$src as Proxy>::Event, offers: &Arc<Vec<Offer>>, _: &Connection, _: &QueueHandle<Self>) {
                match ev {
                    $srcmod::Event::Send { mime_type, fd } => {
                        if let Some(o) = offers.iter().find(|o| o.mime == mime_type) {
                            let data = o.data.clone();
                            std::thread::spawn(move || clipboard::write_all(fd, &data));
                        }
                    }
                    $srcmod::Event::Cancelled => {
                        if st.current.as_ref() == Some(src) {
                            st.current = None;
                        }
                        if st.current_primary.as_ref() == Some(src) {
                            st.current_primary = None;
                        }
                        src.destroy();
                    }
                    _ => {}
                }
            }
        }
    };
}

impl<O, S> Dispatch<wl_registry::WlRegistry, GlobalListContents> for St<O, S> {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl<O, S> Dispatch<wl_seat::WlSeat, ()> for St<O, S> {
    fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

mod ext {
    use super::*;
    use wayland_protocols::ext::data_control::v1::client::{
        ext_data_control_device_v1 as dev, ext_data_control_manager_v1 as mgr, ext_data_control_offer_v1 as off,
        ext_data_control_source_v1 as src,
    };
    impl_protocol!(run, "ext-data-control-v1", 1, 1, mgr::ExtDataControlManagerV1, dev::ExtDataControlDeviceV1, off::ExtDataControlOfferV1, src::ExtDataControlSourceV1, dev, off, src);
}

mod wlr {
    use super::*;
    use wayland_protocols_wlr::data_control::v1::client::{
        zwlr_data_control_device_v1 as dev, zwlr_data_control_manager_v1 as mgr, zwlr_data_control_offer_v1 as off,
        zwlr_data_control_source_v1 as src,
    };
    impl_protocol!(run, "wlr-data-control-unstable-v1", 2, 2, mgr::ZwlrDataControlManagerV1, dev::ZwlrDataControlDeviceV1, off::ZwlrDataControlOfferV1, src::ZwlrDataControlSourceV1, dev, off, src);
}

/// Name of the protocol that will be used, or `None` if neither is offered.
pub fn probe(conn: &Connection) -> Option<&'static str> {
    struct P;
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for P {
        fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }
    let (globals, _q) = registry_queue_init::<P>(conn).ok()?;
    let names: Vec<String> = globals.contents().clone_list().into_iter().map(|g| g.interface).collect();
    if names.iter().any(|n| n == "ext_data_control_manager_v1") {
        Some("ext-data-control-v1")
    } else if names.iter().any(|n| n == "zwlr_data_control_manager_v1") {
        Some("wlr-data-control-unstable-v1")
    } else {
        None
    }
}

/// Whether the compositor offers a data control protocol (GNOME's does not).
pub fn has_data_control() -> bool {
    Connection::connect_to_env().ok().is_some_and(|c| probe(&c).is_some())
}

/// Runs the watcher on this thread until the connection fails.
pub fn run(captures: Sender<Capture>, cmds: Commands, limits: &'static Limits, active: ActiveApp) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    match probe(&conn) {
        Some("ext-data-control-v1") => ext::run(conn, captures, cmds, limits, active),
        Some(_) => wlr::run(conn, captures, cmds, limits, active),
        None => Err("the compositor offers no data control protocol".into()),
    }
}
