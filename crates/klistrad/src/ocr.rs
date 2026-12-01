//! Text recognition in image clips with Tesseract, one image at a time on a
//! background thread at low priority. The text goes into the history's
//! search index, so screenshots are found by what they say.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use klistra_core::ClipData;
use klistra_core::config;

use crate::Daemon;

#[derive(Clone, Debug, Default)]
pub struct State {
    pub available: bool,
    pub version: String,
    pub languages: Vec<String>,
}

impl State {
    pub fn probe(cfg: &config::Ocr) -> State {
        let out = Command::new(&cfg.command).arg("--list-langs").stderr(Stdio::piped()).stdout(Stdio::piped()).output();
        let Ok(out) = out else { return State::default() };
        let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
        let languages: Vec<String> = text.lines().skip_while(|l| !l.starts_with("List of")).skip(1).map(str::trim).filter(|l| !l.is_empty() && *l != "osd").map(String::from).collect();
        let version = Command::new(&cfg.command)
            .arg("--version")
            .output()
            .ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(String::from))
            .unwrap_or_default();
        State { available: out.status.success() || !languages.is_empty(), version, languages }
    }

    pub fn describe(&self, enabled: bool) -> String {
        match (enabled, self.available) {
            (false, true) => format!("off ({} installed)", self.version),
            (false, false) => "off".into(),
            (true, false) => "on, but Tesseract is not installed".into(),
            (true, true) => format!("on: {}", self.languages.join(", ")),
        }
    }
}

/// The image file of clip `id`, if it is (still) an image clip.
fn image_file(g: &crate::Inner, id: u64) -> Option<String> {
    match g.store.get(id)?.data {
        ClipData::Image { file, .. } => Some(file),
        ClipData::Text { .. } => None,
    }
}

pub fn worker(d: Arc<Daemon>, rx: Receiver<u64>) {
    for id in rx {
        let (cfg, path, file) = {
            let g = d.inner.lock().unwrap();
            let Some(clip) = g.store.get(id) else { continue };
            let ClipData::Image { file, width, height, .. } = &clip.data else { continue };
            if !g.cfg.ocr.enabled || (*width as f32 * *height as f32) / 1e6 > g.cfg.ocr.max_megapixels {
                continue;
            }
            (g.cfg.ocr.clone(), g.store.image_path(file), file.clone())
        };
        let started = Instant::now();
        let result = run(&cfg, &path);
        let mut g = d.inner.lock().unwrap();
        // Tesseract can take half a minute: the clip may be gone by now, or
        // its id may belong to another clip.
        if image_file(&g, id).as_deref() != Some(file.as_str()) {
            continue;
        }
        let text = match result {
            Ok(t) => t,
            Err(e) => {
                log::warn!("OCR of clip {id}: {}", e.message);
                if !e.retry {
                    // Marked as read without text, so it is not tried again
                    // at every start.
                    g.store.set_ocr(id, Some(String::new()));
                }
                continue;
            }
        };
        if g.cfg.ocr.filter_secrets && let Some(why) = g.filter.check(&text) {
            if g.store.get(id).is_some_and(|c| c.pinned) {
                log::info!("image text looks like a secret ({why}); the favorite is kept, its text is not");
                g.store.set_ocr(id, Some(String::new()));
            } else {
                log::info!("image text looks like a secret ({why}); the image is removed");
                g.store.delete(id);
            }
            continue;
        }
        log::info!("OCR of clip {id}: {} characters in {} ms", text.chars().count(), started.elapsed().as_millis());
        g.store.set_ocr(id, Some(text));
    }
}

/// The text in an image clip: stored already, or read now (also when OCR is
/// off in the settings, since the user asked for it).
pub fn text_of(d: &Daemon, id: u64) -> Result<String, String> {
    let (cfg, path, file, stored) = {
        let g = d.inner.lock().unwrap();
        let clip = g.store.get(id).ok_or("no such clip")?;
        let ClipData::Image { file, .. } = &clip.data else { return Err("not an image".into()) };
        (g.cfg.ocr.clone(), g.store.image_path(file), file.clone(), clip.ocr.clone())
    };
    if let Some(t) = stored.filter(|t| !t.trim().is_empty()) {
        return Ok(t);
    }
    let text = run(&cfg, &path).map_err(|e| e.message)?;
    let mut g = d.inner.lock().unwrap();
    let same = image_file(&g, id).as_deref() == Some(file.as_str());
    if g.cfg.ocr.filter_secrets && let Some(why) = g.filter.check(&text) {
        log::info!("text of image {id} looks like a secret ({why}); not kept");
        if same {
            g.store.set_ocr(id, Some(String::new()));
        }
        return Err("The text looks like a secret, so it is not kept.".into());
    }
    if same {
        g.store.set_ocr(id, Some(text.clone()));
    }
    Ok(text)
}

/// Why a run gave no text. `retry`: Tesseract could not be started, so the
/// image is worth reading again once it is installed.
pub struct Failed {
    pub message: String,
    pub retry: bool,
}

impl Failed {
    fn new(message: impl Into<String>, retry: bool) -> Failed {
        Failed { message: message.into(), retry }
    }
}

/// Runs Tesseract with a 30 second limit. Languages that are not installed
/// are left out, so a missing pack does not fail the run.
fn run(cfg: &config::Ocr, path: &Path) -> Result<String, Failed> {
    let installed = State::probe(cfg).languages;
    let langs: Vec<&str> = cfg.languages.iter().map(String::as_str).filter(|l| installed.iter().any(|i| i == l)).collect();
    let langs = if langs.is_empty() { "eng".to_string() } else { langs.join("+") };
    let mut child = Command::new("nice")
        .args(["-n", "15", &cfg.command])
        .arg(path)
        .args(["stdout", "-l", &langs, "--psm", "3"])
        .env("OMP_THREAD_LIMIT", "2")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Failed::new(format!("{}: {e}", cfg.command), true))?;
    // Read the output while Tesseract runs: a long text fills the pipe, and
    // Tesseract would wait for it to be read until the time limit.
    let mut stdout = child.stdout.take().ok_or_else(|| Failed::new("no output", false))?;
    let reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut out = Vec::new();
        stdout.read_to_end(&mut out).map(|_| out)
    });
    let until = Instant::now() + Duration::from_secs(30);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() > until => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(Failed::new("took longer than 30 s", false));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(Failed::new(e.to_string(), true));
            }
        }
    };
    let out = reader.join().map_err(|_| Failed::new("reading the output failed", false))?.map_err(|e| Failed::new(e.to_string(), false))?;
    // `nice` exits with 127 when the command is not found.
    if status.code() == Some(127) {
        return Err(Failed::new(format!("{}: not found", cfg.command), true));
    }
    if !status.success() {
        return Err(Failed::new(format!("{} failed ({status})", cfg.command), false));
    }
    let out = String::from_utf8_lossy(&out);
    // Join the lines Tesseract breaks, keep paragraph breaks.
    let text = out
        .split("\n\n")
        .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok(text)
}
