//! The only code that changes files on a drive. Same safety rules as Python.

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::db::{now, Db};
use crate::drives::{self, TRASH};
use crate::error::{Error, Result};
use crate::hash::full_hash;
use crate::library::{self, file_from_row, public, FileRow, ITEM};

#[derive(Debug)]
pub struct Hold(pub String);

pub fn rename_new(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        let a = CString::new(src.to_string_lossy().as_bytes()).unwrap();
        let b = CString::new(dst.to_string_lossy().as_bytes()).unwrap();
        let rc = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), 4) }; // RENAME_EXCL
        if rc == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() != Some(libc::ENOTSUP) && e.raw_os_error() != Some(libc::EINVAL) {
            return Err(e);
        }
    }
    if dst.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "File exists"));
    }
    fs::rename(src, dst)
}

pub fn within(root: &Path, rel: &str) -> Result<PathBuf> {
    let path = root.join(rel);
    let real_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let parent = path.parent().unwrap_or(root);
    let real_parent = parent.canonicalize().unwrap_or_else(|_| parent.to_path_buf());
    let prefix = format!("{}/", real_root.to_string_lossy().trim_end_matches('/'));
    if real_parent != real_root && !real_parent.to_string_lossy().starts_with(&prefix) {
        return Err(Error::msg("The folder now points somewhere else"));
    }
    Ok(path)
}

struct Source {
    id: i64,
    name: String,
    volume: String,
    rel: String,
}

fn sources(db: &Db) -> Result<HashMap<i64, Source>> {
    db.with(|c| {
        let mut stmt = c.prepare("SELECT id, name, volume, rel FROM sources")?;
        let mut m = HashMap::new();
        for r in stmt.query_map([], |r| {
            Ok(Source { id: r.get(0)?, name: r.get(1)?, volume: r.get(2)?, rel: r.get(3)? })
        })? {
            let s = r?;
            m.insert(s.id, s);
        }
        Ok(m)
    })
}

fn src_root(s: &Source) -> Option<PathBuf> {
    drives::root(&s.volume, &s.rel, false)
}

pub fn review(db: &Db) -> Result<Vec<Value>> {
    db.with(|c| {
        let mut stmt = c.prepare(&format!("SELECT * FROM files WHERE {ITEM} AND decision='delete'"))?;
        let marked: Vec<FileRow> = stmt.query_map([], file_from_row)?.filter_map(|r| r.ok()).collect();
        let ids: HashSet<i64> = marked.iter().map(|m| m.id).collect();
        let srcs = {
            let mut stmt = c.prepare("SELECT id, name, volume, rel FROM sources")?;
            let mut m = HashMap::new();
            for r in stmt.query_map([], |r| Ok(Source { id: r.get(0)?, name: r.get(1)?, volume: r.get(2)?, rel: r.get(3)? }))? {
                let s = r?;
                m.insert(s.id, s);
            }
            m
        };
        let mut out = Vec::new();
        for m in marked {
            let mut files = vec![m.clone()];
            let mut kids = c.prepare("SELECT * FROM files WHERE state='ok' AND parent=?1")?;
            for r in kids.query_map([m.id], file_from_row)? {
                files.push(r?);
            }
            let mut others: Vec<Vec<FileRow>> = Vec::new();
            for f in &files {
                let mut o = Vec::new();
                if let Some(full) = &f.full {
                    let mut cs = c.prepare("SELECT * FROM files WHERE state='ok' AND full=?1")?;
                    for r in cs.query_map([full], file_from_row)? {
                        let r = r?;
                        let owner = r.parent.unwrap_or(r.id);
                        if !ids.contains(&owner) {
                            o.push(r);
                        }
                    }
                }
                others.push(o);
            }
            let last = others.iter().any(|o| o.is_empty());
            let mut need = HashSet::new();
            if srcs.get(&m.source).and_then(src_root).is_none() {
                need.insert(m.source);
            }
            if !last {
                for o in &others {
                    if !o.iter().any(|c| srcs.get(&c.source).and_then(src_root).is_some()) {
                        if let Some(first) = o.first() {
                            need.insert(first.source);
                        }
                    }
                }
            }
            let class = if !need.is_empty() {
                "waiting"
            } else if !last {
                "copy"
            } else if m.shot != 0 {
                "last_shot"
            } else {
                "last"
            };
            out.push(json!({
                "item": public(&m),
                "class": class,
                "last": last,
                "need": need.iter().copied().collect::<Vec<_>>(),
            }));
        }
        Ok(out)
    })
}

