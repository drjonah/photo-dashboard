//! High-level engine used by the Tauri app and by tests.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::albums;
use crate::browse;
use crate::clip;
use crate::db::Db;
use crate::drives;
use crate::error::{Error, Result};
use crate::events;
use crate::import;
use crate::indexer;
use crate::library::{self, ITEM};
use crate::mover;
use crate::scanner::{self, ScanCtl, ScanStatus};
use crate::smartsearch;
use crate::thumbs::Thumbs;

#[derive(Clone)]
pub struct Engine {
    pub db: Arc<Db>,
    pub thumbs: Arc<Thumbs>,
    scans: Arc<parking_lot::Mutex<HashMap<i64, Arc<ScanCtl>>>>,
    last_error: Arc<parking_lot::Mutex<HashMap<i64, String>>>,
    scan_status: Arc<parking_lot::Mutex<HashMap<i64, ScanStatus>>>,
    indexing: Arc<AtomicBool>,
    sample: bool,
}

impl Engine {
    pub fn open(home: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(home, false)
    }

    pub fn open_with(home: impl AsRef<Path>, sample: bool) -> Result<Self> {
        let db = Arc::new(Db::open(home)?);
        db.with(|c| {
            c.execute("UPDATE sources SET scan_state='paused' WHERE scan_state='scanning'", [])?;
            Ok(())
        })?;
        let _ = import::import_python_index(&db, None);
        mover::recover(&db)?;
        albums::sync(&db)?;
        let _ = events::recompute(&db, false);
        let thumbs = Arc::new(Thumbs::new(&db.home));
        Ok(Self {
            db,
            thumbs,
            scans: Arc::new(parking_lot::Mutex::new(HashMap::new())),
            last_error: Arc::new(parking_lot::Mutex::new(HashMap::new())),
            scan_status: Arc::new(parking_lot::Mutex::new(HashMap::new())),
            indexing: Arc::new(AtomicBool::new(false)),
            sample,
        })
    }

    pub fn sources(&self) -> Result<Vec<Value>> {
        self.db.with(|c| {
            let mut stmt = c.prepare("SELECT * FROM sources ORDER BY position, id")?;
            let mut out = Vec::new();
            for r in stmt.query_map([], crate::db::json_row)? {
                out.push(r?);
            }
            Ok(out)
        })
    }

    fn source(&self, sid: i64) -> Result<Value> {
        self.sources()?
            .into_iter()
            .find(|s| s["id"].as_i64() == Some(sid))
            .ok_or_else(|| Error::msg("That drive isn't in the list any more."))
    }

    pub fn scanning(&self) -> bool {
        !self.scans.lock().is_empty()
    }

    fn not_busy(&self) -> Result<()> {
        if self.scanning() {
            return Err(Error::msg("Still reading a drive. Wait for it to finish, or pause it."));
        }
        Ok(())
    }

    pub fn add_drive(&self, path: &Path, name: Option<&str>) -> Result<Value> {
        let (volume, rel) = drives::locate(path)?;
        for s in self.sources()? {
            if drives::overlaps(
                s["volume"].as_str().unwrap_or(""),
                s["rel"].as_str().unwrap_or(""),
                &volume,
                &rel,
            ) {
                return Err(Error::msg(format!(
                    "That folder is already covered by {}.",
                    s["name"].as_str().unwrap_or("a drive")
                )));
            }
        }
        let name = name
            .map(|s| s.to_string())
            .unwrap_or_else(|| path.file_name().map(|s| s.to_string_lossy().into()).unwrap_or_else(|| "Drive".into()));
        let name: String = name.chars().take(60).collect();
        let id = self.db.with(|c| {
            let pos: i64 = c.query_row("SELECT COALESCE(MAX(position),0)+1 FROM sources", [], |r| r.get(0))?;
            c.execute(
                "INSERT INTO sources(name,volume,rel,position) VALUES(?1,?2,?3,?4)",
                rusqlite::params![name, volume, rel, pos],
            )?;
            Ok(c.last_insert_rowid())
        })?;
        Ok(json!({"id": id}))
    }

