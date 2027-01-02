//! Read-only scanning. Never writes, renames or deletes anything on a drive.

use rusqlite::params;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

use crate::db::{now, Db};
use crate::drives::{self, TRASH};
use crate::error::{Error, Result};
use crate::exif::{self, META};
use crate::hash::{full_hash_tick, quick_hash};
use crate::library;
use crate::media::{self, ext_of};
use crate::phash;
use crate::thumbs::Thumbs;

const SKIP_DIRS: &[&str] = &["$recycle.bin", "system volume information"];
const SKIP_SUFFIX: &[&str] = &[".photoslibrary", ".photolibrary", ".aplibrary", ".app"];
const DATALESS: u32 = 0x4000_0000;
/// Files read before their details are saved. Small enough that pausing loses little work.
const BATCH: usize = 48;

/// A few readers at once. Solid state drives get much faster; more than this makes a hard
/// disk jump back and forth.
fn readers() -> &'static rayon::ThreadPool {
    static P: OnceLock<rayon::ThreadPool> = OnceLock::new();
    P.get_or_init(|| rayon::ThreadPoolBuilder::new().num_threads(4).build().expect("threads"))
}

/// Last change in nanoseconds. This is compared for equality before any file is moved.
pub fn mtime_ns(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos() as i64).unwrap_or(0)
}

fn unplugged() -> Error {
    Error::msg("The drive was unplugged. Plug it in and scan again to carry on.")
}