pub fn summary(db: &Db) -> Result<Value> {
    let rows = review(db)?;
    let mut out = json!({
        "copy": {"count": 0, "bytes": 0, "items": [], "ids": []},
        "last": {"count": 0, "bytes": 0, "items": [], "ids": []},
        "last_shot": {"count": 0, "bytes": 0, "items": [], "ids": []},
        "waiting": {"count": 0, "bytes": 0, "items": [], "ids": []},
        "need": []
    });
    let mut need = HashSet::new();
    for r in &rows {
        let class = r["class"].as_str().unwrap();
        let size = r["item"]["size"].as_i64().unwrap_or(0);
        out[class]["count"] = json!(out[class]["count"].as_i64().unwrap() + 1);
        out[class]["bytes"] = json!(out[class]["bytes"].as_i64().unwrap() + size);
        if let Some(arr) = out[class]["ids"].as_array_mut() {
            arr.push(r["item"]["id"].clone());
        }
        if let Some(arr) = out[class]["items"].as_array_mut() {
            if arr.len() < 300 {
                arr.push(r["item"].clone());
            }
        }
        if let Some(ns) = r["need"].as_array() {
            for n in ns {
                if let Some(i) = n.as_i64() {
                    need.insert(i);
                }
            }
        }
    }
    out["need"] = json!(need.into_iter().collect::<Vec<_>>());
    Ok(out)
}

pub fn recover(db: &Db) -> Result<()> {
    let rows: Vec<(i64, i64, i64, String, String, String)> = db.with(|c| {
        let mut stmt = c.prepare("SELECT id, file, source, rel, trash_rel, status FROM trash WHERE status IN ('moving','restoring','emptying')")?;
        let v = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
            .filter_map(|r| r.ok())
            .collect();
        Ok(v)
    })?;
    let srcs = sources(db)?;
    for (id, file, source, rel, trash_rel, status) in rows {
        let Some(src) = srcs.get(&source) else { continue };
        let Some(root) = drives::root(&src.volume, &src.rel, true) else { continue };
        let here = root.join(&rel).exists();
        let there = root.join(&trash_rel).exists();
        db.tx(|c| {
            if there {
                c.execute("UPDATE trash SET status='moved' WHERE id=?1", [id])?;
                c.execute("UPDATE files SET state='trashed' WHERE id=?1", [file])?;
            } else if status == "emptying" {
                c.execute("UPDATE trash SET status='emptied' WHERE id=?1", [id])?;
            } else if here {
                c.execute("UPDATE trash SET status='restored' WHERE id=?1", [id])?;
                c.execute("UPDATE files SET state='ok' WHERE id=?1", [file])?;
            }
            Ok(())
        })?;
    }
    library::regroup(db)?;
    library::regroup_similar(db)?;
    crate::albums::sync(db)?;
    crate::events::recompute(db, false)?;
    Ok(())
}

