//! Favorites and albums, keyed by content hash so rescans and moves keep them.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashSet;

use crate::db::{now, Db};
use crate::error::{Error, Result};
use crate::library::{file_from_row, FileRow, ITEM, ONE};

pub fn content_key(row: &FileRow) -> Option<String> {
    if let Some(full) = &row.full {
        return Some(format!("f:{full}"));
    }
    row.quick.as_ref().map(|q| format!("q:{q}"))
}

/// Which saved picture a file is. Full fingerprints decide when both sides have one.
#[derive(Default)]
struct Keys {
    full: HashSet<String>,
    quick: HashSet<String>,
    quick_only: HashSet<String>,
}

impl Keys {
    fn add(&mut self, quick: String, full: Option<String>) {
        match full {
            Some(f) => {
                self.full.insert(f);
            }
            None => {
                self.quick_only.insert(quick.clone());
            }
        }
        self.quick.insert(quick);
    }

    fn has(&self, quick: Option<&str>, full: Option<&str>) -> bool {
        match (full, quick) {
            (Some(f), q) => self.full.contains(f) || q.is_some_and(|q| self.quick_only.contains(q)),
            (None, Some(q)) => self.quick.contains(q),
            _ => false,
        }
    }
}

fn keys(c: &Connection, sql: &str) -> Result<Keys> {
    let mut out = Keys::default();
    let mut stmt = c.prepare(sql)?;
    for r in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))? {
        let (q, f) = r?;
        out.add(q, f);
    }
    Ok(out)
}

fn album_keys(c: &Connection) -> Result<Vec<(i64, String, Keys)>> {
    let mut stmt = c.prepare("SELECT id, name FROM albums ORDER BY name COLLATE NOCASE, id")?;
    let albums: Vec<(i64, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    albums
        .into_iter()
        .map(|(id, name)| Ok((id, name, keys(c, &format!("SELECT quick, full FROM album_items WHERE album={id}"))?)))
        .collect()
}

/// The same rule as `Keys::has`, as a condition on `files`. Written as lookups by fingerprint
/// so it stays quick on a large library.
pub fn in_album(id: i64) -> String {
    format!(
        "id IN (SELECT f.id FROM album_items x JOIN files f ON f.full=x.full WHERE x.album={id} \
         UNION SELECT f.id FROM album_items x JOIN files f ON f.quick=x.quick WHERE x.album={id} AND (x.full IS NULL OR f.full IS NULL))"
    )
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
    db.with(|c| Ok(keys(c, "SELECT quick, full FROM favorites")?.has(row.quick.as_deref(), row.full.as_deref())))
}

pub fn albums_for(db: &Db, row: &FileRow) -> Result<Vec<Value>> {
    db.with(|c| {
        Ok(album_keys(c)?
            .into_iter()
            .filter(|(_, _, k)| k.has(row.quick.as_deref(), row.full.as_deref()))
            .map(|(id, name, _)| json!({"id": id, "name": name}))
            .collect())
    })
}

/// Copy favorites and album names onto the files, where search and grids read them.
pub fn sync(db: &Db) -> Result<()> {
    db.tx(|c| {
        let favs = keys(c, "SELECT quick, full FROM favorites")?;
        let albums = album_keys(c)?;
        let mut changed = Vec::new();
        let mut stmt = c.prepare(&format!("SELECT id, quick, full, fav, albums FROM files WHERE {ITEM}"))?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (quick, full): (Option<String>, Option<String>) = (r.get(1)?, r.get(2)?);
            let (q, f) = (quick.as_deref(), full.as_deref());
            let fav = i64::from(favs.has(q, f));
            let names = albums.iter().filter(|a| a.2.has(q, f)).map(|a| a.1.as_str()).collect::<Vec<_>>().join(" ");
            if r.get::<_, Option<i64>>(3)?.unwrap_or(0) != fav || r.get::<_, Option<String>>(4)?.unwrap_or_default() != names {
                changed.push((r.get::<_, i64>(0)?, fav, names));
            }
        }
        let mut set = c.prepare("UPDATE files SET fav=?1, albums=?2 WHERE id=?3")?;
        for (id, fav, names) in changed {
            set.execute(params![fav, names, id])?;
        }
        Ok(())
    })?;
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
            forget(db, "favorites", "1", &r)?;
        }
    }
    sync(db)?;
    Ok(json!({"changed": ids.len(), "fav": on}))
}

/// Drop every saved entry that means this picture.
fn forget(db: &Db, table: &str, scope: &str, r: &FileRow) -> Result<usize> {
    db.with(|c| {
        Ok(c.execute(
            &format!("DELETE FROM {table} WHERE {scope} AND (full=?1 OR ((full IS NULL OR ?1 IS NULL) AND quick=?2))"),
            params![r.full, r.quick],
        )?)
    })
}

pub fn toggle_fav(db: &Db, fid: i64) -> Result<Value> {
    let r = row(db, fid)?;
    let on = !is_fav(db, &r)?;
    set_fav(db, &[fid], on)
}

pub fn list_albums(db: &Db) -> Result<Vec<Value>> {
    db.with(|c| {
        let mut stmt = c.prepare("SELECT id, name, created FROM albums ORDER BY name COLLATE NOCASE, id")?;
        let albums: Vec<(i64, String, String)> =
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        let mut out = Vec::new();
        for (id, name, created) in albums {
            let mut stmt = c.prepare(&format!("SELECT id FROM files WHERE {ONE} AND {} ORDER BY taken DESC, id DESC", in_album(id)))?;
            let ids: Vec<i64> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            out.push(json!({"id": id, "name": name, "count": ids.len(), "covers": ids.iter().take(4).collect::<Vec<_>>(), "created": created}));
        }
        Ok(out)
    })
}

fn free_name(db: &Db, name: &str, renaming: Option<i64>) -> Result<String> {
    let name: String = name.trim().chars().take(80).collect();
    if name.is_empty() {
        return Err(Error::msg("Give the album a name."));
    }
    let taken: Option<i64> = db.with(|c| {
        Ok(c.query_row("SELECT id FROM albums WHERE name=?1 COLLATE NOCASE AND id IS NOT ?2", params![name, renaming], |r| r.get(0))
            .optional()?)
    })?;
    match taken {
        Some(_) => Err(Error::msg("An album with that name already exists.")),
        None => Ok(name),
    }
}

pub fn create_album(db: &Db, name: &str) -> Result<Value> {
    let name = free_name(db, name, None)?;
    let id = db.with(|c| {
        c.execute("INSERT INTO albums(name,created) VALUES(?1,?2)", params![name, now()])?;
        Ok(c.last_insert_rowid())
    })?;
    db.bump();
    Ok(json!({"id": id, "name": name}))
}

pub fn rename_album(db: &Db, aid: i64, name: &str) -> Result<Value> {
    let name = free_name(db, name, Some(aid))?;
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
            n += forget(db, "album_items", &format!("album={aid}"), &r)?;
        }
    }
    sync(db)?;
    Ok(json!({"changed": n, "album": aid}))
}
