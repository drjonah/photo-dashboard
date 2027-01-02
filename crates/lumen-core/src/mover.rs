//! The only code that changes files on a drive.
//!
//! - Marked files move to a To Delete folder on their own drive. Nothing is deleted directly.
//! - A copy only moves after it and the copy being kept were both read in full and match.
//! - A photo with no other copy only moves, and is only deleted, when that was approved separately.
//! - Before a copy is deleted for good, the surviving copy is read in full once more.
//! - Nothing is ever overwritten.
//! - Each move is written down first, so a crash can't lose track of a file.

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::db::{now, Db};
use crate::drives::{self, TRASH};
use crate::error::{Error, Result};
use crate::hash::full_hash_tick;
use crate::library::{self, file_from_row, FileRow, ITEM};
use crate::scanner::mtime_ns;

const CHANGED: &str = "It changed since the last scan. Scan the drive again";
const AWAY: &str = "The drive isn't plugged in";

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Progress {
    pub label: String,
    pub done: i64,
    pub total: i64,
    pub bytes: i64,
    pub read: u64,
}

/// A running move, restore or deletion: how far it is, and a way to stop after the current file.
#[derive(Default)]
pub struct Work {
    pub stop: AtomicBool,
    pub progress: parking_lot::Mutex<Progress>,
}

impl Work {
    pub(crate) fn start(&self, label: &str, total: usize) {
        *self.progress.lock() = Progress { label: label.into(), total: total as i64, ..Default::default() };
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub(crate) fn step(&self, bytes: i64) {
        let mut p = self.progress.lock();
        p.done += 1;
        p.bytes += bytes;
    }

    fn hash(&self, path: &Path) -> Result<String> {
        full_hash_tick(path, |n| {
            self.progress.lock().read += n as u64;
            if self.stopped() {
                return Err(Error::msg("Stopped before it was checked"));
            }
            Ok(())
        })
        .map_err(plain)
    }
}

/// Say what went wrong in words a person can act on.
fn plain(e: Error) -> Error {
    let Error::Io(io) = &e else { return e };
    Error::msg(match io.kind() {
        ErrorKind::AlreadyExists => "Another file with that name is there now",
        ErrorKind::NotFound => "The file isn't there any more. Scan the drive again",
        ErrorKind::PermissionDenied => "The system didn't allow it. The file or folder may be locked",
        ErrorKind::ReadOnlyFilesystem => "This drive can only be read, not changed",
        ErrorKind::StorageFull => "The drive is full",
        _ => return e,
    })
}

/// Rename that refuses to replace an existing file.
pub fn rename_new(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let a = std::ffi::CString::new(src.as_os_str().as_bytes())?;
        let b = std::ffi::CString::new(dst.as_os_str().as_bytes())?;
        if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_EXCL) } == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        // Some drive formats can't do this in one step. Look first, then rename.
        if !matches!(e.raw_os_error(), Some(libc::ENOTSUP) | Some(libc::EINVAL)) {
            return Err(e);
        }
    }
    if occupied(dst) {
        return Err(ErrorKind::AlreadyExists.into());
    }
    fs::rename(src, dst)
}

/// Whether anything is there, including a link that leads nowhere. Unsure counts as yes.
fn occupied(path: &Path) -> bool {
    !matches!(fs::symlink_metadata(path), Err(e) if e.kind() == ErrorKind::NotFound)
}

/// Join and make sure no link leads outside the drive folder.
pub fn within(root: &Path, rel: &str) -> Result<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') || rel.split('/').any(|p| p == "..") {
        return Err(Error::msg("That isn't a file on this drive"));
    }
    let path = root.join(rel);
    let real_root = root.canonicalize().map_err(|e| plain(e.into()))?;
    let parent = path.parent().unwrap_or(root).canonicalize().map_err(|e| plain(e.into()))?;
    if !parent.starts_with(&real_root) {
        return Err(Error::msg("The folder now points somewhere else"));
    }
    Ok(path)
}

struct Source {
    name: String,
    volume: String,
    rel: String,
}

type Sources = HashMap<i64, Source>;

fn sources(db: &Db) -> Result<Sources> {
    db.with(|c| {
        let mut stmt = c.prepare("SELECT id, name, volume, rel FROM sources")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, Source { name: r.get(1)?, volume: r.get(2)?, rel: r.get(3)? })))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