pub fn move_marked(db: &Db, expected: i64, allow_last: bool, allow_shots: bool) -> Result<Value> {
    let rows = review(db)?;
    let ready: Vec<_> = rows
        .iter()
        .filter(|r| {
            let class = r["class"].as_str().unwrap();
            class == "copy" || (class == "last" && allow_last) || (class == "last_shot" && allow_shots)
        })
        .cloned()
        .collect();
    if ready.len() as i64 != expected {
        return Err(Error::msg("The list changed since you looked. Check the new total and try again."));
    }
    if ready.is_empty() {
        return Err(Error::msg("Nothing is ready to move."));
    }
    let approved: HashSet<i64> = ready
        .iter()
        .filter(|r| r["last"].as_bool() == Some(true))
        .filter_map(|r| r["item"]["id"].as_i64())
        .collect();
    let batch: HashSet<i64> = ready.iter().filter_map(|r| r["item"]["id"].as_i64()).collect();
    let srcs = sources(db)?;
    let mut held = Vec::new();
    let mut moved = 0i64;
    let mut bytes = 0i64;
    let mut checked: HashMap<i64, String> = HashMap::new();
    for r in &ready {
        let id = r["item"]["id"].as_i64().unwrap();
        match move_item(db, id, &srcs, &batch, &approved, &mut checked) {
            Ok(sz) => {
                moved += 1;
                bytes += sz;
            }
            Err(e) => held.push(json!({"path": r["item"]["name"], "why": e.to_string()})),
        }
    }
    library::regroup(db)?;
    library::regroup_similar(db)?;
    crate::albums::sync(db)?;
    crate::events::recompute(db, false)?;
    Ok(json!({"moved": moved, "bytes": bytes, "held": held, "held_count": held.len(), "finished": true}))
}

fn verify(f: &FileRow, root: &Path, checked: &mut HashMap<i64, String>) -> Result<(PathBuf, String, u64, u64)> {
    let path = within(root, &f.rel)?;
    let st = fs::symlink_metadata(&path)?;
    if !st.is_file() {
        return Err(Error::msg("It changed since the last scan. Scan the drive again"));
    }
    let mtime = st.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as i64).unwrap_or(0);
    if st.len() as i64 != f.size || mtime != f.mtime {
        return Err(Error::msg("It changed since the last scan. Scan the drive again"));
    }
    if !checked.contains_key(&f.id) {
        checked.insert(f.id, full_hash(&path)?);
    }
    #[cfg(unix)]
    let (dev, ino) = {
        use std::os::unix::fs::MetadataExt;
        (st.dev(), st.ino())
    };
    #[cfg(not(unix))]
    let (dev, ino) = (0u64, 0u64);
    Ok((path, checked[&f.id].clone(), dev, ino))
}