    pub fn remove_drive(&self, sid: i64) -> Result<()> {
        self.not_busy()?;
        let s = self.source(sid)?;
        let pending: i64 = self.db.with(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM trash WHERE source=?1 AND status NOT IN ('restored','emptied')",
                [sid],
                |r| r.get(0),
            )?)
        })?;
        if pending > 0 {
            return Err(Error::msg("This drive still has files in To Delete. Restore or empty them first."));
        }
        self.db.tx(|c| {
            let ids: Vec<i64> = {
                let mut stmt = c.prepare("SELECT id FROM files WHERE source=?1")?;
                let rows = stmt.query_map([sid], |r| r.get(0))?;
                rows.filter_map(|r| r.ok()).collect()
            };
            for chunk in ids.chunks(500) {
                let marks = chunk.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
                for t in ["vision", "places", "clip"] {
                    c.execute(&format!("DELETE FROM {t} WHERE file IN ({marks})"), [])?;
                }
                c.execute(&format!("DELETE FROM smart_fts WHERE rowid IN ({marks})"), [])?;
            }
            c.execute("DELETE FROM files WHERE source=?1", [sid])?;
            c.execute("DELETE FROM rules WHERE source=?1", [sid])?;
            c.execute("DELETE FROM sources WHERE id=?1", [sid])?;
            Ok(())
        })?;
        library::regroup(&self.db)?;
        library::regroup_similar(&self.db)?;
        albums::sync(&self.db)?;
        events::recompute(&self.db, true)?;
        let _ = s;
        Ok(())
    }

    pub fn reorder(&self, ids: &[i64]) -> Result<()> {
        self.db.tx(|c| {
            for (i, sid) in ids.iter().enumerate() {
                c.execute("UPDATE sources SET position=?1 WHERE id=?2", rusqlite::params![(i as i64) + 1, sid])?;
            }
            Ok(())
        })?;
        library::regroup(&self.db)?;
        Ok(())
    }

    pub fn rename_drive(&self, sid: i64, name: &str) -> Result<()> {
        let name: String = name.trim().chars().take(60).collect();
        let name = if name.is_empty() { "Drive".into() } else { name };
        self.db.with(|c| {
            c.execute("UPDATE sources SET name=?1 WHERE id=?2", rusqlite::params![name, sid])?;
            Ok(())
        })
    }

    pub fn set_rule(&self, sid: i64, folder: &str, rule: Option<&str>) -> Result<Value> {
        self.not_busy()?;
        if !matches!(rule, None | Some("skip") | Some("protect")) {
            return Err(Error::msg("rule"));
        }
        let old: Option<String> = self.db.with(|c| {
            Ok(c.query_row(
                "SELECT rule FROM rules WHERE source=?1 AND dir=?2",
                rusqlite::params![sid, folder],
                |r| r.get(0),
            )
            .optional()?)
        })?;
        self.db.with(|c| {
            c.execute("DELETE FROM rules WHERE source=?1 AND dir=?2", rusqlite::params![sid, folder])?;
            if let Some(rule) = rule {
                c.execute("INSERT INTO rules VALUES(?1,?2,?3)", rusqlite::params![sid, folder, rule])?;
            }
            Ok(())
        })?;
        library::apply_rules(&self.db, sid)?;
        library::regroup(&self.db)?;
        Ok(json!({"rescan": old.as_deref() == Some("skip") && rule != Some("skip")}))
    }

    pub fn scan_blocking(&self, sid: i64) -> Result<()> {
        let ctl = ScanCtl { stop: AtomicBool::new(false) };
        scanner::scan_source(&self.db, sid, &ctl, |_| {})?;
        let _ = indexer::run(&self.db);
        Ok(())
    }

    pub fn scan(&self, sid: i64) -> Result<()> {
        if self.scans.lock().contains_key(&sid) {
            return Ok(());
        }
        let ctl = Arc::new(ScanCtl { stop: AtomicBool::new(false) });
        self.scans.lock().insert(sid, ctl.clone());
        self.last_error.lock().remove(&sid);
        let db = self.db.clone();
        let scans = self.scans.clone();
        let last_error = self.last_error.clone();
        let scan_status = self.scan_status.clone();
        let indexing = self.indexing.clone();
        std::thread::spawn(move || {
            let status_map = scan_status.clone();
            let result = scanner::scan_source(&db, sid, &ctl, move |st| {
                status_map.lock().insert(sid, st);
            });
            match result {
                Ok(()) => {
                    indexing.store(true, Ordering::SeqCst);
                    let _ = indexer::run(&db);
                    indexing.store(false, Ordering::SeqCst);
                }
                Err(e) => {
                    last_error.lock().insert(sid, e.to_string());
                }
            }
            scans.lock().remove(&sid);
            scan_status.lock().remove(&sid);
        });
        Ok(())
    }

    pub fn pause(&self, sid: i64) {
        if let Some(ctl) = self.scans.lock().get(&sid) {
            ctl.stop.store(true, Ordering::SeqCst);
        }
    }

    pub fn drive_list(&self) -> Result<Vec<Value>> {
        let kinds = library::storage(&self.db)?;
        let mut out = Vec::new();
        for s in self.sources()? {
            let id = s["id"].as_i64().unwrap();
            let volume = s["volume"].as_str().unwrap_or("");
            let rel = s["rel"].as_str().unwrap_or("");
            let root = drives::root(volume, rel, false);
            let mine = kinds.get(&id).cloned().unwrap_or(json!({"dup": 0, "shot": 0, "rest": 0}));
            let (mut total, mut used) = root.as_ref().and_then(|p| drives::usage(p)).unwrap_or((
                s["total_bytes"].as_i64().unwrap_or(0) as u64,
                s["used_bytes"].as_i64().unwrap_or(0) as u64,
            ));
            if self.sample {
                total = if s["name"] != "Old Seagate" { 48_000_000 } else { 24_000_000 };
                used = mine["dup"].as_u64().unwrap_or(0) + mine["shot"].as_u64().unwrap_or(0) + mine["rest"].as_u64().unwrap_or(0) + total / 6;
            }
            let n: i64 = self.db.with(|c| {
                Ok(c.query_row(&format!("SELECT COUNT(*) FROM files WHERE source=?1 AND {ITEM}"), [id], |r| r.get(0))?)
            })?;
            out.push(json!({
                "id": id,
                "name": s["name"],
                "items": n,
                "connected": root.is_some(),
                "path": root.as_ref().map(|p| p.to_string_lossy()),
                "writable": root.as_ref().map(|p| drives::writable(p)).unwrap_or(false),
                "whole": self.sample || rel.is_empty(),
                "kinds": mine,
                "last_scan": s["last_scan"],
                "scan_state": s["scan_state"],
                "error": self.last_error.lock().get(&id),
                "unreadable": s["last_errors"],
                "total": total,
                "used": used,
                "scan": self.scan_status.lock().get(&id),
            }));
        }
        Ok(out)
    }

    pub fn volumes(&self) -> Result<Vec<Value>> {
        let have: Vec<(String, String)> = self
            .sources()?
            .iter()
            .map(|s| {
                (
                    s["volume"].as_str().unwrap_or("").to_string(),
                    s["rel"].as_str().unwrap_or("").to_string(),
                )
            })
            .collect();
        let mut out = Vec::new();
        for (vid, path) in drives::mounts(true) {
            let (total, used) = drives::usage(&path).unwrap_or((0, 0));
            out.push(json!({
                "name": path.file_name().map(|s| s.to_string_lossy()).unwrap_or_default(),
                "path": path.to_string_lossy(),
                "total": total,
                "used": used,
                "added": have.iter().any(|(v, _)| v == &vid),
            }));
        }
        Ok(out)
    }

    pub fn tree(&self, sid: i64, folder: &str) -> Result<Value> {
        let s = self.source(sid)?;
        let volume = s["volume"].as_str().unwrap_or("");
        let rel = s["rel"].as_str().unwrap_or("");
        let root = drives::root(volume, rel, false);
        let rules: HashMap<String, String> = self.db.with(|c| {
            let mut stmt = c.prepare("SELECT dir, rule FROM rules WHERE source=?1")?;
            let rows = stmt.query_map([sid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            Ok(rows.filter_map(|r| r.ok()).collect())
        })?;
        let counts: HashMap<String, i64> = self.db.with(|c| {
            let mut stmt = c.prepare(&format!(
                "SELECT dir, COUNT(*) n FROM files WHERE source=?1 AND {ITEM} GROUP BY dir"
            ))?;
            let rows = stmt.query_map([sid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            Ok(rows.filter_map(|r| r.ok()).collect())
        })?;
        let mut names = std::collections::HashSet::new();
        let mut unread_here = false;
        if let Some(root) = &root {
            let path = root.join(folder);
            match std::fs::read_dir(&path) {
                Ok(rd) => {
                    for e in rd.flatten() {
                        let name = e.file_name().to_string_lossy().into_owned();
                        if e.path().is_dir() && !name.starts_with('.') && name != drives::TRASH {
                            names.insert(name);
                        }
                    }
                }
                Err(_) => unread_here = true,
            }
        }
        let prefix = if folder.is_empty() { String::new() } else { format!("{folder}/") };
        for d in counts.keys().chain(rules.keys()) {
            if d.starts_with(&prefix) && d != folder && !d.is_empty() {
                if let Some(rest) = d.strip_prefix(&prefix) {
                    names.insert(rest.split('/').next().unwrap_or(rest).to_string());
                }
            }
        }
        let mut folders = Vec::new();
        let mut list: Vec<_> = names.into_iter().collect();
        list.sort_by_key(|n| n.to_lowercase());
        for n in list {
            let d = format!("{prefix}{n}");
            let items: i64 = counts.iter().filter(|(k, _)| drives::inside(k, &d)).map(|(_, c)| *c).sum();
            folders.push(json!({
                "name": n,
                "dir": d,
                "rule": rules.get(&d),
                "items": items,
                "unread": false,
            }));
        }
        Ok(json!({"dir": folder, "folders": folders, "connected": root.is_some(), "unread": unread_here}))
    }

    pub fn state(&self) -> Result<Value> {
        let trash = mover::trash_list(&self.db)?;
        let mut index = indexer::status(&self.db)?;
        index["running"] = json!(self.indexing.load(Ordering::SeqCst));
        Ok(json!({
            "drives": self.drive_list()?,
            "piles": library::counts(&self.db)?,
            "library": browse::count(&self.db)?,
            "trash": trash,
            "can_undo": self.db.with(|c| Ok(c.query_row("SELECT 1 FROM history LIMIT 1", [], |_| Ok(true)).unwrap_or(false)))?,
            "albums": albums::list_albums(&self.db)?,
            "favorites": albums::favorite_ids(&self.db)?.len(),
            "clip": clip::status(&self.db.home, self.db.setting("clip_enabled")?.as_deref() == Some("1")),
            "index": index,
            "folders": library::folder_matches(&self.db)?.into_iter().take(50).collect::<Vec<_>>(),
            "sample": self.sample,
            "rev": self.db.rev(),
        }))
    }

    pub fn thumb_path(&self, fid: i64, px: u32) -> Result<Option<PathBuf>> {
        let row = self.db.with(|c| {
            Ok(c.query_row("SELECT source, rel, quick, kind, state FROM files WHERE id=?1", [fid], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?)
        })?;
        let key = row.2.unwrap_or_default();
        if let Some(p) = self.thumbs.cached(&key, px) {
            return Ok(Some(p));
        }
        let src = self.db.with(|c| {
            Ok(c.query_row("SELECT volume, rel FROM sources WHERE id=?1", [row.0], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?)
        })?;
        if let Some(root) = drives::root(&src.0, &src.1, false) {
            let path = root.join(&row.1);
            if path.is_file() {
                return Ok(self.thumbs.get(&key, px, &path, &row.3));
            }
        }
        Ok(self.thumbs.cached(&key, 480))
    }

    pub fn original_path(&self, fid: i64) -> Result<Value> {
        match browse::original_path(&self.db, fid) {
            Ok((row, path)) => Ok(json!({"path": path, "kind": row.kind, "name": row.name, "online": true})),
            Err(e) => Ok(json!({"online": false, "error": e.to_string()})),
        }
    }

    pub fn start_index(&self) -> Result<Value> {
        if self.indexing.swap(true, Ordering::SeqCst) {
            return indexer::status(&self.db);
        }
        let db = self.db.clone();
        let indexing = self.indexing.clone();
        std::thread::spawn(move || {
            let _ = indexer::run(&db);
            indexing.store(false, Ordering::SeqCst);
        });
        let mut st = indexer::status(&self.db)?;
        st["running"] = json!(true);
        Ok(st)
    }

    pub fn search(&self, q: &str, limit: i64) -> Result<Value> {
        smartsearch::search(&self.db, q, limit)
    }

    pub fn log(&self) -> Result<Value> {
        self.db.with(|c| {
            let mut stmt = c.prepare("SELECT * FROM log ORDER BY id DESC LIMIT 500")?;
            let rows: Vec<Value> = stmt.query_map([], crate::db::json_row)?.filter_map(|r| r.ok()).collect();
            Ok(json!(rows))
        })
    }

    pub fn keep_all(&self, key: &str) -> Result<i64> {
        let ids: Vec<i64> = self.db.with(|c| {
            if let Some(gid) = key.strip_prefix("s:") {
                let gid: i64 = gid.parse().unwrap_or(0);
                let mut stmt = c.prepare(&format!(
                    "SELECT id FROM files WHERE {} AND is_extra=0 AND similar=?1",
                    library::OPEN
                ))?;
                let rows = stmt.query_map([gid], |r| r.get(0))?;
                Ok(rows.filter_map(|r| r.ok()).collect())
            } else {
                let mut stmt = c.prepare(&format!("SELECT id FROM files WHERE {} AND full=?1", library::OPEN))?;
                let rows = stmt.query_map([key], |r| r.get(0))?;
                Ok(rows.filter_map(|r| r.ok()).collect())
            }
        })?;
        library::decide(&self.db, &ids, Some("keep"), false)
    }
}

use rusqlite::OptionalExtension;