fn root_of(srcs: &Sources, id: i64) -> Option<PathBuf> {
    let s = srcs.get(&id)?;
    drives::root(&s.volume, &s.rel, false)
}

fn name_of(srcs: &Sources, id: i64) -> &str {
    srcs.get(&id).map(|s| s.name.as_str()).unwrap_or("Removed drive")
}

/// Everything that depends on which files are in the library.
fn settle(db: &Db) -> Result<()> {
    library::regroup(db)?;
    library::regroup_similar(db)?;
    crate::albums::sync(db)?;
    crate::events::recompute(db, false)?;
    db.bump();
    Ok(())
}

// ---- what is marked ----

struct Marked {
    item: FileRow,
    class: &'static str,
    last: bool,
    need: Vec<i64>,
}

/// Sort everything marked into: has another copy, last copy, or waiting for a drive.
fn review(db: &Db) -> Result<Vec<Marked>> {
    let srcs = sources(db)?;
    let here: HashSet<i64> = srcs.keys().copied().filter(|id| root_of(&srcs, *id).is_some()).collect();
    db.with(|c| {
        let mut stmt = c.prepare(&format!("SELECT * FROM files WHERE {ITEM} AND decision='delete' ORDER BY taken, id"))?;
        let marked: Vec<FileRow> = stmt.query_map([], file_from_row)?.collect::<rusqlite::Result<_>>()?;
        let ids: HashSet<i64> = marked.iter().map(|m| m.id).collect();
        let mut kids = c.prepare("SELECT full FROM files WHERE state='ok' AND parent=?1")?;
        let mut copies = c.prepare("SELECT source, COALESCE(parent, id) FROM files WHERE state='ok' AND full=?1")?;
        let mut out = Vec::with_capacity(marked.len());
        for item in marked {
            let mut fulls: Vec<Option<String>> = vec![item.full.clone()];
            for f in kids.query_map([item.id], |r| r.get(0))? {
                fulls.push(f?);
            }
            // For each file of the item, the drives with a copy that isn't marked too.
            let mut others: Vec<Vec<i64>> = Vec::new();
            for full in &fulls {
                let mut on = Vec::new();
                if let Some(full) = full {
                    for r in copies.query_map([full], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
                        let (source, owner) = r?;
                        if !ids.contains(&owner) {
                            on.push(source);
                        }
                    }
                }
                others.push(on);
            }
            let last = others.iter().any(|o| o.is_empty());
            let mut need = HashSet::new();
            if !here.contains(&item.source) {
                need.insert(item.source);
            }
            if !last {
                for on in &others {
                    if !on.iter().any(|s| here.contains(s)) {
                        need.insert(on[0]);
                    }
                }
            }
            let class = match (need.is_empty(), last, item.shot != 0) {
                (false, _, _) => "waiting",
                (true, false, _) => "copy",
                (true, true, true) => "last_shot",
                (true, true, false) => "last",
            };
            let mut need: Vec<i64> = need.into_iter().collect();
            need.sort_unstable();
            out.push(Marked { item, class, last, need });
        }
        Ok(out)
    })
}

pub fn summary(db: &Db) -> Result<Value> {
    let rows = review(db)?;
    let mut out = serde_json::Map::new();
    for class in ["copy", "last", "last_shot", "waiting"] {
        let these: Vec<&Marked> = rows.iter().filter(|r| r.class == class).collect();
        out.insert(
            class.into(),
            json!({
                "count": these.len(),
                "bytes": these.iter().map(|r| r.item.item_size).sum::<i64>(),
                "ids": these.iter().map(|r| r.item.id).collect::<Vec<_>>(),
            }),
        );
    }
    let mut need: Vec<i64> = rows.iter().flat_map(|r| r.need.iter().copied()).collect();
    need.sort_unstable();
    need.dedup();
    out.insert("need".into(), json!(need));
    Ok(Value::Object(out))
}

// ---- after a crash or an unplugged drive ----

