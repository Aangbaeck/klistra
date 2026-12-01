//! The history on disk: an SQLite database with a full text index, plus one
//! PNG per image clip.
//!
//! Every clip is written to disk when it arrives. Only the newest few
//! (`history.memory_items`) are also kept whole in memory; lists and search
//! results carry short previews, and the whole text is read from disk when a
//! clip is pasted or edited.
//!
//! Search uses an FTS5 index with the trigram tokenizer over the text, the
//! text found in images (OCR) and the source app, so any substring of three
//! or more characters is found through the index, case-insensitively.
//! Shorter words fall back to a scan, which is still quick at these sizes.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Deserialize;

use crate::clip::{Clip, ClipData, content_hash};
use crate::config;

/// Characters of text carried in lists and search results.
pub const PREVIEW_CHARS: usize = 600;

const COLS: &str = "id, kind, text, file, width, height, bytes, hash, created, last_used, uses, pinned, pin_order, source, ocr, label";

pub struct Store {
    dir: PathBuf,
    db: Connection,
    /// Newest clips, whole, newest first.
    cache: Vec<Clip>,
    memory_items: usize,
    /// Highest `last_used` and `id` so far, so inserts need no scans.
    clock: i64,
    next_id: i64,
    /// Unpinned clips, kept up to date so pruning needs no count.
    unpinned: i64,
}

/// What `add` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Added {
    New(u64),
    /// The same content was already there and moved to the top.
    Existing(u64),
}

fn row_full(r: &Row) -> rusqlite::Result<Clip> {
    row(r, false)
}

/// A clip from a row of `COLS`. With `preview`, the text column holds a
/// preview and an extra column says whether it was cut.
fn row(r: &Row, preview: bool) -> rusqlite::Result<Clip> {
    let kind: String = r.get(1)?;
    let data = if kind == "image" {
        ClipData::Image {
            file: r.get(3)?,
            width: r.get::<_, i64>(4)? as u32,
            height: r.get::<_, i64>(5)? as u32,
            bytes: r.get::<_, i64>(6)? as usize,
        }
    } else {
        ClipData::Text { text: r.get::<_, Option<String>>(2)?.unwrap_or_default() }
    };
    Ok(Clip {
        id: r.get::<_, i64>(0)? as u64,
        data,
        hash: r.get::<_, i64>(7)? as u64,
        created: r.get(8)?,
        last_used: r.get(9)?,
        uses: r.get::<_, i64>(10)? as u32,
        pinned: r.get::<_, i64>(11)? != 0,
        pin_order: r.get(12)?,
        source: r.get(13)?,
        ocr: r.get(14)?,
        label: r.get(15)?,
        truncated: if preview { r.get::<_, Option<i64>>(16)?.unwrap_or(0) != 0 } else { false },
        secret: None,
        expires: None,
    })
}

/// `COLS` with the text cut to a preview, plus the "was cut" flag.
fn preview_cols(p: &str) -> String {
    format!(
        "{p}id, {p}kind, substr({p}text, 1, {n}), {p}file, {p}width, {p}height, {p}bytes, {p}hash, {p}created, {p}last_used, {p}uses, {p}pinned, {p}pin_order, {p}source, substr({p}ocr, 1, {n}), {p}label, length({p}text) > {n}",
        n = PREVIEW_CHARS
    )
}

/// Pinned first in their order, then newest first.
fn sort(v: &mut [Clip]) {
    v.sort_by(|a, b| match (a.pinned, b.pinned) {
        (true, true) => a.pin_order.cmp(&b.pin_order),
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (false, false) => b.last_used.cmp(&a.last_used).then(b.id.cmp(&a.id)),
    });
}

impl Store {
    pub fn open(dir: &Path) -> Store {
        Self::try_open(dir).unwrap_or_else(|e| {
            log::error!("opening the history database: {e}; using a temporary one");
            let db = Connection::open_in_memory().expect("sqlite");
            let _ = functions(&db);
            let mut s = Store { dir: dir.to_path_buf(), db, cache: Vec::new(), memory_items: 10, clock: 0, next_id: 1, unpinned: 0 };
            s.schema().expect("schema");
            s
        })
    }

    fn try_open(dir: &Path) -> rusqlite::Result<Store> {
        let _ = fs::create_dir_all(dir.join("images"));
        // The history is private: only the owner may read it.
        private(dir, 0o700);
        private(&dir.join("images"), 0o700);
        let path = dir.join("history.db");
        if !path.exists() {
            let _ = write_private(&path, b"");
        }
        private(&path, 0o600);
        let db = Connection::open(&path)?;
        // Small page cache: the daemon stays lean, the OS caches the file.
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA cache_size = -512; PRAGMA temp_store = MEMORY; PRAGMA busy_timeout = 2000;")?;
        functions(&db)?;
        let mut s = Store { dir: dir.to_path_buf(), db, cache: Vec::new(), memory_items: 10, clock: 0, next_id: 1, unpinned: 0 };
        s.schema()?;
        s.migrate_json();
        s.load_counters();
        s.reload_cache();
        Ok(s)
    }

