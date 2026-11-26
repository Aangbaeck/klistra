//! Text recognition in image clips with Tesseract, one image at a time on a
//! background thread at low priority. The text goes into the history's
//! search index, so screenshots are found by what they say.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use klipp_core::ClipData;
use klipp_core::config;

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

pub fn worker(d: Arc<Daemon>, rx: Receiver<u64>) {
    for id in rx {
        let (cfg, path, filter_on) = {
            let g = d.inner.lock().unwrap();
            let Some(clip) = g.store.get(id) else { continue };
            let ClipData::Image { file, width, height, .. } = &clip.data else { continue };
            if !g.cfg.ocr.enabled || (*width as f32 * *height as f32) / 1e6 > g.cfg.ocr.max_megapixels {
                continue;
            }
            (g.cfg.ocr.clone(), g.store.image_path(file), g.cfg.ocr.filter_secrets)
        };
        let started = Instant::now();
        let text = match run(&cfg, &path) {
            Ok(t) => t,
            Err(e) => {
                log::warn!("OCR of clip {id}: {e}");
                continue;
            }
        };
        let mut g = d.inner.lock().unwrap();
        if filter_on && let Some(why) = g.filter.check(&text) {
            log::info!("image text looks like a secret ({why}); the image is removed");
            g.store.delete(id);
            continue;
        }
        log::info!("OCR of clip {id}: {} characters in {} ms", text.chars().count(), started.elapsed().as_millis());
        g.store.set_ocr(id, Some(text));
    }
}

/// The text in an image clip: stored already, or read now (also when OCR is
/// off in the settings, since the user asked for it).
pub fn text_of(d: &Daemon, id: u64) -> Result<String, String> {
    let (cfg, path, stored) = {
        let g = d.inner.lock().unwrap();
        let clip = g.store.get(id).ok_or("no such clip")?;
        let ClipData::Image { file, .. } = &clip.data else { return Err("not an image".into()) };
        (g.cfg.ocr.clone(), g.store.image_path(file), clip.ocr.clone())
    };
    if let Some(t) = stored.filter(|t| !t.trim().is_empty()) {
        return Ok(t);
    }
    let text = run(&cfg, &path)?;
    d.inner.lock().unwrap().store.set_ocr(id, Some(text.clone()));
    Ok(text)
}

/// Runs Tesseract with a 30 second limit. Languages that are not installed
/// are left out, so a missing pack does not fail the run.
fn run(cfg: &config::Ocr, path: &Path) -> Result<String, String> {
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
        .map_err(|e| format!("{}: {e}", cfg.command))?;
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(_) => break,
            None if Instant::now() > until => {
                let _ = child.kill();
                return Err("took longer than 30 s".into());
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    let mut out = String::new();
    use std::io::Read;
    child.stdout.take().ok_or("no output")?.read_to_string(&mut out).map_err(|e| e.to_string())?;
    // Join the lines Tesseract breaks, keep paragraph breaks.
    let text = out
        .split("\n\n")
        .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok(text)
}