fn move_item(
    db: &Db,
    item_id: i64,
    srcs: &HashMap<i64, Source>,
    batch: &HashSet<i64>,
    approved: &HashSet<i64>,
    checked: &mut HashMap<i64, String>,
) -> Result<i64> {
    let item = db.with(|c| {
        c.query_row(&format!("SELECT * FROM files WHERE id=?1 AND {ITEM}"), [item_id], file_from_row)
            .optional()
            .map_err(Into::into)
    })?;
    let Some(item) = item else { return Err(Error::msg("It is no longer marked")) };
    if item.decision.as_deref() != Some("delete") {
        return Err(Error::msg("It is no longer marked"));
    }
    if item.protected != 0 {
        return Err(Error::msg("It is in a protected folder"));
    }
    let mut files = vec![item.clone()];
    db.with(|c| {
        let mut stmt = c.prepare("SELECT * FROM files WHERE parent=?1 AND state='ok'")?;
        for r in stmt.query_map([item_id], file_from_row)? {
            files.push(r?);
        }
        Ok(())
    })?;
    let src = srcs.get(&item.source).ok_or_else(|| Error::msg("The drive isn't plugged in"))?;
    let root = src_root(src).ok_or_else(|| Error::msg("The drive isn't plugged in"))?;
    let mut plan = Vec::new();
    for f in &files {
        if approved.contains(&item_id) {
            let path = within(&root, &f.rel)?;
            let st = fs::symlink_metadata(&path)?;
            let mtime = st.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as i64).unwrap_or(0);
            if !st.is_file() || st.len() as i64 != f.size || mtime != f.mtime {
                return Err(Error::msg("It changed since the last scan. Scan the drive again"));
            }
            plan.push((f.clone(), path, "last"));
            continue;
        }
        let (path, digest, dev, ino) = verify(f, &root, checked)?;
        if Some(&digest) != f.full.as_ref() {
            return Err(Error::msg("It changed since the last scan. Scan the drive again"));
        }
        let mut why = "The kept copy couldn't be checked".to_string();
        let mut found = false;
        let copies: Vec<FileRow> = db.with(|c| {
            let mut stmt = c.prepare("SELECT * FROM files WHERE state='ok' AND full=?1 AND id!=?2")?;
            let v = stmt.query_map(params![f.full, f.id], file_from_row)?.filter_map(|r| r.ok()).collect();
            Ok(v)
        })?;
        for cpy in copies {
            let owner = cpy.parent.unwrap_or(cpy.id);
            if batch.contains(&owner) || owner == item_id {
                continue;
            }
            let marked: bool = db.with(|c| {
                Ok(c.query_row("SELECT 1 FROM files WHERE id=?1 AND decision='delete'", [owner], |_| Ok(true))
                    .optional()?
                    .unwrap_or(false))
            })?;
            if marked {
                continue;
            }
            let Some(csrc) = srcs.get(&cpy.source) else { continue };
            let Some(croot) = src_root(csrc) else {
                why = "The kept copy's drive isn't plugged in".into();
                continue;
            };
            match verify(&cpy, &croot, checked) {
                Ok((_, cdigest, cdev, cino)) if cdigest == digest && (cdev, cino) != (dev, ino) => {
                    found = true;
                    break;
                }
                _ => continue,
            }
        }
        if !found {
            return Err(Error::msg(why));
        }
        plan.push((f.clone(), path, "copy"));
    }
    rename_all(db, &plan, &item, &root, &src.name)?;
    Ok(item.item_size)
}

fn free_name(root: &Path, rel: &str) -> Result<String> {
    let path = Path::new(rel);
    let stem = path.with_extension("").to_string_lossy().into_owned();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut n = 1;
    loop {
        let t = if n > 1 {
            format!("{TRASH}/{stem} ({n}){ext}")
        } else {
            format!("{TRASH}/{stem}{ext}")
        };
        if let Some(parent) = root.join(&t).parent() {
            fs::create_dir_all(parent)?;
        }
        if !root.join(&t).exists() {
            return Ok(t);
        }
        n += 1;
    }
}

fn rename_all(db: &Db, plan: &[(FileRow, PathBuf, &str)], item: &FileRow, root: &Path, drive: &str) -> Result<()> {
    let mut done: Vec<(i64, FileRow, PathBuf, PathBuf)> = Vec::new();
    for (f, path, reason) in plan {
        let trash_rel = free_name(root, &f.rel)?;
        let dst = within(root, &trash_rel)?;
        let tid = db.with(|c| {
            c.execute(
                "INSERT INTO trash(file,item,source,rel,trash_rel,size,full,reason,status,at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'moving',?9)",
                params![f.id, item.id, f.source, f.rel, trash_rel, f.size, f.full, reason, now()],
            )?;
            Ok(c.last_insert_rowid())
        })?;
        if let Err(e) = rename_new(path, &dst) {
            db.with(|c| {
                c.execute("DELETE FROM trash WHERE id=?1", [tid])?;
                Ok(())
            })?;
            for (tid, f, path, dst) in done.iter().rev() {
                let _ = rename_new(dst, path);
                db.tx(|c| {
                    c.execute("UPDATE trash SET status='restored' WHERE id=?1", [tid])?;
                    c.execute("UPDATE files SET state='ok' WHERE id=?1", [f.id])?;
                    c.execute(
                        "INSERT INTO log(at,action,drive,path,size,detail) VALUES(?1,'Put back',?2,?3,?4,'Part of the item couldn''t be moved')",
                        params![now(), drive, f.rel, f.size],
                    )?;
                    Ok(())
                })?;
            }
            return Err(e.into());
        }
        done.push((*tid, f.clone(), path.clone(), dst));
        db.tx(|c| {
            c.execute("UPDATE trash SET status='moved' WHERE id=?1", [*tid])?;
            c.execute("UPDATE files SET state='trashed' WHERE id=?1", [f.id])?;
            let detail = if *reason == "copy" { "Another copy was checked" } else { "No other copy, approved" };
            c.execute(
                "INSERT INTO log(at,action,drive,path,size,detail) VALUES(?1,'Moved to To Delete',?2,?3,?4,?5)",
                params![now(), drive, f.rel, f.size, detail],
            )?;
            Ok(())
        })?;
    }
    Ok(())
}

