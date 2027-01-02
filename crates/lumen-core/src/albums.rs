//! Favorites and albums, keyed by content hash so rescans and moves keep them.

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use crate::db::{now, Db};
use crate::error::{Error, Result};
use crate::library::{file_from_row, FileRow, ITEM};

pub fn content_key(row: &FileRow) -> Option<String> {
    if let Some(full) = &row.full {
        return Some(format!("f:{full}"));
    }
    row.quick.as_ref().map(|q| format!("q:{q}"))
}

fn matches(row: &FileRow, full: &Option<String>, quick: &str) -> bool {
    if let (Some(sf), Some(rf)) = (full, &row.full) {
        return sf == rf;
    }
    row.quick.as_deref() == Some(quick)
}

fn row(db: &Db, fid: i64) -> Result<FileRow> {
    db.with(|c| {
        c.query_row(&format!("SELECT * FROM files WHERE id=?1 AND {ITEM}"), [fid], file_from_row)
            .optional()?
            .ok_or_else(|| Error::msg("That photo is no longer in the library."))
    })
    .and_then(|r| {
        if content_key(&r).is_none() {
            Err(Error::msg("That photo has not been fingerprinted yet."))
        } else {
            Ok(r)
        }
    })
}

pub fn is_fav(db: &Db, row: &FileRow) -> Result<bool> {
    if row.quick.is_none() {
        return Ok(false);
    }
    db.with(|c| {
        let mut stmt = c.prepare("SELECT quick, full FROM favorites")?;
        for r in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))? {
            let (q, f) = r?;
            if matches(row, &f, &q) {
                return Ok(true);
            }
        }
        Ok(false)
    })
}

pub fn album_names(db: &Db, row: &FileRow) -> Result<Vec<String>> {
    db.with(|c| {
        let mut names = Vec::new();
        let mut albums = c.prepare("SELECT id, name FROM albums ORDER BY name")?;
        for a in albums.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
            let (id, name) = a?;
            let mut items = c.prepare("SELECT quick, full FROM album_items WHERE album=?1")?;
            for it in items.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))? {
                let (q, f) = it?;
                if matches(row, &f, &q) {
                    names.push(name);
                    break;
                }
            }
        }
        Ok(names)
    })
}

pub fn albums_for(db: &Db, row: &FileRow) -> Result<Vec<Value>> {
    db.with(|c| {
        let mut out = Vec::new();
        let mut albums = c.prepare("SELECT id, name FROM albums ORDER BY name")?;
        for a in albums.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
            let (id, name) = a?;
            let mut items = c.prepare("SELECT quick, full FROM album_items WHERE album=?1")?;
            for it in items.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))? {
                let (q, f) = it?;
                if matches(row, &f, &q) {
                    out.push(json!({"id": id, "name": name}));
                    break;
                }
            }
        }
        Ok(out)
    })
}

pub fn sync(db: &Db) -> Result<()> {
    let files: Vec<FileRow> = db.with(|c| {
        let mut stmt = c.prepare(&format!("SELECT * FROM files WHERE {ITEM}"))?;
        let v = stmt.query_map([], file_from_row)?.filter_map(|r| r.ok()).collect();
        Ok(v)
    })?;
    db.tx(|c| {
        c.execute(&format!("UPDATE files SET fav=0, albums='' WHERE {ITEM}"), [])?;
        Ok(())
    })?;
    for r in files {
        let fav = is_fav(db, &r)?;
        let names = album_names(db, &r)?;
        if fav || !names.is_empty() {
            db.with(|c| {
                c.execute(
                    "UPDATE files SET fav=?1, albums=?2 WHERE id=?3",
                    params![fav as i64, names.join(" "), r.id],
                )?;
                Ok(())
            })?;
        }
    }
    db.bump();
    Ok(())
}

pub fn set_fav(db: &Db, ids: &[i64], on: bool) -> Result<Value> {
    for id in ids {
        let r = row(db, *id)?;
        let key = content_key(&r).unwrap();
        if on {
            db.with(|c| {
                c.execute(
                    "INSERT INTO favorites(hash,quick,full,at) VALUES(?1,?2,?3,?4) ON CONFLICT(hash) DO UPDATE SET quick=excluded.quick, full=excluded.full",
                    params![key, r.quick, r.full, now()],
                )?;
                Ok(())
            })?;
        } else {
            let stored: Option<String> = db.with(|c| {
                let mut stmt = c.prepare("SELECT hash, quick, full FROM favorites")?;
                for row in stmt.query_map([], |x| Ok((x.get::<_, String>(0)?, x.get::<_, String>(1)?, x.get::<_, Option<String>>(2)?)))? {
                    let (h, q, f) = row?;
                    if matches(&r, &f, &q) {
                        return Ok(Some(h));
                    }
                }
                Ok(None)
            })?;
            if let Some(h) = stored {
                db.with(|c| {
                    c.execute("DELETE FROM favorites WHERE hash=?1", [h])?;
                    Ok(())
                })?;
            }
        }
    }
    sync(db)?;
    Ok(json!({"changed": ids.len(), "fav": on}))
}