/// Settle moves that were interrupted, by looking at where each file actually is.
pub fn recover(db: &Db) -> Result<()> {
    let rows: Vec<(i64, i64, i64, String, String, String, i64)> = db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, file, source, rel, trash_rel, status, size FROM trash WHERE status IN ('moving','restoring','emptying')",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    if rows.is_empty() {
        return Ok(());
    }
    let srcs = sources(db)?;
    let mut changed = false;
    for (id, file, source, rel, trash_rel, status, size) in rows {
        let Some(root) = root_of(&srcs, source) else { continue }; // settled when the drive is back
        let here = occupied(&root.join(&rel));
        let there = occupied(&root.join(&trash_rel));
        let set = |c: &rusqlite::Connection, status: &str| c.execute("UPDATE trash SET status=?1 WHERE id=?2", params![status, id]);
        db.tx(|c| {
            if there {
                set(c, "moved")?;
                c.execute("UPDATE files SET state='trashed' WHERE id=?1", [file])?;
            } else if status == "emptying" {
                set(c, "emptied")?;
                c.execute("DELETE FROM files WHERE id=?1 AND state='trashed'", [file])?;
                log(c, "Deleted for good", name_of(&srcs, source), &rel, size, "")?;
            } else if here {
                set(c, "restored")?;
                c.execute("UPDATE files SET state='ok' WHERE id=?1", [file])?;
            } else {
                return Ok(());
            }
            changed = true;
            Ok(())
        })?;
    }
    if changed {
        settle(db)?;
    }
    Ok(())
}

pub(crate) fn log(c: &rusqlite::Connection, action: &str, drive: &str, path: &str, size: i64, detail: &str) -> rusqlite::Result<usize> {
    c.execute(
        "INSERT INTO log(at,action,drive,path,size,detail) VALUES(?1,?2,?3,?4,?5,?6)",
        params![now(), action, drive, path, size, detail],
    )
}

// ---- marked files -> To Delete ----

pub fn move_marked(db: &Db, expected: i64, allow_last: bool, allow_shots: bool, work: &Work) -> Result<Value> {
    let ready: Vec<Marked> = review(db)?
        .into_iter()
        .filter(|r| r.class == "copy" || (r.class == "last" && allow_last) || (r.class == "last_shot" && allow_shots))
        .collect();
    if ready.len() as i64 != expected {
        return Err(Error::msg("The list changed since you looked. Check the new total and try again."));
    }
    if ready.is_empty() {
        return Err(Error::msg("Nothing is ready to move."));
    }
    work.start("Moving to To Delete", ready.len());
    let srcs = sources(db)?;
    let batch: HashSet<i64> = ready.iter().map(|r| r.item.id).collect();
    let mut checked = HashMap::new();
    let mut held = Vec::new();
    let (mut moved, mut bytes) = (0, 0);
    for r in &ready {
        if work.stopped() {
            break;
        }
        let item = &r.item;
        match move_item(db, item.id, &srcs, &batch, r.last, &mut checked, work) {
            Ok(()) => {
                moved += 1;
                bytes += item.item_size;
                work.step(item.item_size);
            }
            Err(e) => {
                held.push(json!({"id": item.id, "path": format!("{} / {}", name_of(&srcs, item.source), item.rel), "why": plain(e).to_string()}));
                work.step(0);
            }
        }
    }
    settle(db)?;
    Ok(json!({"moved": moved, "bytes": bytes, "held": held.iter().take(200).collect::<Vec<_>>(), "held_count": held.len(), "stopped": work.stopped()}))
}

/// The file is where the scan saw it, with the same size and time.
fn unchanged(root: &Path, rel: &str, size: i64, mtime: i64) -> Result<(PathBuf, fs::Metadata)> {
    let path = within(root, rel)?;
    let st = fs::symlink_metadata(&path).map_err(|e| plain(e.into()))?;
    if !st.is_file() || st.len() as i64 != size || mtime_ns(&st) != mtime {
        return Err(Error::msg(CHANGED));
    }
    Ok((path, st))
}

/// Read a file in full and make sure it is still what the scan saw.
fn verify(f: &FileRow, root: &Path, checked: &mut HashMap<i64, String>, work: &Work) -> Result<(PathBuf, fs::Metadata, String)> {
    let (path, st) = unchanged(root, &f.rel, f.size, f.mtime)?;
    if !checked.contains_key(&f.id) {
        checked.insert(f.id, work.hash(&path)?);
        unchanged(root, &f.rel, f.size, f.mtime)?; // nothing wrote to it while it was read
    }
    Ok((path, st, checked[&f.id].clone()))
}

/// Two names for one file are not two copies.
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (a.dev(), a.ino()) == (b.dev(), b.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        false
    }
}

struct Step {
    file: FileRow,
    path: PathBuf,
    reason: &'static str,
}

