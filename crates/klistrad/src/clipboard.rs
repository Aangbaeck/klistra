//! What the clipboard backends share: captured content, offers to serve,
//! the command channel and the MIME preferences.

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

/// Offered by klistra's own selections, so the watcher skips them.
pub const OWN_MIME: &str = "application/x-klistra-source";

pub const TEXT_MIMES: &[&str] = &["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];

/// Content read from the clipboard.
#[derive(Debug)]
pub enum Data {
    Text(String),
    Png(Vec<u8>),
}

#[derive(Debug)]
pub struct Capture {
    pub data: Data,
    /// Every MIME type (or X11 target) the owner offered.
    pub mimes: Vec<String>,
    /// Application that owned the selection, when known.
    pub source: Option<String>,
    /// Flagged as secret by a password manager.
    pub concealed: bool,
}

/// One format of a selection that klistra owns.
#[derive(Clone, Debug)]
pub struct Offer {
    pub mime: String,
    pub data: Arc<Vec<u8>>,
}

pub fn text_offers(text: &str) -> Vec<Offer> {
    let data = Arc::new(text.as_bytes().to_vec());
    TEXT_MIMES.iter().map(|m| Offer { mime: m.to_string(), data: data.clone() }).collect()
}

#[derive(Debug)]
pub enum Cmd {
    /// Become the clipboard owner with these formats.
    Set { offers: Vec<Offer>, primary: bool },
}

/// Sends commands to a backend thread and wakes its poll loop.
#[derive(Clone)]
pub struct Handle {
    tx: Sender<Cmd>,
    wake: Arc<OwnedFd>,
}

impl Handle {
    pub fn set(&self, mut offers: Vec<Offer>, primary: bool) {
        offers.push(Offer { mime: OWN_MIME.into(), data: Arc::new(b"1".to_vec()) });
        let _ = self.tx.send(Cmd::Set { offers, primary });
        let one = [1u8];
        unsafe { libc::write(self.wake.as_raw_fd(), one.as_ptr().cast(), 1) };
    }
}

/// The receiving side, owned by the backend thread.
pub struct Commands {
    pub rx: Receiver<Cmd>,
    pub wake: OwnedFd,
}

impl Commands {
    /// Empties the wake pipe after poll reported it readable.
    pub fn drain_wake(&self) {
        let mut buf = [0u8; 64];
        while unsafe { libc::read(self.wake.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
    }
}

pub fn channel() -> (Handle, Commands) {
    let (tx, rx) = std::sync::mpsc::channel();
    let (r, w) = pipe().expect("pipe");
    set_nonblocking(&r);
    (Handle { tx, wake: Arc::new(w) }, Commands { rx, wake: r })
}

pub fn pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

pub fn set_nonblocking(fd: &OwnedFd) {
    unsafe {
        let fl = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
        libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, fl | libc::O_NONBLOCK);
    }
}

/// Waits until one of the descriptors is readable. Returns which ones.
pub fn poll(fds: &[i32], timeout_ms: i32) -> Vec<bool> {
    let mut p: Vec<libc::pollfd> = fds.iter().map(|fd| libc::pollfd { fd: *fd, events: libc::POLLIN, revents: 0 }).collect();
    let n = unsafe { libc::poll(p.as_mut_ptr(), p.len() as _, timeout_ms) };
    if n <= 0 {
        return vec![false; fds.len()];
    }
    p.iter().map(|p| p.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0).collect()
}

/// Reads a pipe to its end, giving up after `max` bytes or `timeout_ms` of silence.
pub fn read_all(fd: OwnedFd, max: usize, timeout_ms: i32) -> Option<Vec<u8>> {
    set_nonblocking(&fd);
    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if !poll(&[fd.as_raw_fd()], timeout_ms)[0] {
            log::debug!("clipboard read timed out");
            return None;
        }
        let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        match n {
            0 => return Some(out),
            n if n > 0 => {
                out.extend_from_slice(&buf[..n as usize]);
                if out.len() > max {
                    log::info!("clip larger than {max} bytes, skipped");
                    return None;
                }
            }
            _ => {
                let e = std::io::Error::last_os_error();
                if e.kind() != std::io::ErrorKind::WouldBlock && e.kind() != std::io::ErrorKind::Interrupted {
                    return None;
                }
            }
        }
    }
}

/// Writes all bytes to a pipe, then closes it. Used to serve requests. Gives
/// up when the reader takes no data for 5 seconds, so a client that never
/// reads cannot keep a thread forever.
pub fn write_all(fd: OwnedFd, data: &[u8]) {
    set_nonblocking(&fd);
    let mut off = 0;
    while off < data.len() {
        let n = unsafe { libc::write(fd.as_raw_fd(), data[off..].as_ptr().cast(), data.len() - off) };
        if n > 0 {
            off += n as usize;
            continue;
        }
        let e = std::io::Error::last_os_error();
        match e.kind() {
            std::io::ErrorKind::Interrupted => continue,
            std::io::ErrorKind::WouldBlock => {
                let mut p = libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLOUT, revents: 0 };
                if unsafe { libc::poll(&mut p, 1, 5000) } <= 0 {
                    log::debug!("clipboard reader stalled, giving up");
                    return;
                }
            }
            _ => return,
        }
    }
}

/// Which format to read from an offer: text first, then PNG.
pub fn choose(mimes: &[String]) -> Option<(&'static str, bool)> {
    for t in TEXT_MIMES {
        if mimes.iter().any(|m| m == t) {
            return Some((t, false));
        }
    }
    if mimes.iter().any(|m| m == "image/png") {
        return Some(("image/png", true));
    }
    None
}

/// Width and height from a PNG header.
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let w = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(png[20..24].try_into().ok()?);
    Some((w, h))
}