/// Whether a folder with this name is read at all.
pub fn looks_inside(name: &str) -> bool {
    let low = name.to_lowercase();
    !name.starts_with('.')
        && !SKIP_DIRS.contains(&low.as_str())
        && low != TRASH.to_lowercase()
        && !SKIP_SUFFIX.iter().any(|s| low.ends_with(s))
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct ScanStatus {
    pub phase: String,
    pub done: i64,
    pub total: i64,
    pub errors: i64,
}

pub struct ScanCtl {
    pub stop: AtomicBool,
}

pub fn scan_source(db: &Db, thumbs: &Thumbs, sid: i64, ctl: &ScanCtl, mut progress: impl FnMut(ScanStatus)) -> Result<()> {
    db.with(|c| {
        c.execute("UPDATE sources SET scan_state='scanning' WHERE id=?1", [sid])?;
        Ok(())
    })?;
    match scan_inner(db, thumbs, sid, ctl, &mut progress) {
        Ok(()) => {
            db.with(|c| {
                c.execute(
                    "UPDATE sources SET scan_state='done', last_scan=?1 WHERE id=?2",
                    params![now(), sid],
                )?;
                Ok(())
            })?;
            Ok(())
        }
        Err(e) if ctl.stop.load(Ordering::SeqCst) => {
            db.with(|c| {
                c.execute("UPDATE sources SET scan_state='paused' WHERE id=?1", [sid])?;
                Ok(())
            })?;
            let _ = e;
            Ok(())
        }
        Err(e) => {
            db.with(|c| {
                c.execute("UPDATE sources SET scan_state='failed' WHERE id=?1", [sid])?;
                Ok(())
            })?;
            Err(e)
        }
    }
}

fn check(ctl: &ScanCtl) -> Result<()> {
    if ctl.stop.load(Ordering::SeqCst) {
        Err(Error::msg("paused"))
    } else {
        Ok(())
    }
}

fn scan_inner(db: &Db, thumbs: &Thumbs, sid: i64, ctl: &ScanCtl, progress: &mut impl FnMut(ScanStatus)) -> Result<()> {
    let (volume, rel): (String, String) = db.with(|c| {
        Ok(c.query_row("SELECT volume, rel FROM sources WHERE id=?1", [sid], |r| Ok((r.get(0)?, r.get(1)?)))?)
    })?;
    let root = drives::root(&volume, &rel, true).ok_or_else(|| Error::msg("The drive isn't plugged in."))?;
    if let Some((total, used)) = drives::usage(&root) {
        db.with(|c| {
            c.execute(
                "UPDATE sources SET total_bytes=?1, used_bytes=?2 WHERE id=?3",
                params![total as i64, used as i64, sid],
            )?;
            Ok(())
        })?;
    }
    progress(ScanStatus { phase: "Looking for files".into(), done: 0, total: 0, errors: 0 });
    let (found, unread, mut errors) = walk(db, sid, &root, ctl, progress)?;
    let dirs = read_new(db, sid, &root, &found, ctl, progress, &mut errors)?;
    reread(db, sid, &root, ctl, progress)?;
    prune(db, sid, &volume, &rel, &root, &found, &unread)?;
    library::apply_rules(db, sid)?;
    let mut all_dirs = dirs;
    db.with(|c| {
        let mut stmt = c.prepare("SELECT DISTINCT dir FROM files WHERE source=?1 AND state='ok'")?;
        for d in stmt.query_map([sid], |r| r.get::<_, String>(0))? {
            all_dirs.insert(d?);
        }
        Ok(())
    })?;
    for d in &all_dirs {
        library::bundle(db, sid, d)?;
    }
    confirm(db, ctl, progress)?;
    crate::dates::settle(db)?;
    library::regroup(db)?;
    fingerprint(db, thumbs, ctl, progress)?;
    library::regroup_similar(db)?;
    crate::albums::sync(db)?;
    crate::events::recompute(db, false)?;
    db.with(|c| {
        c.execute("UPDATE sources SET last_errors=?1 WHERE id=?2", params![errors, sid])?;
        Ok(())
    })?;
    Ok(())
}

fn walk(db: &Db, sid: i64, root: &Path, ctl: &ScanCtl, progress: &mut impl FnMut(ScanStatus)) -> Result<(Vec<(String, u64, i64)>, Vec<String>, i64)> {
    let skip: HashSet<String> = db.with(|c| {
        let mut stmt = c.prepare("SELECT dir FROM rules WHERE source=?1 AND rule='skip'")?;
        let s = stmt.query_map([sid], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(s)
    })?;
    let dev = std::fs::metadata(root).ok().and_then(|m| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some(m.dev())
        }
        #[cfg(not(unix))]
        {
            let _ = m;
            None
        }
    });
    let mut found = Vec::new();
    let mut unread = Vec::new();
    let mut errors = 0i64;
    let mut stack = vec![String::new()];
    while let Some(rel) = stack.pop() {
        check(ctl)?;
        let dir = if rel.is_empty() { root.to_path_buf() } else { root.join(&rel) };
        let entries = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(_) => {
                if rel.is_empty() {
                    return Err(Error::msg(
                        "The system didn't let the app read this drive. Check Privacy & Security, Files and Folders.",
                    ));
                }
                unread.push(rel);
                errors += 1;
                continue;
            }
        };
        for e in entries {
            // A folder that stops being readable half way is unread, not empty. Treating the
            // rest as deleted would drop what is known about those photos.
            let Ok(e) = e else {
                errors += 1;
                if rel.is_empty() {
                    return Err(Error::msg("The drive stopped responding while it was being read. Scan it again."));
                }
                unread.push(rel.clone());
                break;
            };
            let Ok(name) = e.file_name().into_string() else {
                errors += 1; // a name that isn't valid text can't be stored or opened safely
                continue;
            };
            let p = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if name.starts_with('.') {
                continue;
            }
            let meta = match e.metadata() {
                Ok(m) => m,
                Err(_) => {
                    errors += 1;
                    unread.push(p);
                    continue;
                }
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                if !looks_inside(&name) || skip.contains(&p) {
                    continue;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if let Some(d) = dev {
                        if meta.dev() != d {
                            continue;
                        }
                    }
                }
                stack.push(p);
            } else if meta.is_file() {
                let ext = ext_of(Path::new(&name));
                if !media::known(&ext) {
                    continue;
                }
                #[cfg(target_os = "macos")]
                {
                    use std::os::macos::fs::MetadataExt;
                    if meta.st_flags() & DATALESS != 0 {
                        continue;
                    }
                }
                found.push((p, meta.len(), mtime_ns(&meta)));
                if found.len() % 500 == 0 {
                    progress(ScanStatus { phase: "Looking for files".into(), done: found.len() as i64, total: 0, errors });
                }
            }
        }
    }
    Ok((found, unread, errors))
}