    fn load_counters(&mut self) {
        let (clock, id, unpinned): (i64, i64, i64) = self
            .db
            .query_row("SELECT coalesce(max(last_used), 0), coalesce(max(id), 0), coalesce(sum(NOT pinned), 0) FROM clips", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap_or((0, 0, 0));
        self.clock = clock;
        // Never lower: an id handed out once is never given to another clip
        // while the daemon runs, so work queued by id (OCR) cannot land on
        // the wrong clip after the newest one is deleted.
        self.next_id = self.next_id.max(id + 1);
        self.unpinned = unpinned;
    }

    fn schema(&mut self) -> rusqlite::Result<()> {
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS clips (
                id INTEGER PRIMARY KEY,
                kind TEXT NOT NULL,
                text TEXT,
                file TEXT,
                width INTEGER NOT NULL DEFAULT 0,
                height INTEGER NOT NULL DEFAULT 0,
                bytes INTEGER NOT NULL DEFAULT 0,
                hash INTEGER NOT NULL,
                created INTEGER NOT NULL,
                last_used INTEGER NOT NULL,
                uses INTEGER NOT NULL DEFAULT 0,
                pinned INTEGER NOT NULL DEFAULT 0,
                pin_order INTEGER NOT NULL DEFAULT 0,
                source TEXT,
                ocr TEXT,
                label TEXT,
                url TEXT
            );
            CREATE INDEX IF NOT EXISTS clips_hash ON clips(hash);
            CREATE INDEX IF NOT EXISTS clips_order ON clips(pinned, last_used);
            CREATE INDEX IF NOT EXISTS clips_used ON clips(last_used);
            ",
        )?;
        // Databases from before labels: add the column, and build the index
        // again with it.
        let has_label = self.db.prepare("SELECT label FROM clips LIMIT 0").is_ok();
        if !has_label {
            self.db.execute_batch("ALTER TABLE clips ADD COLUMN label TEXT;")?;
        }
        // Web address of a GIF from the GIFs tab (not searched, not shown).
        if self.db.prepare("SELECT url FROM clips LIMIT 0").is_err() {
            self.db.execute_batch("ALTER TABLE clips ADD COLUMN url TEXT;")?;
        }
        let fts_has_label = self.db.prepare("SELECT label FROM clips_fts LIMIT 0").is_ok();
        if !fts_has_label {
            self.db.execute_batch(
                "DROP TRIGGER IF EXISTS clips_ai; DROP TRIGGER IF EXISTS clips_ad; DROP TRIGGER IF EXISTS clips_au;
                DROP TABLE IF EXISTS clips_fts;
                CREATE VIRTUAL TABLE clips_fts USING fts5(
                    text, ocr, source, label, content='clips', content_rowid='id', tokenize='trigram'
                );
                INSERT INTO clips_fts(clips_fts) VALUES ('rebuild');",
            )?;
        }
        self.db.execute_batch(
            "CREATE TRIGGER IF NOT EXISTS clips_ai AFTER INSERT ON clips BEGIN
                INSERT INTO clips_fts(rowid, text, ocr, source, label) VALUES (new.id, new.text, new.ocr, new.source, new.label);
            END;
            CREATE TRIGGER IF NOT EXISTS clips_ad AFTER DELETE ON clips BEGIN
                INSERT INTO clips_fts(clips_fts, rowid, text, ocr, source, label) VALUES ('delete', old.id, old.text, old.ocr, old.source, old.label);
            END;
            CREATE TRIGGER IF NOT EXISTS clips_au AFTER UPDATE OF text, ocr, source, label ON clips BEGIN
                INSERT INTO clips_fts(clips_fts, rowid, text, ocr, source, label) VALUES ('delete', old.id, old.text, old.ocr, old.source, old.label);
                INSERT INTO clips_fts(rowid, text, ocr, source, label) VALUES (new.id, new.text, new.ocr, new.source, new.label);
            END;",
        )
    }