pub fn trash_list(db: &Db) -> Result<Value> {
    let srcs = sources(db)?;
    let rows: Vec<(i64, i64, i64, i64, String, i64, Option<String>, String)> = db.with(|c| {
        let mut stmt = c.prepare("SELECT id, file, item, source, rel, size, full, at FROM trash WHERE status='moved' ORDER BY id DESC")?;
        let v = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))?
            .filter_map(|r| r.ok())
            .collect();
        Ok(v)
    })?;
    let roots: HashMap<i64, Option<PathBuf>> = srcs.iter().map(|(i, s)| (*i, src_root(s))).collect();
    let safe = still_copied(db, &rows, &roots)?;
    let mut out = json!({"count": 0, "bytes": 0, "last": 0, "waiting": 0, "ready": 0, "ready_bytes": 0, "items": []});
    for t in &rows {
        out["count"] = json!(out["count"].as_i64().unwrap() + 1);
        out["bytes"] = json!(out["bytes"].as_i64().unwrap() + t.5);
        if roots.get(&t.3).and_then(|r| r.as_ref()).is_none() {
            out["waiting"] = json!(out["waiting"].as_i64().unwrap() + 1);
        } else {
            out["ready"] = json!(out["ready"].as_i64().unwrap() + 1);
            out["ready_bytes"] = json!(out["ready_bytes"].as_i64().unwrap() + t.5);
            if !safe.contains(&t.0) {
                out["last"] = json!(out["last"].as_i64().unwrap() + 1);
            }
        }
        if out["items"].as_array().unwrap().len() < 300 {
            out["items"].as_array_mut().unwrap().push(json!({
                "id": t.0, "file": t.1, "item": t.2, "source": t.3, "rel": t.4, "size": t.5,
                "last": !safe.contains(&t.0), "at": t.7
            }));
        }
    }
    Ok(out)
}

