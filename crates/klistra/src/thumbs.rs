//! Images for the popup: history thumbnails and GIF previews.
//!
//! Decoding (and downloading) runs on worker threads, which wake the window
//! when a picture is ready. Only images that are drawn get requested, and
//! they are scaled down before upload, so a long history of screenshots does
//! not fill the GPU memory. Uploads stay as long as the process: the window
//! has no way to free an uploaded image, and a resident popup shows the same
//! history again, so dropping one would only upload it a second time.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use image::AnimationDecoder;
use rust_glass::app::Waker;
use rust_glass::prelude::*;

#[derive(Clone, Debug)]
pub enum Source {
    File(PathBuf),
    Url(String),
}

struct Job {
    key: String,
    source: Source,
    /// Longest side in pixels after scaling.
    max_px: u32,
    animated: bool,
}

struct Decoded {
    key: String,
    frames: Vec<(u32, u32, Vec<u8>, u32)>,
}

pub struct Ready {
    pub frames: Vec<(ImageId, u32)>,
    /// Size in pixels of the uploaded frames.
    pub size: Vec2,
    total_ms: u32,
}

impl Ready {
    /// The frame to draw at time `t` seconds.
    pub fn frame(&self, t: f64) -> ImageId {
        if self.frames.len() == 1 || self.total_ms == 0 {
            return self.frames[0].0;
        }
        let mut ms = ((t * 1000.0) as u64 % self.total_ms as u64) as u32;
        for (id, d) in &self.frames {
            if ms < *d {
                return *id;
            }
            ms -= d;
        }
        self.frames[0].0
    }

    pub fn animated(&self) -> bool {
        self.frames.len() > 1
    }
}

enum Entry {
    Pending,
    Ready(Ready),
    Failed,
}

pub struct Images {
    jobs: Sender<Job>,
    done: Receiver<Option<Decoded>>,
    cache: HashMap<String, Entry>,
}

impl Images {
    pub fn new(waker: Option<Waker>) -> Images {
        let (jobs, job_rx) = channel::<Job>();
        let (done_tx, done) = channel();
        let job_rx = Arc::new(Mutex::new(job_rx));
        for i in 0..3 {
            let rx = job_rx.clone();
            let tx = done_tx.clone();
            let waker = waker.clone();
            std::thread::Builder::new()
                .name(format!("klistra-image-{i}"))
                .spawn(move || {
                    loop {
                        let job = { rx.lock().unwrap().recv() };
                        let Ok(job) = job else { return };
                        let key = job.key.clone();
                        let r = decode(job).map_err(|e| log::debug!("image {key}: {e}")).ok();
                        let r = Some(r.unwrap_or(Decoded { key, frames: Vec::new() }));
                        if tx.send(r).is_err() {
                            return;
                        }
                        if let Some(w) = &waker {
                            w.wake();
                        }
                    }
                })
                .unwrap();
        }
        Images { jobs, done, cache: HashMap::new() }
    }

    /// Uploads finished images. Call once per frame.
    pub fn poll(&mut self, ctx: &mut Context) {
        while let Ok(Some(d)) = self.done.try_recv() {
            if d.frames.is_empty() {
                self.cache.insert(d.key, Entry::Failed);
                continue;
            }
            let (w, h) = (d.frames[0].0, d.frames[0].1);
            let total_ms = d.frames.iter().map(|f| f.3).sum();
            let frames = d.frames.into_iter().map(|(w, h, rgba, delay)| (ctx.add_image(w, h, rgba), delay)).collect();
            self.cache.insert(d.key, Entry::Ready(Ready { frames, size: vec2(w as f32, h as f32), total_ms }));
            ctx.request_repaint();
        }
    }

    /// The image if ready; otherwise it is requested and `None` returned.
    pub fn get(&mut self, key: &str, source: impl FnOnce() -> Source, max_px: u32, animated: bool) -> Option<&Ready> {
        if !self.cache.contains_key(key) {
            self.cache.insert(key.to_string(), Entry::Pending);
            let _ = self.jobs.send(Job { key: key.to_string(), source: source(), max_px, animated });
            return None;
        }
        match self.cache.get(key) {
            Some(Entry::Ready(r)) => Some(r),
            _ => None,
        }
    }

    /// Forgets images that could not be loaded, so they are tried again: a
    /// resident popup lives for many uses, and a download that failed once
    /// (offline, a timeout) may work now. Call when the popup is shown.
    pub fn forget_failed(&mut self) {
        self.cache.retain(|_, e| !matches!(e, Entry::Failed));
    }
}

/// Downloads a URL into the cache directory, or returns the cached file.
pub fn fetch(url: &str) -> Result<PathBuf, String> {
    let dir = klistra_core::paths::cache_dir().join("gif");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = format!("{:016x}", klistra_core::clip::content_hash(url.as_bytes()));
    let ext = url.rsplit('.').next().filter(|e| e.len() <= 4 && e.chars().all(char::is_alphanumeric)).unwrap_or("bin");
    let path = dir.join(format!("{name}.{ext}"));
    if path.exists() {
        return Ok(path);
    }
    if !url.starts_with("https://") {
        return Err("only https downloads".into());
    }
    let mut resp = ureq::get(url).call().map_err(|e| e.to_string())?;
    let bytes = resp.body_mut().with_config().limit(40 << 20).read_to_vec().map_err(|e| e.to_string())?;
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

fn decode(job: Job) -> Result<Decoded, String> {
    let path = match &job.source {
        Source::File(p) => p.clone(),
        Source::Url(u) => fetch(u)?,
    };
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let fmt = image::guess_format(&bytes).map_err(|e| e.to_string())?;
    let scale = |img: image::RgbaImage| -> image::RgbaImage {
        let (w, h) = img.dimensions();
        let m = w.max(h);
        if m <= job.max_px {
            return img;
        }
        let f = job.max_px as f32 / m as f32;
        image::imageops::thumbnail(&img, ((w as f32 * f) as u32).max(1), ((h as f32 * f) as u32).max(1))
    };
    let mut frames = Vec::new();
    if fmt == image::ImageFormat::Gif && job.animated {
        let dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(&bytes)).map_err(|e| e.to_string())?;
        for f in dec.into_frames().take(90) {
            let f = f.map_err(|e| e.to_string())?;
            let (n, d) = f.delay().numer_denom_ms();
            let delay = if d == 0 { 100 } else { (n / d).max(20) };
            let img = scale(f.into_buffer());
            frames.push((img.width(), img.height(), img.into_raw(), delay));
        }
    } else {
        let img = scale(image::load_from_memory_with_format(&bytes, fmt).map_err(|e| e.to_string())?.to_rgba8());
        frames.push((img.width(), img.height(), img.into_raw(), 0));
    }
    if frames.is_empty() {
        return Err("no frames".into());
    }
    Ok(Decoded { key: job.key, frames })
}
