//! Protocol between the popup (and the command line) and the daemon:
//! one JSON object per line over a Unix socket, one request and one reply
//! per connection.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use crate::clip::Clip;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// History (previews) and daemon state, for the popup.
    List,
    /// Clips matching a query, through the full text index.
    Search {
        query: String,
        #[serde(default = "default_limit")]
        limit: usize,
        #[serde(default)]
        fuzzy: bool,
    },
    /// One whole clip, with all of its text.
    Get { id: u64 },
    /// Read the text in an image clip now.
    Ocr { id: u64 },
    /// The text in an image clip, read now if it was not yet.
    ReadText { id: u64 },
    /// Paste the text in an image clip, reading it first if needed.
    PasteOcr {
        id: u64,
        #[serde(default = "yes")]
        paste: bool,
    },
    /// Put content on the clipboard and, unless `paste` is false, send the
    /// paste key to the window that had focus before the popup.
    Paste {
        content: Content,
        /// Mark this history clip as used (moves it to the top).
        #[serde(default)]
        clip: Option<u64>,
        #[serde(default = "yes")]
        paste: bool,
        /// Press Left this many times after pasting (template `{cursor}`).
        #[serde(default)]
        cursor_back: usize,
    },
    Pin { id: u64, pinned: bool },
    ReorderPinned { ids: Vec<u64> },
    Edit { id: u64, text: String },
    Delete { id: u64 },
    Clear { keep_pinned: bool },
    SetPaused { paused: bool },
    /// Open the popup, or close it if it is open.
    Toggle,
    /// The popup tells the daemon it is open, so the hotkey closes it.
    UiOpened { pid: u32 },
    UiClosed { pid: u32 },
    /// Re-read the configuration file.
    Reload,
    Status,
    Quit,
}

fn yes() -> bool {
    true
}

fn default_limit() -> usize {
    500
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Text { text: String },
    /// An image clip from the history, by id.
    Clip { id: u64 },
    /// A file to offer with its MIME type, plus optional text for apps that
    /// do not take the file (used for GIFs: the file and its link). `label`:
    /// words kept with the clip to find it again (the GIF search), never pasted.
    File {
        path: String,
        mime: String,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        label: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Status {
    pub paused: bool,
    pub backend: String,
    pub items: usize,
    pub hotkey: String,
    pub paste_ready: bool,
    pub version: String,
    /// OCR state, such as "ready (eng, swe)" or "off".
    #[serde(default)]
    pub ocr: String,
    /// Bytes of history on disk (database and images).
    #[serde(default)]
    pub disk_bytes: u64,
    /// Tesseract languages installed on this machine.
    #[serde(default)]
    pub ocr_languages: Vec<String>,
    /// Problems the onboarding guide can help with.
    pub problems: Vec<String>,
    /// The desktop blurs what is behind klistra's windows (KWin's blur effect is on).
    #[serde(default)]
    pub blur: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum Reply {
    Ok,
    List {
        clips: Vec<Clip>,
        status: Status,
        data_dir: String,
        /// Newest text in whole, for the `{clipboard}` template variable.
        #[serde(default)]
        latest_text: Option<String>,
    },
    Clips { clips: Vec<Clip> },
    Clip { clip: Option<Clip> },
    Text { text: String },
    Status(Status),
    Error { message: String },
}

pub fn send(req: &Request) -> std::io::Result<Reply> {
    send_with_timeout(req, Duration::from_secs(3))
}

pub fn send_with_timeout(req: &Request, timeout: Duration) -> std::io::Result<Reply> {
    let mut s = UnixStream::connect(crate::paths::socket())?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;
    let mut line = serde_json::to_vec(req)?;
    line.push(b'\n');
    s.write_all(&line)?;
    let mut r = BufReader::new(s);
    let mut buf = String::new();
    r.read_line(&mut buf)?;
    serde_json::from_str(&buf).map_err(std::io::Error::other)
}

/// Reads one request from a connection, for the daemon.
pub fn read_request(s: &UnixStream) -> std::io::Result<Request> {
    use std::io::Read;
    // Requests carry at most a clip's text; cap them so a stuck client
    // cannot make the daemon buffer without end.
    let mut r = BufReader::new(s.take(64 << 20));
    let mut buf = String::new();
    r.read_line(&mut buf)?;
    serde_json::from_str(&buf).map_err(std::io::Error::other)
}

pub fn write_reply(mut s: &UnixStream, reply: &Reply) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(reply)?;
    line.push(b'\n');
    s.write_all(&line)
}
