//! One photo or video in full, and where its file is.

use chrono::{Datelike, NaiveDate};
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use std::path::PathBuf;

use crate::albums;
use crate::db::Db;
use crate::drives;
use crate::error::{Error, Result};
use crate::library::{self, file_from_row, public, FileRow, ITEM, ONE};

fn leap(year: i32) -> bool {
    NaiveDate::from_ymd_opt(year, 2, 29).is_some()
}

/// Photos from February 29 show on the 28th in years without one.
pub fn on_this_day_keys(today: NaiveDate) -> Vec<(u32, u32)> {
    let mut keys = vec![(today.month(), today.day())];
    if today.month() == 2 && today.day() == 28 && !leap(today.year()) {
        keys.push((2, 29));
    }
    keys
}

pub fn count(db: &Db, shots: bool) -> Result<i64> {
    let which = if shots { "" } else { " AND shot=0" };
    db.read(|c| Ok(c.query_row(&format!("SELECT COUNT(*) FROM files WHERE {ONE}{which}"), [], |r| r.get(0))?))
}

struct Drive {
    name: String,
    root: Option<PathBuf>,
}

fn drive(db: &Db, id: i64) -> Result<Drive> {
    let row: Option<(String, String, String)> = db.read(|c| {
        Ok(c.query_row("SELECT name, volume, rel FROM sources WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?)
    })?;
    Ok(match row {
        Some((name, volume, rel)) => Drive { name, root: drives::root(&volume, &rel, false) },
        None => Drive { name: "Removed drive".into(), root: None },
    })
}

fn row(db: &Db, fid: i64) -> Result<FileRow> {
    db.read(|c| {
        c.query_row("SELECT * FROM files WHERE id=?1", [fid], file_from_row)
            .optional()?
            .ok_or_else(|| Error::msg("That photo is no longer in the library."))
    })
}

/// Where a file is under its drive. What is in To Delete has another place than it came from.
fn rel_now(db: &Db, r: &FileRow) -> Result<String> {
    if r.state != "trashed" {
        return Ok(r.rel.clone());
    }
    let moved: Option<String> = db.read(|c| {
        Ok(c.query_row("SELECT trash_rel FROM trash WHERE file=?1 AND status='moved' ORDER BY id DESC LIMIT 1", [r.id], |t| t.get(0))
            .optional()?)
    })?;
    Ok(moved.unwrap_or_else(|| r.rel.clone()))
}

/// The row and the file itself, if its drive is plugged in and the file is there.
pub fn locate(db: &Db, fid: i64) -> Result<(FileRow, Option<PathBuf>)> {
    let r = row(db, fid)?;
    let Some(root) = drive(db, r.source)?.root else { return Ok((r, None)) };
    let path = root.join(rel_now(db, &r)?);
    let found = path.is_file().then_some(path);
    Ok((r, found))
}

pub fn original_path(db: &Db, fid: i64) -> Result<(FileRow, PathBuf)> {
    let (r, path) = locate(db, fid)?;
    if let Some(path) = path {
        return Ok((r, path));
    }
    let d = drive(db, r.source)?;
    Err(Error::msg(match d.root {
        None => format!("Plug in {} to open the original.", d.name),
        Some(_) => format!("The file isn't on {} any more. Scan the drive again.", d.name),
    }))
}

pub fn item(db: &Db, fid: i64) -> Result<Value> {
    let (r, path) = locate(db, fid)?;
    let d = drive(db, r.source)?;
    let mut out = public(&r);
    out["state"] = json!(r.state);
    out["drive"] = json!(d.name);
    out["connected"] = json!(d.root.is_some());
    out["original"] = json!(path.is_some());
    out["fav"] = json!(albums::is_fav(db, &r)?);
    out["album_list"] = json!(albums::albums_for(db, &r)?);
    out["labels"] = json!(r.labels.as_deref().unwrap_or("").split(", ").filter(|s| !s.is_empty()).take(6).collect::<Vec<_>>());
    out["why"] = json!(db.read(|c| crate::recommend::why(c, fid, r.quick.as_deref().unwrap_or("")))?);
    out["people"] = json!(db.read(|c| crate::people::in_photo(c, r.quick.as_deref().unwrap_or("")))?);
    out["text"] = json!(r.ocr.as_deref().unwrap_or("").chars().take(600).collect::<String>());
    let parts: Vec<Value> = db.read(|c| {
        let mut stmt = c.prepare_cached("SELECT id, name, kind, size FROM files WHERE parent=?1 AND state=?2")?;
        let rows = stmt.query_map(rusqlite::params![fid, r.state], |k| {
            Ok(json!({"id": k.get::<_, i64>(0)?, "name": k.get::<_, String>(1)?, "kind": k.get::<_, String>(2)?, "size": k.get::<_, i64>(3)?}))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    out["parts"] = json!(parts);
    // Every other place this exact photo is kept.
    let mut copies = Vec::new();
    if let Some(full) = &r.full {
        let rows: Vec<FileRow> = db.read(|c| {
            let same = if r.parent.is_some() { "state='ok' AND parent IS NOT NULL" } else { ITEM };
            let mut stmt = c.prepare_cached(&format!("SELECT * FROM files WHERE {same} AND full=?1 AND id!=?2 ORDER BY source, rel"))?;
            let rows = stmt.query_map(rusqlite::params![full, fid], file_from_row)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        for c in rows {
            let d = drive(db, c.source)?;
            copies.push(json!({"id": c.id, "drive": d.name, "rel": c.rel, "connected": d.root.is_some(), "decision": c.decision, "protected": c.protected}));
        }
    }
    out["copies_list"] = json!(copies);
    if let Some(gid) = r.similar.filter(|_| r.is_extra == 0 && r.state == "ok") {
        out["alike_items"] = library::similar_group(db, gid)?["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|i| i["id"] != fid)
            .map(|i| i["id"].clone())
            .collect();
    }
    Ok(out)
}
