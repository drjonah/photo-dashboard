//! First-run import of the Python index so nothing is lost.

use rusqlite::Connection;
use std::path::Path;

use crate::db::{python_home, Db};
use crate::error::Result;

pub fn import_python_index(db: &Db, from: Option<&Path>) -> Result<bool> {
    let src_home = from.map(Path::to_path_buf).unwrap_or_else(python_home);
    let src_db = src_home.join("library.db");
    if !src_db.exists() {
        return Ok(false);
    }
    let already: i64 = db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM sources", [], |r| r.get(0))?))?;
    if already > 0 {
        return Ok(false);
    }
    let src = Connection::open(&src_db)?;
    db.with(|dst| {
        dst.execute("ATTACH DATABASE ?1 AS py", [src_db.to_string_lossy().as_ref()])?;
        for table in [
            "sources", "files", "rules", "keepers", "similar_keepers", "history", "trash", "log",
            "settings", "vision", "places", "clip", "favorites", "albums", "album_items", "events", "event_items",
        ] {
            let exists: i64 = src.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
                [table],
                |r| r.get(0),
            )?;
            if exists == 0 {
                continue;
            }
            let _ = dst.execute(&format!("INSERT OR IGNORE INTO {table} SELECT * FROM py.{table}"), []);
        }
        let fts: i64 = src.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name='smart_fts'",
            [],
            |r| r.get(0),
        )?;
        if fts > 0 {
            let _ = dst.execute("INSERT INTO smart_fts(rowid,name,camera,taken,place,labels,ocr) SELECT rowid,name,camera,taken,place,labels,ocr FROM py.smart_fts", []);
        }
        dst.execute("DETACH DATABASE py", [])?;
        Ok(())
    })?;
    // Copy kept thumbnails so unplugged drives stay browsable.
    let src_thumbs = src_home.join("thumbs");
    let dst_thumbs = db.home.join("thumbs");
    if src_thumbs.is_dir() {
        std::fs::create_dir_all(&dst_thumbs)?;
        if let Ok(rd) = std::fs::read_dir(&src_thumbs) {
            for e in rd.flatten() {
                let dest = dst_thumbs.join(e.file_name());
                if !dest.exists() {
                    let _ = std::fs::copy(e.path(), dest);
                }
            }
        }
    }
    db.bump();
    Ok(true)
}