pub fn toggle_fav(db: &Db, fid: i64) -> Result<Value> {
    let r = row(db, fid)?;
    let on = !is_fav(db, &r)?;
    set_fav(db, &[fid], on)
}

pub fn list_albums(db: &Db) -> Result<Vec<Value>> {
    db.with(|c| {
        let mut stmt = c.prepare("SELECT id, name, created FROM albums ORDER BY name COLLATE NOCASE, id")?;
        let albums: Vec<(i64, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .filter_map(|r| r.ok())
            .collect();
        let mut out = Vec::new();
        for (id, name, created) in albums {
            let n: i64 = c.query_row("SELECT COUNT(*) FROM album_items WHERE album=?1", [id], |r| r.get(0))?;
            out.push(json!({"id": id, "name": name, "count": n, "created": created}));
        }
        Ok(out)
    })
}

pub fn create_album(db: &Db, name: &str) -> Result<Value> {
    let name = name.trim();
    let name = if name.len() > 80 { &name[..80] } else { name };
    if name.is_empty() {
        return Err(Error::msg("Give the album a name."));
    }
    let exists: bool = db.with(|c| {
        Ok(c.query_row("SELECT 1 FROM albums WHERE name=?1 COLLATE NOCASE", [name], |_| Ok(true))
            .optional()?
            .unwrap_or(false))
    })?;
    if exists {
        return Err(Error::msg("An album with that name already exists."));
    }
    let id = db.with(|c| {
        c.execute("INSERT INTO albums(name,created) VALUES(?1,?2)", params![name, now()])?;
        Ok(c.last_insert_rowid())
    })?;
    db.bump();
    Ok(json!({"id": id, "name": name}))
}

pub fn rename_album(db: &Db, aid: i64, name: &str) -> Result<Value> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::msg("Give the album a name."));
    }
    db.with(|c| {
        c.execute("UPDATE albums SET name=?1 WHERE id=?2", params![name, aid])?;
        Ok(())
    })?;
    sync(db)?;
    Ok(json!({"id": aid, "name": name}))
}

pub fn delete_album(db: &Db, aid: i64) -> Result<Value> {
    db.tx(|c| {
        c.execute("DELETE FROM album_items WHERE album=?1", [aid])?;
        c.execute("DELETE FROM albums WHERE id=?1", [aid])?;
        Ok(())
    })?;
    sync(db)?;
    Ok(json!({"deleted": aid}))
}

pub fn add_to_album(db: &Db, aid: i64, ids: &[i64]) -> Result<Value> {
    for id in ids {
        let r = row(db, *id)?;
        let key = content_key(&r).unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO album_items(album,hash,quick,full) VALUES(?1,?2,?3,?4) ON CONFLICT(album,hash) DO UPDATE SET quick=excluded.quick, full=excluded.full",
                params![aid, key, r.quick, r.full],
            )?;
            Ok(())
        })?;
    }
    sync(db)?;
    Ok(json!({"changed": ids.len(), "album": aid}))
}

pub fn remove_from_album(db: &Db, aid: i64, ids: &[i64]) -> Result<Value> {
    let mut n = 0;
    for id in ids {
        if let Ok(r) = row(db, *id) {
            let stored: Option<String> = db.with(|c| {
                let mut stmt = c.prepare("SELECT hash, quick, full FROM album_items WHERE album=?1")?;
                for row in stmt.query_map([aid], |x| Ok((x.get::<_, String>(0)?, x.get::<_, String>(1)?, x.get::<_, Option<String>>(2)?)))? {
                    let (h, q, f) = row?;
                    if matches(&r, &f, &q) {
                        return Ok(Some(h));
                    }
                }
                Ok(None)
            })?;
            if let Some(h) = stored {
                db.with(|c| {
                    c.execute("DELETE FROM album_items WHERE album=?1 AND hash=?2", params![aid, h])?;
                    Ok(())
                })?;
                n += 1;
            }
        }
    }
    sync(db)?;
    Ok(json!({"changed": n, "album": aid}))
}

pub fn favorite_ids(db: &Db) -> Result<Vec<i64>> {
    db.with(|c| {
        let mut stmt = c.prepare(&format!("SELECT id FROM files WHERE {ITEM} AND fav=1"))?;
        let v = stmt.query_map([], |r| r.get(0))?.filter_map(|r| r.ok()).collect();
        Ok(v)
    })
}

pub fn album_ids(db: &Db, aid: i64) -> Result<Vec<i64>> {
    let name: String = db.with(|c| {
        c.query_row("SELECT name FROM albums WHERE id=?1", [aid], |r| r.get(0))
            .optional()?
            .ok_or_else(|| Error::msg("That album is gone."))
    })?;
    db.with(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT id FROM files WHERE {ITEM} AND instr(lower(ifnull(albums,'')), lower(?1))>0"
        ))?;
        let v = stmt.query_map([&name], |r| r.get(0))?.filter_map(|r| r.ok()).collect();
        Ok(v)
    })
}