fn move_item(
    db: &Db,
    item_id: i64,
    srcs: &Sources,
    batch: &HashSet<i64>,
    approved_last: bool,
    checked: &mut HashMap<i64, String>,
    work: &Work,
) -> Result<()> {
    let (item, files) = db.with(|c| {
        let item = c.query_row(&format!("SELECT * FROM files WHERE id=?1 AND {ITEM}"), [item_id], file_from_row).optional()?;
        let Some(item) = item.filter(|i| i.decision.as_deref() == Some("delete")) else {
            return Err(Error::msg("It is no longer marked"));
        };
        let mut files = vec![item.clone()];
        let mut stmt = c.prepare("SELECT * FROM files WHERE parent=?1 AND state='ok'")?;
        for r in stmt.query_map([item_id], file_from_row)? {
            files.push(r?);
        }
        Ok((item, files))
    })?;
    if item.protected != 0 {
        return Err(Error::msg("It is in a protected folder"));
    }
    let root = root_of(srcs, item.source).ok_or_else(|| Error::msg(AWAY))?;
    let mut plan = Vec::new();
    for f in files {
        if approved_last {
            let (path, _) = unchanged(&root, &f.rel, f.size, f.mtime)?;
            plan.push(Step { file: f, path, reason: "last" });
            continue;
        }
        let (path, st, digest) = verify(&f, &root, checked, work)?;
        if Some(&digest) != f.full.as_ref() {
            return Err(Error::msg(CHANGED));
        }
        let copies: Vec<FileRow> = db.with(|c| {
            let mut stmt = c.prepare_cached(
                "SELECT * FROM files f WHERE state='ok' AND full=?1 AND id!=?2
                 AND NOT EXISTS (SELECT 1 FROM files o WHERE o.id=COALESCE(f.parent, f.id) AND o.decision='delete')",
            )?;
            let rows = stmt.query_map(params![digest, f.id], file_from_row)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        let mut why = "The kept copy couldn't be checked".to_string();
        let mut found = false;
        for copy in copies {
            let owner = copy.parent.unwrap_or(copy.id);
            if batch.contains(&owner) || owner == item_id {
                continue;
            }
            let Some(copy_root) = root_of(srcs, copy.source) else {
                why = "The kept copy's drive isn't plugged in".into();
                continue;
            };
            match verify(&copy, &copy_root, checked, work) {
                Ok((_, other, d)) if d == digest && !same_file(&st, &other) => {
                    found = true;
                    break;
                }
                _ => continue,
            }
        }
        if !found {
            return Err(Error::msg(why));
        }
        plan.push(Step { file: f, path, reason: "copy" });
    }
    rename_all(db, &plan, item_id, &root, name_of(srcs, item.source))
}

/// A free name in To Delete, keeping the folder the file came from.
fn free_name(root: &Path, rel: &str) -> Result<(String, PathBuf)> {
    if fs::symlink_metadata(root.join(TRASH)).is_ok_and(|m| !m.is_dir()) {
        return Err(Error::msg("The To Delete folder on this drive isn't a normal folder"));
    }
    let (folder, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    let dir = if folder.is_empty() { TRASH.to_string() } else { format!("{TRASH}/{folder}") };
    fs::create_dir_all(root.join(&dir))?;
    for n in 1..10_000 {
        let t = if n == 1 { format!("{dir}/{stem}{ext}") } else { format!("{dir}/{stem} ({n}){ext}") };
        let path = within(root, &t)?;
        if !occupied(&path) {
            return Ok((t, path));
        }
    }
    Err(Error::msg("There is no free name left in To Delete"))
}

/// Move every file of an item, or none of them, so a photo and its video stay together.
fn rename_all(db: &Db, plan: &[Step], item_id: i64, root: &Path, drive: &str) -> Result<()> {
    let mut done: Vec<(i64, &Step, PathBuf)> = Vec::new();
    let mut go = || -> Result<()> {
        for step in plan {
            let f = &step.file;
            let (trash_rel, dst) = free_name(root, &f.rel)?;
            let tid = db.with(|c| {
                c.execute(
                    "INSERT INTO trash(file,item,source,rel,trash_rel,size,full,reason,status,at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'moving',?9)",
                    params![f.id, item_id, f.source, f.rel, trash_rel, f.size, f.full, step.reason, now()],
                )?;
                Ok(c.last_insert_rowid())
            })?;
            if let Err(e) = rename_new(&step.path, &dst) {
                // If the drive went away the file may have moved after all. `recover` looks later.
                if occupied(&step.path) {
                    db.with(|c| Ok(c.execute("DELETE FROM trash WHERE id=?1", [tid])?))?;
                }
                return Err(e.into());
            }
            done.push((tid, step, dst));
            db.tx(|c| {
                c.execute("UPDATE trash SET status='moved' WHERE id=?1", [tid])?;
                c.execute("UPDATE files SET state='trashed' WHERE id=?1", [f.id])?;
                let detail = if step.reason == "copy" { "Another copy was checked" } else { "No other copy, approved" };
                log(c, "Moved to To Delete", drive, &f.rel, f.size, detail)?;
                Ok(())
            })?;
        }
        Ok(())
    };
    let Err(e) = go() else { return Ok(()) };
    for (tid, step, dst) in done.iter().rev() {
        if rename_new(dst, &step.path).is_err() {
            continue; // it stays in To Delete, and stays listed there
        }
        db.tx(|c| {
            c.execute("UPDATE trash SET status='restored' WHERE id=?1", [tid])?;
            c.execute("UPDATE files SET state='ok' WHERE id=?1", [step.file.id])?;
            log(c, "Put back", drive, &step.file.rel, step.file.size, "Part of the item couldn't be moved")?;
            Ok(())
        })?;
        tidy(root, dst);
    }
    Err(e)
}

// ---- To Delete -> back, or gone ----

struct Trashed {
    id: i64,
    file: i64,
    item: i64,
    source: i64,
    rel: String,
    trash_rel: String,
    size: i64,
    full: Option<String>,
    mtime: Option<i64>,
}

fn trashed(db: &Db) -> Result<Vec<Trashed>> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT t.id, t.file, t.item, t.source, t.rel, t.trash_rel, t.size, t.full, f.mtime
             FROM trash t LEFT JOIN files f ON f.id=t.file AND f.state='trashed' WHERE t.status='moved' ORDER BY t.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Trashed {
                id: r.get(0)?,
                file: r.get(1)?,
                item: r.get(2)?,
                source: r.get(3)?,
                rel: r.get(4)?,
                trash_rel: r.get(5)?,
                size: r.get(6)?,
                full: r.get(7)?,
                mtime: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

/// What is in To Delete now, counted in photos and videos the way the rest of the app counts.
/// `last` have no other copy that is plugged in right now.
pub fn trash_list(db: &Db) -> Result<Value> {
    let srcs = sources(db)?;
    let rows = trashed(db)?;
    let safe = still_copied(db, &srcs, &rows)?;
    let mut items: HashMap<i64, (i64, bool, bool)> = HashMap::new(); // bytes, here, last
    for t in &rows {
        let e = items.entry(t.item).or_insert((0, true, false));
        e.0 += t.size;
        e.1 &= root_of(&srcs, t.source).is_some();
        e.2 |= !safe.contains(&t.id);
    }
    let sum = |keep: &dyn Fn(&(i64, bool, bool)) -> bool| {
        let these: Vec<_> = items.values().filter(|i| keep(i)).collect();
        json!({"count": these.len(), "bytes": these.iter().map(|i| i.0).sum::<i64>()})
    };
    let mut last_ids: Vec<i64> = items.iter().filter(|(_, i)| i.2).map(|(id, _)| *id).collect();
    last_ids.sort_unstable();
    Ok(json!({
        "all": sum(&|_| true),
        "copies": sum(&|i| i.1 && !i.2),
        "last": sum(&|i| i.1 && i.2),
        "waiting": sum(&|i| !i.1),
        "last_ids": last_ids,
    }))
}

/// Trash ids whose content is in a file that is on a plugged-in drive right now.
fn still_copied(db: &Db, srcs: &Sources, rows: &[Trashed]) -> Result<HashSet<i64>> {
    let mut safe = HashSet::new();
    let mut seen: HashMap<&str, bool> = HashMap::new();
    for t in rows {
        let Some(full) = t.full.as_deref() else { continue };
        if !seen.contains_key(full) {
            let ok = copies_of(db, full)?.iter().any(|c| {
                root_of(srcs, c.source).is_some_and(|root| unchanged(&root, &c.rel, c.size, c.mtime).is_ok())
            });
            seen.insert(full, ok);
        }
        if seen[full] {
            safe.insert(t.id);
        }
    }
    Ok(safe)
}

fn copies_of(db: &Db, full: &str) -> Result<Vec<FileRow>> {
    db.with(|c| {
        let mut stmt = c.prepare_cached("SELECT * FROM files WHERE state='ok' AND full=?1")?;
        let rows = stmt.query_map([full], file_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

/// Put items back where they were. `items` are photo ids; None means everything.
pub fn restore(db: &Db, items: Option<&[i64]>, work: &Work) -> Result<Value> {
    let mut rows = trashed(db)?;
    if let Some(items) = items {
        let want: HashSet<i64> = items.iter().copied().collect();
        rows.retain(|t| want.contains(&t.item));
    }
    if rows.is_empty() {
        return Err(Error::msg("Nothing to restore."));
    }
    work.start("Putting back", rows.len());
    let srcs = sources(db)?;
    let mut held = Vec::new();
    let mut back: HashSet<i64> = HashSet::new();
    let mut stuck: HashSet<i64> = HashSet::new();
    rows.sort_by_key(|t| (t.item, t.file != t.item)); // the photo first, then its video
    for t in &rows {
        if work.stopped() {
            break;
        }
        if stuck.contains(&t.item) {
            work.step(0);
            continue; // keep a photo and its video together
        }
        let drive = name_of(&srcs, t.source);
        match restore_one(db, t, root_of(&srcs, t.source), drive) {
            Ok(()) => {
                back.insert(t.item);
            }
            Err(e) => {
                stuck.insert(t.item);
                held.push(json!({"id": t.item, "path": format!("{drive} / {}", t.rel), "why": plain(e).to_string()}));
            }
        }
        work.step(t.size);
    }
    settle(db)?;
    Ok(json!({"restored": back.len(), "held": held.iter().take(200).collect::<Vec<_>>(), "held_count": held.len(), "stopped": work.stopped()}))
}

fn restore_one(db: &Db, t: &Trashed, root: Option<PathBuf>, drive: &str) -> Result<()> {
    let root = root.ok_or_else(|| Error::msg(AWAY))?;
    let src = within(&root, &t.trash_rel)?;
    if let Some(parent) = root.join(&t.rel).parent() {
        fs::create_dir_all(parent)?;
    }
    let dst = within(&root, &t.rel)?;
    let set = |status: &str| db.with(|c| Ok(c.execute("UPDATE trash SET status=?1 WHERE id=?2", params![status, t.id])?));
    set("restoring")?;
    if let Err(e) = rename_new(&src, &dst) {
        set("moved")?;
        return Err(e.into());
    }
    db.tx(|c| {
        c.execute("UPDATE trash SET status='restored' WHERE id=?1", [t.id])?;
        c.execute("UPDATE files SET state='ok', decision=CASE WHEN parent IS NULL THEN 'keep' END WHERE id=?1", [t.file])?;
        log(c, "Restored", drive, &t.rel, t.size, "")?;
        Ok(())
    })?;
    tidy(&root, &src);
    Ok(())
}

/// Delete what is in To Delete for good. `copies` and `last` are the totals that were shown, as
/// photos and videos; None for `last` leaves everything without another copy alone.
pub fn empty(db: &Db, copies: i64, last: Option<i64>, work: &Work) -> Result<Value> {
    let srcs = sources(db)?;
    let rows = trashed(db)?;
    let safe = still_copied(db, &srcs, &rows)?;
    let mut items: HashMap<i64, Vec<Trashed>> = HashMap::new();
    let mut order = Vec::new();
    for t in rows {
        if !items.contains_key(&t.item) {
            order.push(t.item);
        }
        items.entry(t.item).or_default().push(t);
    }
    items.retain(|_, files| files.iter().all(|t| root_of(&srcs, t.source).is_some()));
    let is_last = |files: &[Trashed]| files.iter().any(|t| !safe.contains(&t.id));
    let n_last = items.values().filter(|f| is_last(f)).count() as i64;
    if items.len() as i64 - n_last != copies || last.is_some_and(|n| n != n_last) {
        return Err(Error::msg("To Delete changed since you looked. Check the new total and try again."));
    }
    let queue: Vec<(Vec<Trashed>, bool)> = order
        .iter()
        .filter_map(|id| items.remove(id))
        .map(|files| {
            let l = is_last(&files);
            (files, l)
        })
        .filter(|(_, l)| last.is_some() || !l)
        .collect();
    if queue.is_empty() {
        return Err(Error::msg("Nothing to delete."));
    }
    work.start("Deleting for good", queue.len());
    let mut held = Vec::new();
    let mut checked = HashMap::new();
    let (mut deleted, mut bytes) = (0, 0);
    'items: for (files, approved_last) in &queue {
        if work.stopped() {
            break;
        }
        let drive = name_of(&srcs, files[0].source);
        // Check every file of the item before touching the first one.
        let mut ready = Vec::new();
        for t in files {
            match check_gone(db, t, &srcs, *approved_last, &mut checked, work) {
                Ok((root, path)) => ready.push((t, root, path)),
                Err(e) => {
                    held.push(json!({"id": t.item, "path": format!("{drive} / {}", t.rel), "why": plain(e).to_string()}));
                    work.step(0);
                    continue 'items;
                }
            }
        }
        let size: i64 = files.iter().map(|t| t.size).sum();
        let mut all = true;
        for (t, root, path) in ready {
            if let Err(e) = delete_one(db, t, &root, &path, drive, *approved_last) {
                held.push(json!({"id": t.item, "path": format!("{drive} / {}", t.rel), "why": plain(e).to_string()}));
                all = false;
                break;
            }
        }
        if all {
            deleted += 1;
            bytes += size;
        }
        work.step(if all { size } else { 0 });
    }
    settle(db)?;
    Ok(json!({"deleted": deleted, "bytes": bytes, "held": held.iter().take(200).collect::<Vec<_>>(), "held_count": held.len(), "stopped": work.stopped()}))
}

/// The last look before a file is gone for good.
fn check_gone(
    db: &Db,
    t: &Trashed,
    srcs: &Sources,
    approved_last: bool,
    checked: &mut HashMap<i64, String>,
    work: &Work,
) -> Result<(PathBuf, PathBuf)> {
    if !drives::inside(&t.trash_rel, TRASH) || t.trash_rel == TRASH {
        return Err(Error::msg("It isn't in the To Delete folder"));
    }
    let root = root_of(srcs, t.source).ok_or_else(|| Error::msg(AWAY))?;
    let path = within(&root, &t.trash_rel)?;
    let st = fs::symlink_metadata(&path)?;
    if !st.is_file() || st.len() as i64 != t.size || t.mtime.is_some_and(|m| m != mtime_ns(&st)) {
        return Err(Error::msg("The file in To Delete isn't the one that was moved there"));
    }
    if approved_last {
        return Ok((root, path));
    }
    let full = t.full.as_deref().ok_or_else(|| Error::msg("It was never compared with another copy"))?;
    if work.hash(&path)? != full {
        return Err(Error::msg("The file in To Delete isn't the one that was moved there"));
    }
    for copy in copies_of(db, full)? {
        let Some(copy_root) = root_of(srcs, copy.source) else { continue };
        if let Ok((_, other, digest)) = verify(&copy, &copy_root, checked, work) {
            if digest == full && !same_file(&st, &other) {
                return Ok((root, path));
            }
        }
    }
    Err(Error::msg(if work.stopped() { "Stopped before it was checked" } else { "Its other copy is gone or has changed" }))
}

fn delete_one(db: &Db, t: &Trashed, root: &Path, path: &Path, drive: &str, approved_last: bool) -> Result<()> {
    let set = |status: &str| db.with(|c| Ok(c.execute("UPDATE trash SET status=?1 WHERE id=?2", params![status, t.id])?));
    set("emptying")?;
    if let Err(e) = fs::remove_file(path) {
        set("moved")?;
        return Err(e.into());
    }
    db.tx(|c| {
        c.execute("UPDATE trash SET status='emptied' WHERE id=?1", [t.id])?;
        c.execute("DELETE FROM files WHERE id=?1 AND state='trashed'", [t.file])?;
        let detail = if approved_last { "No other copy, approved" } else { "Another copy was checked" };
        log(c, "Deleted for good", drive, &t.rel, t.size, detail)?;
        Ok(())
    })?;
    tidy(root, path);
    Ok(())
}

/// Remove folders in To Delete that are now empty. Folders with anything in them stay.
fn tidy(root: &Path, file: &Path) {
    let top = root.join(TRASH);
    let mut dir = file.parent();
    while let Some(d) = dir.filter(|d| d.starts_with(&top)) {
        if fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}