    /// Imports the JSON history of earlier versions once.
    fn migrate_json(&mut self) {
        let json = self.dir.join("history.json");
        let Ok(bytes) = fs::read(&json) else { return };
        #[derive(Deserialize, Default)]
        struct Old {
            clips: Vec<Clip>,
        }
        let old: Old = serde_json::from_slice(&bytes).unwrap_or_default();
        let n = old.clips.len();
        for c in &old.clips {
            let _ = self.insert(c);
        }
        let _ = fs::rename(&json, self.dir.join("history.json.migrated"));
        self.load_counters();
        log::info!("imported {n} clips from history.json");
    }

    fn insert(&self, c: &Clip) -> rusqlite::Result<()> {
        let (kind, text, file, w, h, b) = match &c.data {
            ClipData::Text { text } => ("text", Some(text.as_str()), None, 0, 0, text.len()),
            ClipData::Image { file, width, height, bytes } => ("image", None, Some(file.as_str()), *width, *height, *bytes),
        };
        self.db.prepare_cached(&format!("INSERT INTO clips ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)"))?.execute(params![
            c.id as i64,
            kind,
            text,
            file,
            w as i64,
            h as i64,
            b as i64,
            c.hash as i64,
            c.created,
            c.last_used,
            c.uses as i64,
            c.pinned as i64,
            c.pin_order,
            c.source,
            c.ocr,
            c.label
        ])?;
        Ok(())
    }

    /// How many clips are kept whole in memory.
    pub fn set_memory_items(&mut self, n: usize) {
        self.memory_items = n;
        self.reload_cache();
    }

