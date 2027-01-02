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
use crate::export;
use crate::import;
use crate::indexer;
use crate::library::{self, ITEM};
use crate::mover;
use crate::scanner::{self, ScanCtl, ScanStatus};
use crate::smartsearch;
use crate::thumbs::Thumbs;

pub struct Engine {
    pub db: Arc<Db>,
    pub thumbs: Thumbs,
    scans: parking_lot::Mutex<HashMap<i64, Arc<ScanCtl>>>,
    last_error: parking_lot::Mutex<HashMap<i64, String>>,
    scan_status: parking_lot::Mutex<HashMap<i64, ScanStatus>>,
}

impl Engine {
    pub fn open(home: impl AsRef<Path>) -> Result<Self> {
        let db = Arc::new(Db::open(home)?);
        db.with(|c| {
            c.execute("UPDATE sources SET scan_state='paused' WHERE scan_state='scanning'", [])?;
            Ok(())
        })?;
        let _ = import::import_python_index(&db, None);
        mover::recover(&db)?;
        albums::sync(&db)?;
        let _ = crate::events::recompute(&db, false);
        let thumbs = Thumbs::new(&db.home);
        Ok(Self {
            db,
            thumbs,
            scans: parking_lot::Mutex::new(HashMap::new()),
            last_error: parking_lot::Mutex::new(HashMap::new()),
            scan_status: parking_lot::Mutex::new(HashMap::new()),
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
        let engine_status = {
            // status updates happen on this thread via callback; keep simple
        };
        let _ = engine_status;
        std::thread::spawn({
            let ctl = ctl.clone();
            move || {
                let result = scanner::scan_source(&db, sid, &ctl, |_| {});
                if result.is_ok() {
                    let _ = indexer::run(&db);
                }
                result
            }
        });
        Ok(())
    }

    pub fn pause(&self, sid: i64) {
        if let Some(ctl) = self.scans.lock().get(&sid) {
            ctl.stop.store(true, Ordering::SeqCst);
        }
    }

    pub fn drive_list(&self) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        for s in self.sources()? {
            let id = s["id"].as_i64().unwrap();
            let volume = s["volume"].as_str().unwrap_or("");
            let rel = s["rel"].as_str().unwrap_or("");
            let root = drives::root(volume, rel, false);
            let (total, used) = root.as_ref().and_then(|p| drives::usage(p)).unwrap_or((
                s["total_bytes"].as_i64().unwrap_or(0) as u64,
                s["used_bytes"].as_i64().unwrap_or(0) as u64,
            ));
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

    pub fn state(&self) -> Result<Value> {
        let trash = mover::trash_list(&self.db)?;
        Ok(json!({
            "drives": self.drive_list()?,
            "piles": library::counts(&self.db)?,
            "library": browse::count(&self.db)?,
            "trash": trash,
            "can_undo": self.db.with(|c| Ok(c.query_row("SELECT 1 FROM history LIMIT 1", [], |_| Ok(true)).unwrap_or(false)))?,
            "albums": albums::list_albums(&self.db)?,
            "favorites": albums::favorite_ids(&self.db)?.len(),
            "clip": clip::status(&self.db.home, self.db.setting("clip_enabled")?.as_deref() == Some("1")),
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
}