fn still_copied(
    db: &Db,
    rows: &[(i64, i64, i64, i64, String, i64, Option<String>, String)],
    roots: &HashMap<i64, Option<PathBuf>>,
) -> Result<HashSet<i64>> {
    let mut safe = HashSet::new();
    let mut seen: HashMap<String, bool> = HashMap::new();
    for t in rows {
        let Some(full) = &t.6 else { continue };
        if !seen.contains_key(full) {
            let mut ok = false;
            let copies: Vec<(i64, String, i64, i64)> = db.with(|c| {
                let mut stmt = c.prepare("SELECT source, rel, size, mtime FROM files WHERE state='ok' AND full=?1")?;
                let v = stmt
                    .query_map([full], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                    .filter_map(|r| r.ok())
                    .collect();
                Ok(v)
            })?;
            for (source, rel, size, mtime) in copies {
                let Some(Some(root)) = roots.get(&source) else { continue };
                if let Ok(st) = fs::symlink_metadata(root.join(&rel)) {
                    let mt = st.modified().ok().and_then(|tm| tm.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as i64).unwrap_or(0);
                    if st.is_file() && st.len() as i64 == size && mt == mtime {
                        ok = true;
                        break;
                    }
                }
            }
            seen.insert(full.clone(), ok);
        }
        if seen[full] {
            safe.insert(t.0);
        }
    }
    Ok(safe)
}

pub fn restore(db: &Db, ids: Option<&[i64]>) -> Result<Value> {
    let mut rows: Vec<(i64, i64, i64, String, String, i64)> = db.with(|c| {
        let mut stmt = c.prepare("SELECT id, file, source, rel, trash_rel, size FROM trash WHERE status='moved' ORDER BY id")?;
        let v = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
            .filter_map(|r| r.ok())
            .collect();
        Ok(v)
    })?;
    if let Some(ids) = ids {
        let set: HashSet<i64> = ids.iter().copied().collect();
        let items: HashSet<i64> = db.with(|c| {
            let mut s = HashSet::new();
            for id in &set {
                if let Some(item) = c.query_row("SELECT item FROM trash WHERE id=?1", [id], |r| r.get::<_, i64>(0)).optional()? {
                    s.insert(item);
                }
            }
            Ok(s)
        })?;
        rows.retain(|t| items.contains(&t.0) || set.contains(&t.0));
        // restore whole items
        let item_ids: HashSet<i64> = {
            let mut s = HashSet::new();
            db.with(|c| {
                for t in &rows {
                    if set.contains(&t.0) {
                        s.insert(c.query_row("SELECT item FROM trash WHERE id=?1", [t.0], |r| r.get::<_, i64>(0))?);
                    }
                }
                Ok(())
            })?;
            s
        };
        rows = db.with(|c| {
            let mut stmt = c.prepare("SELECT id, file, source, rel, trash_rel, size FROM trash WHERE status='moved' ORDER BY id")?;
            let all: Vec<(i64, i64, i64, String, String, i64)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
                .filter_map(|r| r.ok())
                .collect();
            Ok(all.into_iter().filter(|t| {
                c.query_row("SELECT item FROM trash WHERE id=?1", [t.0], |r| r.get::<_, i64>(0))
                    .map(|item| item_ids.contains(&item))
                    .unwrap_or(false)
            }).collect())
        })?;
    }
    if rows.is_empty() {
        return Err(Error::msg("Nothing to restore."));
    }
    let srcs = sources(db)?;
    let mut held = Vec::new();
    let mut n = 0;
    for t in rows {
        let src = &srcs[&t.2];
        let Some(root) = src_root(src) else {
            held.push(json!({"path": t.3, "why": "The drive isn't plugged in"}));
            continue;
        };
        let result = (|| -> Result<()> {
            let src_path = within(&root, &t.4)?;
            if let Some(parent) = root.join(&t.3).parent() {
                fs::create_dir_all(parent)?;
            }
            let dst = within(&root, &t.3)?;
            db.with(|c| {
                c.execute("UPDATE trash SET status='restoring' WHERE id=?1", [t.0])?;
                Ok(())
            })?;
            if let Err(e) = rename_new(&src_path, &dst) {
                db.with(|c| {
                    c.execute("UPDATE trash SET status='moved' WHERE id=?1", [t.0])?;
                    Ok(())
                })?;
                return Err(e.into());
            }
            db.tx(|c| {
                c.execute("UPDATE trash SET status='restored' WHERE id=?1", [t.0])?;
                c.execute(
                    "UPDATE files SET state='ok', decision=CASE WHEN parent IS NULL THEN 'keep' END WHERE id=?1",
                    [t.1],
                )?;
                c.execute(
                    "INSERT INTO log(at,action,drive,path,size,detail) VALUES(?1,'Restored',?2,?3,?4,'')",
                    params![now(), src.name, t.3, t.5],
                )?;
                Ok(())
            })?;
            tidy(&root, &t.4);
            Ok(())
        })();
        match result {
            Ok(()) => n += 1,
            Err(e) => held.push(json!({"path": format!("{} / {}", src.name, t.3), "why": e.to_string()})),
        }
    }
    library::regroup(db)?;
    library::regroup_similar(db)?;
    crate::albums::sync(db)?;
    crate::events::recompute(db, false)?;
    Ok(json!({"restored": n, "held": held, "finished": true}))
}

pub fn empty(db: &Db, expected: i64, allow_last: bool) -> Result<Value> {
    let srcs = sources(db)?;
    let roots: HashMap<i64, Option<PathBuf>> = srcs.iter().map(|(i, s)| (*i, drives::root(&s.volume, &s.rel, true))).collect();
    let rows: Vec<(i64, i64, i64, i64, String, i64, Option<String>, String)> = db.with(|c| {
        let mut stmt = c.prepare("SELECT id, file, item, source, rel, size, full, trash_rel FROM trash WHERE status='moved' ORDER BY id")?;
        let v = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))?
            .filter_map(|r| r.ok())
            .collect();
        Ok(v)
    })?;
    let rows: Vec<_> = rows.into_iter().filter(|t| roots.get(&t.3).and_then(|r| r.as_ref()).is_some()).collect();
    let safe = still_copied(db, &rows.iter().map(|t| (t.0, t.1, t.2, t.3, t.4.clone(), t.5, t.6.clone(), String::new())).collect::<Vec<_>>(), &roots)?;
    let rows: Vec<_> = rows.into_iter().filter(|t| allow_last || safe.contains(&t.0)).collect();
    if rows.len() as i64 != expected {
        return Err(Error::msg("To Delete changed since you looked. Check the new total and try again."));
    }
    if rows.is_empty() {
        return Err(Error::msg("Nothing to delete."));
    }
    let mut held = Vec::new();
    let mut n = 0;
    for t in rows {
        let src = &srcs[&t.3];
        let Some(root) = src_root(src) else {
            held.push(json!({"why": "The drive isn't plugged in"}));
            continue;
        };
        let result = (|| -> Result<()> {
            if !drives::inside(&t.7, TRASH) || t.7.split('/').any(|p| p == "..") {
                return Err(Error::msg("It isn't in the To Delete folder"));
            }
            let path = within(&root, &t.7)?;
            let st = fs::symlink_metadata(&path)?;
            if !st.is_file() || st.len() as i64 != t.5 {
                return Err(Error::msg("The file in To Delete isn't the one that was moved there"));
            }
            if !allow_last {
                let one = vec![(t.0, t.1, t.2, t.3, t.4.clone(), t.5, t.6.clone(), String::new())];
                if still_copied(db, &one, &roots)?.is_empty() {
                    return Err(Error::msg("Its other copy is gone"));
                }
            }
            db.with(|c| {
                c.execute("UPDATE trash SET status='emptying' WHERE id=?1", [t.0])?;
                Ok(())
            })?;
            if let Err(e) = fs::remove_file(&path) {
                db.with(|c| {
                    c.execute("UPDATE trash SET status='moved' WHERE id=?1", [t.0])?;
                    Ok(())
                })?;
                return Err(e.into());
            }
            db.tx(|c| {
                c.execute("UPDATE trash SET status='emptied' WHERE id=?1", [t.0])?;
                c.execute("DELETE FROM files WHERE id=?1 AND state='trashed'", [t.1])?;
                c.execute(
                    "INSERT INTO log(at,action,drive,path,size,detail) VALUES(?1,'Deleted for good',?2,?3,?4,'')",
                    params![now(), src.name, t.4, t.5],
                )?;
                Ok(())
            })?;
            tidy(&root, &t.7);
            Ok(())
        })();
        match result {
            Ok(()) => n += 1,
            Err(e) => held.push(json!({"path": t.4, "why": e.to_string()})),
        }
    }
    library::regroup(db)?;
    library::regroup_similar(db)?;
    crate::albums::sync(db)?;
    crate::events::recompute(db, false)?;
    Ok(json!({"deleted": n, "held": held, "finished": true}))
}

fn tidy(root: &Path, trash_rel: &str) {
    let mut d = Path::new(trash_rel).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    while !d.is_empty() && drives::inside(&d, TRASH) {
        if fs::remove_dir(root.join(&d)).is_err() {
            break;
        }
        d = Path::new(&d).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    }
}