    fn reload_cache(&mut self) {
        let n = self.memory_items;
        self.cache = self
            .db
            .prepare_cached(&format!("SELECT {COLS} FROM clips ORDER BY last_used DESC LIMIT ?1"))
            .and_then(|mut st| st.query_map([n as i64], row_full)?.collect())
            .unwrap_or_default();
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn image_path(&self, file: &str) -> PathBuf {
        self.dir.join("images").join(file)
    }

    pub fn len(&self) -> usize {
        self.db.query_row("SELECT count(*) FROM clips", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Clips with previews: pinned first in their order, then newest first.
    pub fn list(&self, limit: usize) -> Vec<Clip> {
        // Two queries that each walk an index, instead of one sort of the table.
        let mut v: Vec<Clip> = self
            .db
            .prepare_cached(&format!("SELECT {} FROM clips WHERE pinned = 1 ORDER BY pin_order, id LIMIT ?1", preview_cols("")))
            .and_then(|mut st| st.query_map([limit as i64], |r| row(r, true))?.collect())
            .unwrap_or_default();
        let rest = limit.saturating_sub(v.len());
        v.extend(
            self.db
                .prepare_cached(&format!("SELECT {} FROM clips WHERE pinned = 0 ORDER BY last_used DESC LIMIT ?1", preview_cols("")))
                .and_then(|mut st| st.query_map([rest as i64], |r| row(r, true))?.collect::<rusqlite::Result<Vec<_>>>())
                .unwrap_or_default(),
        );
        v
    }

    /// The whole clip, from memory if it is one of the newest, else from disk.
    pub fn get(&self, id: u64) -> Option<Clip> {
        if let Some(c) = self.cache.iter().find(|c| c.id == id) {
            return Some(c.clone());
        }
        self.db
            .prepare_cached(&format!("SELECT {COLS} FROM clips WHERE id = ?1"))
            .and_then(|mut st| st.query_row([id as i64], row_full).optional())
            .ok()
            .flatten()
    }

    /// Newest text, for the `{clipboard}` template variable.
    pub fn latest_text(&self) -> Option<String> {
        if let Some(t) = self.cache.iter().find_map(|c| c.text()) {
            return Some(t.to_string());
        }
        self.db.query_row("SELECT text FROM clips WHERE kind = 'text' ORDER BY last_used DESC LIMIT 1", [], |r| r.get(0)).optional().ok().flatten()
    }

    /// Clips matching every word of `query`, with previews, in list order.
    /// Words of three or more characters go through the full text index.
    /// With `fuzzy`, a query without hits is matched again with letters in
    /// order and gaps allowed, over the newest clips.
    pub fn search(&self, query: &str, limit: usize, fuzzy: bool) -> Vec<Clip> {
        let words = crate::search::words(query);
        if words.is_empty() {
            return self.list(limit);
        }
        let long: Vec<&String> = words.iter().filter(|w| w.chars().count() >= 3).collect();
        let short: Vec<&String> = words.iter().filter(|w| w.chars().count() < 3).collect();
        let like = |w: &str| {
            let esc = w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
            format!("%{esc}%")
        };
        // ulower: lowercase for all of Unicode (SQLite's lower() folds ASCII only).
        const LIKE: &str = " AND (ulower(coalesce(c.text, '') || ' ' || coalesce(c.ocr, '') || ' ' || coalesce(c.source, '') || ' ' || coalesce(c.label, '')) LIKE ? ESCAPE '\\')";
        let mut sql = format!("SELECT {} FROM clips c WHERE 1", preview_cols("c."));
        let mut args: Vec<String> = Vec::new();
        if !long.is_empty() {
            let fts = long.iter().map(|w| format!("\"{}\"", w.replace('"', "\"\""))).collect::<Vec<_>>().join(" ");
            // Few matches: take them all from the index, then order. Many
            // matches: walk the clips in list order and stop at the limit,
            // which is quick because matches are common. Either way every
            // match is ranked, not only the newest few.
            let cap = (limit * 20).max(2000) as i64;
            let many = self
                .db
                .prepare_cached("SELECT count(*) FROM (SELECT 1 FROM clips_fts WHERE clips_fts MATCH ?1 LIMIT ?2)")
                .and_then(|mut st| st.query_row(params![fts, cap], |r| r.get::<_, i64>(0)))
                .is_ok_and(|n| n >= cap);
            if many {
                for w in &long {
                    sql.push_str(LIKE);
                    args.push(like(w));
                }
            } else {
                sql.push_str(" AND c.id IN (SELECT rowid FROM clips_fts WHERE clips_fts MATCH ?)");
                args.push(fts);
            }
        }
        for w in &short {
            sql.push_str(LIKE);
            args.push(like(w));
        }
        // Every filter is applied before the limit, so the hits are the best
        // overall: favorites first, then the most recently used.
        sql.push_str(&format!(" ORDER BY c.pinned DESC, c.last_used DESC LIMIT {limit}"));
        let hits: Vec<Clip> = self
            .db
            .prepare_cached(&sql)
            .and_then(|mut st| st.query_map(rusqlite::params_from_iter(args.iter()), |r| row(r, true))?.collect())
            .unwrap_or_else(|e| {
                log::warn!("search failed: {e}");
                Vec::new()
            });
        let mut hits = hits;
        sort(&mut hits);
        hits.truncate(limit);
        if !hits.is_empty() || !fuzzy {
            return hits;
        }
        // Fuzzy: letters in order over the newest clips' previews.
        let mut scored: Vec<(i32, Clip)> = self
            .list(3000)
            .into_iter()
            .filter_map(|c| {
                let hay = format!("{} {}", c.search_text(), c.source.as_deref().unwrap_or("")).to_lowercase();
                crate::search::score(&hay, &words, true).map(|s| (s, c))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        scored.into_iter().take(limit).map(|s| s.1).collect()
    }

    /// Milliseconds since the epoch, strictly increasing within the store.
    fn tick(&mut self) -> i64 {
        self.clock = crate::now_ms().max(self.clock + 1);
        self.clock
    }

    pub fn add_text(&mut self, text: String, source: Option<String>, cfg: &config::History) -> Added {
        let hash = content_hash(text.as_bytes());
        self.add(ClipData::Text { text }, hash, source, cfg)
    }

    /// Saves encoded PNG bytes. `hash` folds the same image copied twice into one clip.
    pub fn add_image(&mut self, png: &[u8], width: u32, height: u32, hash: u64, source: Option<String>, cfg: &config::History) -> std::io::Result<Added> {
        self.add_image_file(png, "png", width, height, hash, source, None, cfg)
    }

    /// An image kept in its own format (a GIF stays animated), named by `ext`.
    #[allow(clippy::too_many_arguments)]
    /// `label`: words that find the clip without being part of it; on a clip
    /// already there, new words are added to its label.
    #[allow(clippy::too_many_arguments)]
    pub fn add_image_file(&mut self, bytes: &[u8], ext: &str, width: u32, height: u32, hash: u64, source: Option<String>, label: Option<String>, cfg: &config::History) -> std::io::Result<Added> {
        let label = label.map(|l| l.trim().to_string()).filter(|l| !l.is_empty());
        if let Some(id) = self.find(hash, None) {
            if let Some(l) = &label {
                self.add_label(id, l);
            }
            self.touch(id);
            return Ok(Added::Existing(id));
        }
        let file = format!("{hash:016x}.{ext}");
        let path = self.image_path(&file);
        let tmp = path.with_extension("tmp");
        write_private(&tmp, bytes)?;
        fs::rename(&tmp, &path)?;
        let added = self.add(ClipData::Image { file, width, height, bytes: bytes.len() }, hash, source, cfg);
        if let (Added::New(id), Some(l)) = (&added, &label) {
            self.add_label(*id, l);
        }
        Ok(added)
    }

    /// Remembers where a clip came from on the web (a GIF's address).
    pub fn set_url(&mut self, id: u64, url: &str) {
        let _ = self.db.execute("UPDATE clips SET url = ?1 WHERE id = ?2", params![url, id as i64]);
    }

    /// Where a clip came from on the web, when known.
    pub fn url(&self, id: u64) -> Option<String> {
        self.db.query_row("SELECT url FROM clips WHERE id = ?1", [id as i64], |r| r.get(0)).optional().ok().flatten().flatten()
    }

    /// Adds words to a clip's label, unless they are there already.
    fn add_label(&mut self, id: u64, words: &str) {
        let old: Option<String> = self.db.query_row("SELECT label FROM clips WHERE id = ?1", [id as i64], |r| r.get(0)).optional().ok().flatten().flatten();
        let new = match old {
            Some(o) if o.to_lowercase().split(" · ").any(|p| p == words.to_lowercase()) => return,
            Some(o) if !o.is_empty() => format!("{o} · {words}"),
            _ => words.to_string(),
        };
        let _ = self.db.execute("UPDATE clips SET label = ?1 WHERE id = ?2", params![new, id as i64]);
        self.reload_cache();
    }

    /// Id of a clip with this hash (and text, when given).
    fn find(&self, hash: u64, text: Option<&str>) -> Option<u64> {
        let id: Option<i64> = match text {
            Some(t) => self.db.query_row("SELECT id FROM clips WHERE hash = ?1 AND kind = 'text' AND text = ?2", params![hash as i64, t], |r| r.get(0)).optional().ok().flatten(),
            None => self.db.query_row("SELECT id FROM clips WHERE hash = ?1 AND kind = 'image'", [hash as i64], |r| r.get(0)).optional().ok().flatten(),
        };
        id.map(|i| i as u64)
    }

    fn add(&mut self, data: ClipData, hash: u64, source: Option<String>, cfg: &config::History) -> Added {
        let existing = match &data {
            ClipData::Text { text } => self.find(hash, Some(text)),
            ClipData::Image { .. } => self.find(hash, None),
        };
        if let Some(id) = existing {
            self.touch(id);
            return Added::Existing(id);
        }
        let now = self.tick();
        let id = self.next_id;
        self.next_id += 1;
        self.unpinned += 1;
        let clip = Clip { id: id as u64, data, hash, created: now, last_used: now, uses: 0, pinned: false, pin_order: 0, source, truncated: false, ocr: None, label: None, secret: None, expires: None };
        if let Err(e) = self.insert(&clip) {
            log::error!("saving a clip: {e}");
            return Added::New(clip.id);
        }
        self.cache.insert(0, clip);
        self.cache.truncate(self.memory_items);
        if self.unpinned > cfg.max_items.max(1) as i64 || cfg.max_age_days > 0 {
            self.prune(cfg);
        }
        Added::New(id as u64)
    }

    /// Moves a clip to the top, as if just copied.
    pub fn touch(&mut self, id: u64) {
        let t = self.tick();
        let _ = self.db.execute("UPDATE clips SET last_used = ?1 WHERE id = ?2", params![t, id as i64]);
        self.reload_cache();
    }

    pub fn mark_used(&mut self, id: u64, move_to_top: bool) {
        if move_to_top {
            let t = self.tick();
            let _ = self.db.execute("UPDATE clips SET uses = uses + 1, last_used = ?1 WHERE id = ?2", params![t, id as i64]);
        } else {
            let _ = self.db.execute("UPDATE clips SET uses = uses + 1 WHERE id = ?1", [id as i64]);
        }
        self.reload_cache();
    }

    pub fn set_pinned(&mut self, id: u64, pinned: bool) {
        let next: i64 = self.db.query_row("SELECT coalesce(max(pin_order), -1) + 1 FROM clips WHERE pinned = 1", [], |r| r.get(0)).unwrap_or(0);
        let _ = self.db.execute("UPDATE clips SET pinned = ?1, pin_order = ?2 WHERE id = ?3", params![pinned as i64, next, id as i64]);
        self.load_counters();
        self.reload_cache();
    }

    /// Sets the order of pinned clips; ids not listed keep their order after these.
    pub fn reorder_pinned(&mut self, ids: &[u64]) {
        let rest: Vec<i64> = self
            .db
            .prepare("SELECT id FROM clips WHERE pinned = 1 ORDER BY pin_order, id")
            .and_then(|mut st| st.query_map([], |r| r.get(0))?.collect())
            .unwrap_or_default();
        let order: Vec<i64> = ids.iter().map(|i| *i as i64).chain(rest.into_iter().filter(|r| !ids.contains(&(*r as u64)))).collect();
        if let Ok(tx) = self.db.transaction() {
            for (pos, id) in order.iter().enumerate() {
                let _ = tx.execute("UPDATE clips SET pin_order = ?1 WHERE id = ?2 AND pinned", params![pos as i64, id]);
            }
            let _ = tx.commit();
        }
        self.reload_cache();
    }

    /// Replaces the text of a clip (edit in place).
    pub fn edit_text(&mut self, id: u64, text: String) {
        let hash = content_hash(text.as_bytes());
        let _ = self.db.execute("UPDATE clips SET text = ?1, hash = ?2, bytes = ?3 WHERE id = ?4 AND kind = 'text'", params![text, hash as i64, text.len() as i64, id as i64]);
        self.reload_cache();
    }

    /// Stores text read from an image (`Some("")` marks an image without text).
    pub fn set_ocr(&mut self, id: u64, text: Option<String>) {
        let _ = self.db.execute("UPDATE clips SET ocr = ?1 WHERE id = ?2", params![text, id as i64]);
        self.reload_cache();
    }

    /// Image clips without OCR text, newest first: (id, file).
    pub fn images_without_ocr(&self, limit: usize) -> Vec<(u64, String)> {
        self.db
            .prepare("SELECT id, file FROM clips WHERE kind = 'image' AND ocr IS NULL ORDER BY last_used DESC LIMIT ?1")
            .and_then(|mut st| st.query_map([limit as i64], |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)))?.collect())
            .unwrap_or_default()
    }

    pub fn delete(&mut self, id: u64) {
        self.delete_where("WHERE id = ?1", &[id as i64]);
    }

    pub fn clear(&mut self, keep_pinned: bool) {
        let cond = if keep_pinned { "WHERE pinned = 0" } else { "" };
        self.delete_where(cond, &[]);
    }

    /// Deletes rows matching `cond` and the image files only they used.
    fn delete_where(&mut self, cond: &str, args: &[i64]) {
        let files: Vec<Option<String>> = self
            .db
            .prepare(&format!("SELECT file FROM clips {cond}"))
            .and_then(|mut st| st.query_map(rusqlite::params_from_iter(args.iter()), |r| r.get(0))?.collect())
            .unwrap_or_default();
        let _ = self.db.execute(&format!("DELETE FROM clips {cond}"), rusqlite::params_from_iter(args.iter()));
        self.load_counters();
        for f in files.into_iter().flatten() {
            let used: i64 = self.db.query_row("SELECT count(*) FROM clips WHERE file = ?1", [&f], |r| r.get(0)).unwrap_or(1);
            if used == 0 {
                let _ = fs::remove_file(self.image_path(&f));
            }
        }
        self.reload_cache();
    }

    /// Drops unpinned clips beyond the limits, oldest first.
    pub fn prune(&mut self, cfg: &config::History) {
        let keep = cfg.max_items.max(1) as i64;
        if self.unpinned > keep {
            self.delete_where("WHERE pinned = 0 AND id NOT IN (SELECT id FROM clips WHERE pinned = 0 ORDER BY last_used DESC LIMIT ?1)", &[keep]);
        }
        if cfg.max_age_days > 0 {
            let cutoff = crate::now_ms() - cfg.max_age_days as i64 * 86_400_000;
            self.delete_where("WHERE pinned = 0 AND last_used < ?1", &[cutoff]);
        }
    }

    /// Bytes on disk: database and images.
    pub fn disk_bytes(&self) -> u64 {
        let mut n = 0;
        for f in ["history.db", "history.db-wal"] {
            n += fs::metadata(self.dir.join(f)).map(|m| m.len()).unwrap_or(0);
        }
        if let Ok(rd) = fs::read_dir(self.dir.join("images")) {
            n += rd.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum::<u64>();
        }
        n
    }
}

/// SQL functions the queries use: `ulower(text)`, lowercase for all of
/// Unicode, so short words match "Är" when "är" is typed.
fn functions(db: &Connection) -> rusqlite::Result<()> {
    use rusqlite::functions::FunctionFlags;
    db.create_scalar_function("ulower", 1, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |ctx| {
        Ok(ctx.get::<Option<String>>(0)?.map(|s| s.to_lowercase()))
    })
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tmp() -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!("klistra-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn texts(s: &Store) -> Vec<String> {
        s.list(1000).iter().filter_map(|c| c.text().map(String::from)).collect()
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
        assert!(matches!(s.add_text("a".into(), None, &cfg), Added::Existing(_)));
        assert_eq!(texts(&s), ["a", "c", "b"]);
        let b = s.list(10).iter().find(|c| c.text() == Some("b")).unwrap().id;
        s.set_pinned(b, true);
        for t in ["d", "e", "f", "g"] {
            s.add_text(t.into(), None, &cfg);
        }
        assert_eq!(texts(&s), ["b", "g", "f", "e"]);
        drop(s);
        let s2 = Store::open(&dir);
        assert_eq!(texts(&s2), ["b", "g", "f", "e"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_index_and_previews() {
        let dir = tmp();
        let cfg = config::History::default();
        let mut s = Store::open(&dir);
        s.add_text("Räksmörgås till lunch".into(), Some("kate".into()), &cfg);
        s.add_text("SELECT * FROM users".into(), None, &cfg);
        let long = format!("start {} slut", "x".repeat(5000));
        s.add_text(long.clone(), None, &cfg);
        let hit = |q: &str| s.search(q, 10, false).len();
        assert_eq!(hit("SMÖRG"), 1, "case-insensitive substring through the index");
        assert_eq!(hit("from users"), 1);
        assert_eq!(hit("ka"), 1, "short word matches the source app");
        assert_eq!(hit("nothing here"), 0);
        assert_eq!(s.search("rksmrgs", 10, true).len(), 1, "fuzzy fallback");
        // Lists carry previews; get() returns the whole text.
        let c = s.list(10).into_iter().find(|c| c.text().is_some_and(|t| t.starts_with("start"))).unwrap();
        assert!(c.truncated);
        assert_eq!(c.text().unwrap().chars().count(), PREVIEW_CHARS);
        assert_eq!(s.get(c.id).unwrap().text().unwrap(), long);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn memory_cache_is_bounded() {
        let dir = tmp();
        let cfg = config::History::default();
        let mut s = Store::open(&dir);
        s.set_memory_items(2);
        for i in 0..5 {
            s.add_text(format!("clip {i}"), None, &cfg);
        }
        assert_eq!(s.cache.len(), 2);
        let first = s.list(10).last().unwrap().id;
        assert_eq!(s.get(first).unwrap().text(), Some("clip 0"), "older clips come from disk");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn images_ocr_and_files() {
        let dir = tmp();
        let cfg = config::History::default();
        let mut s = Store::open(&dir);
        let Added::New(id) = s.add_image(b"\x89PNG fake", 2, 3, 42, None, &cfg).unwrap() else { panic!() };
        assert_eq!(s.images_without_ocr(10), vec![(id, format!("{:016x}.png", 42))]);
        s.set_ocr(id, Some("Faktura nummer 1234".into()));
        assert_eq!(s.search("faktura", 10, false).len(), 1, "OCR text is searchable");
        assert!(s.images_without_ocr(10).is_empty());
        let path = s.image_path(&format!("{:016x}.png", 42));
        assert!(path.exists());
        s.clear(false);
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrates_json() {
        let dir = tmp();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("history.json"), r#"{"next_id":3,"clips":[{"id":2,"kind":"text","text":"old clip","hash":7,"created":1,"last_used":5}]}"#).unwrap();
        let s = Store::open(&dir);
        assert_eq!(texts(&s), ["old clip"]);
        assert!(dir.join("history.json.migrated").exists());
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn labels_find_gifs() {
        let dir = tmp();
        let mut s = Store::open(&dir);
        let cfg = config::History::default();
        let Added::New(id) = s.add_image_file(b"GIF89a fake", "gif", 4, 4, 77, Some("GIFs".into()), Some("dancing cat".into()), &cfg).unwrap() else { panic!() };
        assert_eq!(s.get(id).unwrap().label.as_deref(), Some("dancing cat"));
        assert_eq!(s.search("dancing", 10, false).first().map(|c| c.id), Some(id));
        // The same GIF found by another search keeps both.
        let again = s.add_image_file(b"GIF89a fake", "gif", 4, 4, 77, Some("GIFs".into()), Some("happy".into()), &cfg).unwrap();
        assert_eq!(again, Added::Existing(id));
        assert_eq!(s.get(id).unwrap().label.as_deref(), Some("dancing cat · happy"));
        assert_eq!(s.url(id), None);
        s.set_url(id, "https://example.com/cat.gif");
        assert_eq!(s.url(id).as_deref(), Some("https://example.com/cat.gif"));
        assert_eq!(s.search("happy", 10, false).first().map(|c| c.id), Some(id));
        // Short words go through LIKE.
        assert_eq!(s.search("ca", 10, false).first().map(|c| c.id), Some(id));
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn ids_are_not_reused_after_deleting_the_newest() {
        let dir = tmp();
        let cfg = config::History::default();
        let mut s = Store::open(&dir);
        let Added::New(a) = s.add_text("first".into(), None, &cfg) else { panic!() };
        let Added::New(b) = s.add_text("second".into(), None, &cfg) else { panic!() };
        s.delete(b);
        let Added::New(c) = s.add_text("third".into(), None, &cfg) else { panic!() };
        assert!(c > b && b > a, "{a} {b} {c}");
        s.set_pinned(a, true);
        s.delete(c);
        let Added::New(d) = s.add_text("fourth".into(), None, &cfg) else { panic!() };
        assert!(d > c);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_ranks_over_all_matches() {
        let dir = tmp();
        let cfg = config::History { max_items: 5000, ..Default::default() };
        let mut s = Store::open(&dir);
        let Added::New(old) = s.add_text("common alpha word, Är xy here".into(), None, &cfg) else { panic!() };
        let Added::New(fav) = s.add_text("common alpha favorite".into(), None, &cfg) else { panic!() };
        s.set_pinned(fav, true);
        // "common" matches more than 2000 clips (walked in list order),
        // "alpha" about 1000 (taken from the index): both paths are tested.
        for i in 0..2100 {
            s.add_text(if i < 1000 { format!("common alpha {i}") } else { format!("common {i}") }, None, &cfg);
        }
        let ids = |s: &Store, q: &str| s.search(q, 20, false).into_iter().map(|c| c.id).collect::<Vec<_>>();
        for w in ["common", "alpha"] {
            assert_eq!(ids(&s, w).first(), Some(&fav), "favorites come first even when old");
            assert_eq!(ids(&s, &format!("{w} xy")), vec![old], "short words filter before the limit");
            assert_eq!(ids(&s, &format!("är {w}")), vec![old], "short words fold case beyond ASCII");
            assert_eq!(ids(&s, &format!("ÄR {}", w.to_uppercase())), vec![old]);
            assert!(!ids(&s, w).contains(&old));
        }
        s.mark_used(old, true);
        for w in ["common", "alpha"] {
            assert_eq!(ids(&s, w)[..2], [fav, old], "recently used old clip is found");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// `cargo test --release -p klistra-core --features store -- --ignored --nocapture bench`
    #[test]
    #[ignore]
    fn bench_search() {
        let words = ["faktura", "möte", "torsdag", "SELECT", "users", "https://github.com", "räksmörgås", "deploy", "kafka", "topic", "Stockholm", "lösenord", "konfiguration", "error", "timeout", "klistra", "glass", "rust", "fn main", "println"];
        for n in [10_000usize, 100_000] {
            let dir = std::env::temp_dir().join(format!("klistra-bench-{n}"));
            let _ = fs::remove_dir_all(&dir);
            let cfg = config::History { max_items: n + 10, ..Default::default() };
            let mut s = Store::open(&dir);
            let t = std::time::Instant::now();
            s.db.execute_batch("BEGIN").unwrap();
            let mut seed = 12345u64;
            for i in 0..n {
                let mut text = String::new();
                for _ in 0..(10 + i % 60) {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    text.push_str(words[(seed >> 33) as usize % words.len()]);
                    text.push(' ');
                }
                text.push_str(&format!("id{i}"));
                s.add_text(text, Some("bench".into()), &cfg);
            }
            s.db.execute_batch("COMMIT").unwrap();
            let insert = t.elapsed();
            let size = s.disk_bytes();
            for q in ["räksmörg", "kafka topic", "id4242", "smör deploy error", "zzzz"] {
                let t = std::time::Instant::now();
                let runs = 50;
                let mut hits = 0;
                for _ in 0..runs {
                    hits = s.search(q, 200, false).len();
                }
                let per = t.elapsed() / runs;
                println!("{n:>7} clips  {q:<20} {hits:>4} hits  {:>8.2} ms", per.as_secs_f64() * 1000.0);
            }
            let t = std::time::Instant::now();
            let l = s.list(500).len();
            println!("{n:>7} clips  list newest {l}        {:>8.2} ms   (insert {:.1} s, {} MB on disk)", t.elapsed().as_secs_f64() * 1000.0, insert.as_secs_f64(), size / 1_000_000);
            let _ = fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(test)]
mod migrate_probe {
    /// Opens a copy of a real history (KLISTRA_DB_DIR) with this version.
    #[test]
    #[ignore]
    fn opens_a_real_copy() {
        let dir = std::path::PathBuf::from(std::env::var("KLISTRA_DB_DIR").unwrap());
        let s = super::Store::open(&dir);
        println!("clips: {}", s.len());
        println!("search 'the': {}", s.search("the", 50, false).len());
        let has = s.db.prepare("SELECT label FROM clips_fts LIMIT 0").is_ok();
        println!("fts has label: {has}");
    }
}
