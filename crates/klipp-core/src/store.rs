//! The history on disk: `history.json` plus one PNG per image clip.
//!
//! With a hundred clips the whole file is a few hundred kilobytes, so it is
//! rewritten on each change (atomically, through a temporary file) instead of
//! keeping a database. Writes are cheap enough that the daemon does them
//! right away, which also means a crash loses nothing.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::clip::{Clip, ClipData, content_hash};
use crate::config;

#[derive(Default, Serialize, Deserialize)]
struct File {
    next_id: u64,
    clips: Vec<Clip>,
}

pub struct Store {
    dir: PathBuf,
    next_id: u64,
    /// Newest first among unpinned; pinned clips are kept in the same list.
    clips: Vec<Clip>,
}

/// What `add` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Added {
    New(u64),
    /// The same content was already there and moved to the top.
    Existing(u64),
}

impl Store {
    pub fn open(dir: &Path) -> Store {
        let _ = fs::create_dir_all(dir.join("images"));
        // The history is private: only the owner may read it.
        private(dir, 0o700);
        private(&dir.join("images"), 0o700);
        private(&dir.join("history.json"), 0o600);
        let file: File = fs::read(dir.join("history.json"))
            .ok()
            .and_then(|b| match serde_json::from_slice(&b) {
                Ok(f) => Some(f),
                Err(e) => {
                    log::error!("history.json is unreadable ({e}); starting empty and keeping a backup");
                    let _ = fs::copy(dir.join("history.json"), dir.join("history.json.broken"));
                    None
                }
            })
            .unwrap_or_default();
        let next_id = file.next_id.max(file.clips.iter().map(|c| c.id + 1).max().unwrap_or(1));
        Store { dir: dir.to_path_buf(), next_id, clips: file.clips }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn image_path(&self, file: &str) -> PathBuf {
        self.dir.join("images").join(file)
    }

    /// All clips, pinned first in their order, then newest first.
    pub fn sorted(&self) -> Vec<Clip> {
        let mut v = self.clips.clone();
        sort(&mut v);
        v
    }

    pub fn get(&self, id: u64) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == id)
    }

    pub fn len(&self) -> usize {
        self.clips.len()
    }

    pub fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }

    /// Newest text, for the `{clipboard}` template variable.
    pub fn latest_text(&self) -> Option<&str> {
        self.clips.iter().filter(|c| c.text().is_some()).max_by_key(|c| c.last_used).and_then(|c| c.text())
    }

    pub fn add_text(&mut self, text: String, source: Option<String>, cfg: &config::History) -> Added {
        let hash = content_hash(text.as_bytes());
        self.add(ClipData::Text { text }, hash, source, cfg)
    }

    /// Saves encoded PNG bytes. `hash` should be of the decoded pixels or the
    /// original bytes, so the same image copied twice folds into one clip.
    pub fn add_image(&mut self, png: &[u8], width: u32, height: u32, hash: u64, source: Option<String>, cfg: &config::History) -> std::io::Result<Added> {
        if let Some(c) = self.clips.iter().find(|c| c.hash == hash) {
            let id = c.id;
            self.touch(id);
            return Ok(Added::Existing(id));
        }
        let file = format!("{hash:016x}.png");
        let path = self.image_path(&file);
        let tmp = path.with_extension("tmp");
        write_private(&tmp, png)?;
        fs::rename(&tmp, &path)?;
        Ok(self.add(ClipData::Image { file, width, height, bytes: png.len() }, hash, source, cfg))
    }

    fn add(&mut self, data: ClipData, hash: u64, source: Option<String>, cfg: &config::History) -> Added {
        if let Some(c) = self.clips.iter().find(|c| c.hash == hash && c.data == data) {
            let id = c.id;
            self.touch(id);
            return Added::Existing(id);
        }
        let now = self.tick();
        let id = self.next_id;
        self.next_id += 1;
        self.clips.push(Clip { id, data, hash, created: now, last_used: now, uses: 0, pinned: false, pin_order: 0, source });
        self.prune(cfg);
        self.save();
        Added::New(id)
    }

    /// Moves a clip to the top, as if just copied.
    pub fn touch(&mut self, id: u64) {
        let t = self.tick();
        if let Some(c) = self.clips.iter_mut().find(|c| c.id == id) {
            c.last_used = t;
            self.save();
        }
    }

    pub fn mark_used(&mut self, id: u64, move_to_top: bool) {
        let t = self.tick();
        if let Some(c) = self.clips.iter_mut().find(|c| c.id == id) {
            c.uses += 1;
            if move_to_top {
                c.last_used = t;
            }
            self.save();
        }
    }

    /// Milliseconds since the epoch, strictly increasing within the store.
    fn tick(&mut self) -> i64 {
        let latest = self.clips.iter().map(|c| c.last_used).max().unwrap_or(0);
        crate::now_ms().max(latest + 1)
    }

    pub fn set_pinned(&mut self, id: u64, pinned: bool) {
        let next = self.clips.iter().filter(|c| c.pinned).map(|c| c.pin_order + 1).max().unwrap_or(0);
        if let Some(c) = self.clips.iter_mut().find(|c| c.id == id) {
            c.pinned = pinned;
            c.pin_order = next;
            self.save();
        }
    }

    /// Sets the order of pinned clips; ids not listed keep their place after these.
    pub fn reorder_pinned(&mut self, ids: &[u64]) {
        // Listed ids first in their order, the rest after them in their old order.
        let mut rest: Vec<(i64, u64)> = self.clips.iter().filter(|c| c.pinned && !ids.contains(&c.id)).map(|c| (c.pin_order, c.id)).collect();
        rest.sort_unstable();
        for c in self.clips.iter_mut().filter(|c| c.pinned) {
            c.pin_order = match ids.iter().position(|i| *i == c.id) {
                Some(p) => p as i64,
                None => (ids.len() + rest.iter().position(|r| r.1 == c.id).unwrap_or(0)) as i64,
            };
        }
        self.save();
    }

    /// Replaces the text of a clip (edit in place).
    pub fn edit_text(&mut self, id: u64, text: String) {
        if let Some(c) = self.clips.iter_mut().find(|c| c.id == id) {
            c.hash = content_hash(text.as_bytes());
            c.data = ClipData::Text { text };
            self.save();
        }
    }

    pub fn delete(&mut self, id: u64) {
        if let Some(i) = self.clips.iter().position(|c| c.id == id) {
            let c = self.clips.remove(i);
            self.remove_files(&c);
            self.save();
        }
    }

    pub fn clear(&mut self, keep_pinned: bool) {
        let (keep, drop): (Vec<Clip>, Vec<Clip>) = std::mem::take(&mut self.clips).into_iter().partition(|c| keep_pinned && c.pinned);
        for c in &drop {
            self.remove_files(c);
        }
        self.clips = keep;
        self.save();
    }

    /// Drops unpinned clips beyond the limits, oldest first.
    pub fn prune(&mut self, cfg: &config::History) {
        let now = crate::now_ms();
        let max_age = cfg.max_age_days as i64 * 86_400_000;
        let mut unpinned: Vec<(i64, u64)> = self.clips.iter().filter(|c| !c.pinned).map(|c| (c.last_used, c.id)).collect();
        unpinned.sort_unstable_by(|a, b| b.cmp(a));
        let mut drop: Vec<u64> = Vec::new();
        for (i, (used, id)) in unpinned.iter().enumerate() {
            if i >= cfg.max_items.max(1) || (max_age > 0 && now - used > max_age) {
                drop.push(*id);
            }
        }
        if drop.is_empty() {
            return;
        }
        let (gone, keep): (Vec<Clip>, Vec<Clip>) = std::mem::take(&mut self.clips).into_iter().partition(|c| drop.contains(&c.id));
        self.clips = keep;
        for c in &gone {
            self.remove_files(c);
        }
        self.save();
    }

    fn remove_files(&self, c: &Clip) {
        if let ClipData::Image { file, .. } = &c.data
            && !self.clips.iter().any(|o| o.id != c.id && matches!(&o.data, ClipData::Image { file: f, .. } if f == file))
        {
            let _ = fs::remove_file(self.image_path(file));
        }
    }

    pub fn save(&self) {
        let file = File { next_id: self.next_id, clips: self.clips.clone() };
        let path = self.dir.join("history.json");
        let tmp = self.dir.join("history.json.tmp");
        let r = serde_json::to_vec(&file).map_err(std::io::Error::other).and_then(|b| {
            write_private(&tmp, &b)?;
            fs::rename(&tmp, &path)
        });
        if let Err(e) = r {
            log::error!("saving history: {e}");
        }
    }
}