fn read_new(
    db: &Db,
    sid: i64,
    root: &Path,
    found: &[(String, u64, i64)],
    ctl: &ScanCtl,
    progress: &mut impl FnMut(ScanStatus),
    errors: &mut i64,
) -> Result<HashSet<String>> {
    let known: HashMap<String, (i64, i64)> = db.with(|c| {
        let mut stmt = c.prepare("SELECT rel, size, mtime FROM files WHERE source=?1 AND state='ok'")?;
        let mut m = HashMap::new();
        for r in stmt.query_map([sid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)))? {
            let (rel, size, mtime) = r?;
            m.insert(rel, (size, mtime));
        }
        Ok(m)
    })?;
    let new: Vec<_> = found
        .iter()
        .filter(|(rel, size, mtime)| known.get(rel) != Some(&(*size as i64, *mtime)))
        .cloned()
        .collect();
    use rayon::prelude::*;
    let mut dirs = HashSet::new();
    let total = new.len() as i64;
    let mut n = 0i64;
    for part in new.chunks(BATCH) {
        check(ctl)?;
        let read: Vec<Option<(String, exif::Info)>> = readers().install(|| {
            part.par_iter()
                .map(|(rel, size, mtime)| {
                    let path = root.join(rel);
                    let quick = quick_hash(&path, *size).ok()?;
                    Some((quick, exif::info(&path, &ext_of(Path::new(rel)), *mtime)))
                })
                .collect()
        });
        let failed = read.iter().filter(|r| r.is_none()).count() as i64;
        *errors += failed;
        // A changed file starts over: its old hash, decision and group are dropped.
        db.tx(|c| {
            let mut put = c.prepare_cached(
                "INSERT INTO files(source,rel,dir,name,ext,size,mtime,quick,kind,shot,taken,width,height,duration,camera,lat,lon,meta,dated)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)
                 ON CONFLICT(source,rel) DO UPDATE SET
                   size=excluded.size, mtime=excluded.mtime, quick=excluded.quick, kind=excluded.kind,
                   shot=excluded.shot, taken=excluded.taken, dated=excluded.dated, width=excluded.width, height=excluded.height,
                   duration=excluded.duration, camera=excluded.camera, lat=excluded.lat, lon=excluded.lon,
                   meta=excluded.meta, placeholder=NULL, full=NULL, phash=NULL, similar=NULL,
                   city=NULL, region=NULL, country=NULL, labels=NULL, ocr=NULL,
                   decision=NULL, parent=NULL, members='', copies=1, is_extra=0, safe_extra=0, keeper=NULL, state='ok'",
            )?;
            let mut forget_place = c.prepare_cached("DELETE FROM places WHERE file=(SELECT id FROM files WHERE source=?1 AND rel=?2)")?;
            for ((rel, size, mtime), got) in part.iter().zip(&read) {
                let Some((quick, i)) = got else { continue };
                let (folder, name) = rel.rsplit_once('/').unwrap_or(("", rel));
                let ext = ext_of(Path::new(name));
                put.execute(params![
                    sid, rel, folder, name, ext, *size as i64, mtime, quick, media::kind_of(&ext), i.shot as i64,
                    i.taken, i.width, i.height, i.duration, i.camera, i.lat, i.lon, META, i.dated
                ])?;
                forget_place.execute(params![sid, rel])?;
                dirs.insert(folder.to_string());
            }
            Ok(())
        })?;
        if failed > 0 && !drives::present(root) {
            return Err(unplugged());
        }
        n += part.len() as i64;
        progress(ScanStatus { phase: "Reading photos".into(), done: n, total, errors: *errors });
    }
    Ok(dirs)
}

/// Fill in details an older version didn't read. Choices already made are kept.
fn reread(db: &Db, sid: i64, root: &Path, ctl: &ScanCtl, progress: &mut impl FnMut(ScanStatus)) -> Result<()> {
    let old: Vec<(i64, String, String, i64, i64)> = db.with(|c| {
        let mut stmt = c.prepare("SELECT id, rel, ext, size, mtime FROM files WHERE source=?1 AND state='ok' AND meta<?2")?;
        let v = stmt
            .query_map(params![sid, META], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    })?;
    let total = old.len() as i64;
    for (n, (id, rel, ext, size, mtime)) in old.into_iter().enumerate() {
        check(ctl)?;
        if n % 20 == 0 {
            progress(ScanStatus { phase: "Reading photo details".into(), done: n as i64, total, errors: 0 });
        }
        let path = root.join(&rel);
        if let Ok(st) = std::fs::metadata(&path) {
            let mt = mtime_ns(&st);
            if st.len() as i64 == size && mt == mtime {
                let i = exif::info(&path, &ext, mtime);
                db.with(|c| {
                    c.execute(
                        "UPDATE files SET camera=?1, lat=?2, lon=?3, shot=?4, width=?5, height=?6, taken=?7, duration=?8, meta=?9, dated=?10 WHERE id=?11",
                        params![i.camera, i.lat, i.lon, i.shot as i64, i.width, i.height, i.taken, i.duration, META, i.dated, id],
                    )?;
                    c.execute("DELETE FROM places WHERE file=?1", [id])?;
                    Ok(())
                })?;
            }
        } else if !drives::present(root) {
            return Err(unplugged());
        }
    }
    Ok(())
}

fn prune(db: &Db, sid: i64, volume: &str, rel: &str, root: &Path, found: &[(String, u64, i64)], unread: &[String]) -> Result<()> {
    if drives::root(volume, rel, true).as_deref() != Some(root) {
        return Err(Error::msg("The drive was unplugged during the scan."));
    }
    let seen: HashSet<&str> = found.iter().map(|f| f.0.as_str()).collect();
    db.tx(|c| {
        let mut stmt = c.prepare("SELECT id, rel FROM files WHERE source=?1 AND state='ok'")?;
        let rows: Vec<(i64, String)> = stmt.query_map([sid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        for (id, rel) in rows {
            if !seen.contains(rel.as_str()) && !unread.iter().any(|u| drives::inside(&rel, u)) {
                c.execute("DELETE FROM files WHERE id=?1", [id])?;
            }
        }
        Ok(())
    })
}

fn confirm(db: &Db, ctl: &ScanCtl, progress: &mut impl FnMut(ScanStatus)) -> Result<()> {
    let roots = source_roots(db)?;
    let todo: Vec<(i64, i64, String, i64, i64)> = db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, source, rel, size, mtime FROM files WHERE state='ok' AND full IS NULL AND quick IN
             (SELECT quick FROM files WHERE state='ok' GROUP BY quick HAVING COUNT(*)>1) ORDER BY source, rel",
        )?;
        let v = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    })?;
    let todo: Vec<_> = todo.into_iter().filter(|r| roots.get(&r.1).and_then(|x| x.as_ref()).is_some()).collect();
    let total = todo.len() as i64;
    for (n, (id, source, rel, size, mtime)) in todo.into_iter().enumerate() {
        check(ctl)?;
        progress(ScanStatus { phase: "Checking duplicates".into(), done: n as i64, total, errors: 0 });
        let Some(Some(root)) = roots.get(&source) else { continue };
        let path = root.join(&rel);
        match std::fs::metadata(&path) {
            Ok(st) => {
                let mt = mtime_ns(&st);
                if st.len() as i64 == size && mt == mtime {
                    match full_hash_tick(&path, |_| check(ctl)) {
                        Ok(full) => {
                            db.with(|c| {
                                c.execute(
                                    "UPDATE files SET full=?1 WHERE id=?2 AND size=?3 AND mtime=?4",
                                    params![full, id, size, mtime],
                                )?;
                                Ok(())
                            })?;
                        }
                        Err(e) if ctl.stop.load(Ordering::SeqCst) => return Err(e),
                        Err(_) => {
                            if !drives::present(root) {
                                return Err(unplugged());
                            }
                        }
                    }
                }
            }
            Err(_) => {
                if !drives::present(root) {
                    return Err(unplugged());
                }
            }
        }
    }
    Ok(())
}