fn private(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    if path.exists() {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
    }
}

/// Writes a file readable only by its owner.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    f.write_all(bytes)
}

/// Pinned first by their order, then the rest by last use, newest first.
pub fn sort(v: &mut [Clip]) {
    v.sort_by(|a, b| match (a.pinned, b.pinned) {
        (true, true) => a.pin_order.cmp(&b.pin_order),
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (false, false) => b.last_used.cmp(&a.last_used).then(b.id.cmp(&a.id)),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("klipp-test-{}-{}", std::process::id(), rand()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn rand() -> u64 {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64
    }

    fn texts(s: &Store) -> Vec<String> {
        s.sorted().iter().filter_map(|c| c.text().map(String::from)).collect()
    }

    #[test]
    fn add_dedup_prune_pin() {
        let dir = tmp();
        let cfg = config::History { max_items: 3, ..Default::default() };
        let mut s = Store::open(&dir);
        for t in ["a", "b", "c"] {
            s.add_text(t.into(), None, &cfg);
        }
        assert_eq!(texts(&s), ["c", "b", "a"]);
        // Same text again moves it to the top.
        assert!(matches!(s.add_text("a".into(), None, &cfg), Added::Existing(_)));
        assert_eq!(texts(&s), ["a", "c", "b"]);
        // Pin "b"; it survives pruning and sorts first.
        let b = s.sorted().iter().find(|c| c.text() == Some("b")).unwrap().id;
        s.set_pinned(b, true);
        for t in ["d", "e", "f", "g"] {
            s.add_text(t.into(), None, &cfg);
        }
        assert_eq!(texts(&s), ["b", "g", "f", "e"]);
        // Survives a reload.
        let s2 = Store::open(&dir);
        assert_eq!(texts(&s2), ["b", "g", "f", "e"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn images_are_files() {
        let dir = tmp();
        let cfg = config::History::default();
        let mut s = Store::open(&dir);
        let Added::New(id) = s.add_image(b"\x89PNG fake", 2, 3, 42, None, &cfg).unwrap() else { panic!() };
        let ClipData::Image { file, .. } = &s.get(id).unwrap().data else { panic!() };
        let path = s.image_path(file);
        assert!(path.exists());
        s.clear(false);
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