fn fingerprint(db: &Db, thumbs: &Thumbs, ctl: &ScanCtl, progress: &mut impl FnMut(ScanStatus)) -> Result<()> {
    let roots = source_roots(db)?;
    let todo: Vec<(i64, i64, String, i64, i64, Option<String>)> = db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, source, rel, size, mtime, quick FROM files WHERE state='ok' AND parent IS NULL AND kind='photo' AND (phash IS NULL OR length(phash)<22) ORDER BY source, rel",
        )?;
        let v = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(v)
    })?;
    let todo: Vec<_> = todo.into_iter().filter(|r| roots.get(&r.1).and_then(|x| x.as_ref()).is_some()).collect();
    use rayon::prelude::*;
    let total = todo.len() as i64;
    let mut n = 0i64;
    for part in todo.chunks(BATCH) {
        check(ctl)?;
        progress(ScanStatus { phase: "Comparing photos".into(), done: n, total, errors: 0 });
        let prints: Vec<Option<String>> = part
            .par_iter()
            .map(|(_, source, rel, size, mtime, quick)| {
                let path = roots.get(source)?.as_ref()?.join(rel);
                let st = std::fs::metadata(&path).ok()?;
                if st.len() as i64 != *size || mtime_ns(&st) != *mtime {
                    return None;
                }
                let img = crate::decode::decode_rgb(&path, phash::DECODE)?;
                // Kept now, so the library can still be looked through when the drive is unplugged.
                thumbs.keep(quick.as_deref().unwrap_or(""), &img);
                phash::of(&img)
            })
            .collect();
        db.tx(|c| {
            let mut set = c.prepare_cached("UPDATE files SET phash=?1 WHERE id=?2 AND size=?3 AND mtime=?4")?;
            for ((id, _, _, size, mtime, _), print) in part.iter().zip(&prints) {
                if let Some(print) = print {
                    set.execute(params![print, id, size, mtime])?;
                }
            }
            Ok(())
        })?;
        if prints.iter().any(Option::is_none) {
            for source in part.iter().map(|r| r.1).collect::<HashSet<_>>() {
                if !roots.get(&source).and_then(|r| r.as_ref()).is_some_and(|r| drives::present(r)) {
                    return Err(unplugged());
                }
            }
        }
        n += part.len() as i64;
    }
    Ok(())
}

fn source_roots(db: &Db) -> Result<HashMap<i64, Option<PathBuf>>> {
    db.with(|c| {
        let mut stmt = c.prepare("SELECT id, volume, rel FROM sources")?;
        let mut m = HashMap::new();
        for r in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))? {
            let (id, v, rel) = r?;
            m.insert(id, drives::root(&v, &rel, false));
        }
        Ok(m)
    })
}
