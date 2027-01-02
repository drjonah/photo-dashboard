//! Work done quietly in the background after a scan: place names, what is in each picture, text
//! in pictures, and a still for each video.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::OnceLock;

use crate::db::{now, Db};
use crate::drives;
use crate::error::Result;
use crate::library::ITEM;
use crate::places;
use crate::recommend::{self, Quality};
use crate::thumbs::Thumbs;
use crate::vision;

pub(crate) const WANTED: &str = "state='ok' AND parent IS NULL AND kind IN ('photo','video') AND quick IS NOT NULL";
const SEEN: &str = "EXISTS (SELECT 1 FROM vision v WHERE v.file=files.id AND v.quick=files.quick)";

fn pending_sql() -> String {
    // Photos looked at before there were scores still need one.
    let scored = if vision::can_score() {
        "(kind!='photo' OR EXISTS (SELECT 1 FROM scores s WHERE s.file=files.id AND s.quick=files.quick))"
    } else {
        "1"
    };
    format!("{WANTED} AND NOT ({SEEN} AND {scored})")
}

/// Progress, and how to make the work give way.
#[derive(Default)]
pub struct Ctl {
    pub paused: AtomicBool,
    /// A scan or a move is running. Wait, so they get the whole drive.
    pub busy: AtomicBool,
    pub running: AtomicBool,
    pub done: AtomicI64,
    pub total: AtomicI64,
}

impl Ctl {
    /// Returns false when the work should end now.
    pub(crate) fn carry_on(&self) -> bool {
        while self.busy.load(Ordering::SeqCst) && !self.paused.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        !self.paused.load(Ordering::SeqCst)
    }

    pub fn status(&self) -> Value {
        json!({
            "running": self.running.load(Ordering::SeqCst),
            "paused": self.paused.load(Ordering::SeqCst),
            "done": self.done.load(Ordering::SeqCst),
            "total": self.total.load(Ordering::SeqCst),
        })
    }
}

/// How many pictures are still to be looked at.
pub fn pending(db: &Db) -> Result<i64> {
    db.read(|c| Ok(c.query_row(&format!("SELECT COUNT(*) FROM files WHERE {}", pending_sql()), [], |r| r.get(0))?))
}

pub fn run(db: &Db, thumbs: &Thumbs, ctl: &Ctl) -> Result<()> {
    drop_orphans(db)?;
    if places_pass(db)? {
        crate::events::recompute(db, false)?;
        db.bump();
    }
    if !ctl.carry_on() {
        return Ok(());
    }
    vision_pass(db, thumbs, ctl)
}

/// IDs are used again after a file leaves the library, so nothing may be left behind under one.
fn drop_orphans(db: &Db) -> Result<()> {
    db.tx(|c| {
        for (table, id) in [("vision", "file"), ("scores", "file"), ("places", "file"), ("smart_fts", "rowid")] {
            c.execute(&format!("DELETE FROM {table} WHERE {id} NOT IN (SELECT id FROM files)"), [])?;
        }
        Ok(())
    })
}

fn places_pass(db: &Db) -> Result<bool> {
    let rows: Vec<(i64, f64, f64)> = db.with(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT id, lat, lon FROM files WHERE {ITEM} AND lat IS NOT NULL AND lon IS NOT NULL AND NOT EXISTS (SELECT 1 FROM places p WHERE p.file=files.id)"
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    for part in rows.chunks(500) {
        let found: Vec<_> = part.iter().map(|(_, lat, lon)| places::lookup(Some(*lat), Some(*lon))).collect();
        db.tx(|c| {
            for ((id, _, _), p) in part.iter().zip(found) {
                let (city, region, country, cc) = match p {
                    Some(p) => (Some(p.city), Some(p.region), Some(p.country), Some(p.cc)),
                    None => (None, None, None, None),
                };
                c.execute(
                    "INSERT OR REPLACE INTO places(file,city,region,country,cc) VALUES(?1,?2,?3,?4,?5)",
                    params![id, city, region, country, cc],
                )?;
                c.execute("UPDATE files SET city=?1, region=?2, country=?3 WHERE id=?4", params![city, region, country, id])?;
                refresh_fts(c, *id)?;
            }
            Ok(())
        })?;
    }
    Ok(!rows.is_empty())
}

/// Two at a time, and only with time nothing else wants.
pub(crate) fn quiet_pool() -> &'static rayon::ThreadPool {
    static P: OnceLock<rayon::ThreadPool> = OnceLock::new();
    P.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .start_handler(|_| {
                #[cfg(target_os = "macos")]
                unsafe {
                    libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
                }
            })
            .build()
            .expect("threads")
    })
}

struct Todo {
    id: i64,
    source: i64,
    rel: String,
    kind: String,
    quick: String,
}

fn vision_pass(db: &Db, thumbs: &Thumbs, ctl: &Ctl) -> Result<()> {
    use rayon::prelude::*;
    let todo: Vec<Todo> = db.with(|c| {
        // Newest first, so search is useful for recent photos early on.
        let mut stmt = c.prepare(&format!("SELECT id, source, rel, kind, quick FROM files WHERE {} ORDER BY taken DESC, id DESC", pending_sql()))?;
        let rows = stmt.query_map([], |r| Ok(Todo { id: r.get(0)?, source: r.get(1)?, rel: r.get(2)?, kind: r.get(3)?, quick: r.get(4)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    ctl.total.store(todo.len() as i64, Ordering::SeqCst);
    ctl.done.store(0, Ordering::SeqCst);
    for (n, part) in todo.chunks(8).enumerate() {
        if !ctl.carry_on() {
            return Ok(());
        }
        let roots = roots(db)?;
        let seen: Vec<Option<(String, String, Option<Quality>)>> = quiet_pool().install(|| {
            part.par_iter()
                .map(|t| {
                    // The same picture on another drive was already looked at.
                    let known: Result<Option<(String, String)>> = db.read(|c| {
                        Ok(c.query_row("SELECT labels, ocr FROM vision WHERE quick=?1 LIMIT 1", [&t.quick], |r| Ok((r.get(0)?, r.get(1)?)))
                            .optional()?)
                    });
                    let score = t.kind == "photo" && vision::can_score();
                    let quality = if score { db.read(|c| recommend::known(c, &t.quick)).ok().flatten() } else { None };
                    if let (Ok(Some((labels, ocr))), true) = (&known, quality.is_some() || !score) {
                        return Some((labels.clone(), ocr.clone(), quality));
                    }
                    let path = roots.get(&t.source)?.join(&t.rel);
                    if !path.is_file() {
                        return None;
                    }
                    if let Ok(Some((labels, ocr))) = known {
                        return Some((labels, ocr, Some(vision::score(&path).ok()?)));
                    }
                    if !thumbs.have(&t.quick, 480) {
                        thumbs.get(&t.quick, 480, &path, &t.kind);
                    }
                    let got = vision::analyze(&path, &t.kind).ok()?;
                    Some((got.labels.to_string(), got.ocr, got.quality))
                })
                .collect()
        });
        // What failed is not written down, so it is tried again next time.
        db.tx(|c| {
            for (t, got) in part.iter().zip(&seen) {
                let Some((labels, ocr, quality)) = got else { continue };
                let same = c.execute(
                    "UPDATE files SET labels=?1, ocr=?2 WHERE id=?3 AND quick=?4",
                    params![labels_of(labels), ocr, t.id, t.quick],
                )?;
                if same == 1 {
                    c.execute(
                        "INSERT OR REPLACE INTO vision(file,quick,labels,ocr,at) VALUES(?1,?2,?3,?4,?5)",
                        params![t.id, t.quick, labels, ocr, now()],
                    )?;
                    if let Some(q) = quality {
                        recommend::save(c, t.id, &t.quick, q)?;
                    }
                    refresh_fts(c, t.id)?;
                }
            }
            Ok(())
        })?;
        ctl.done.fetch_add(part.len() as i64, Ordering::SeqCst);
        if n % 25 == 24 {
            db.bump();
        }
    }
    db.bump();
    Ok(())
}

fn labels_of(json: &str) -> String {
    serde_json::from_str(json).map(|v| vision::labels_text(&v)).unwrap_or_default()
}

pub(crate) fn roots(db: &Db) -> Result<HashMap<i64, PathBuf>> {
    let rows: Vec<(i64, String, String)> = db.with(|c| {
        let mut stmt = c.prepare("SELECT id, volume, rel FROM sources")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    Ok(rows.into_iter().filter_map(|(id, volume, rel)| Some((id, drives::root(&volume, &rel, false)?))).collect())
}

/// Words used for search. Written as plain words, and matched by their stem, so "beaches" finds
/// "beach" and "car" doesn't find "card".
fn refresh_fts(c: &Connection, id: i64) -> Result<()> {
    c.execute("DELETE FROM smart_fts WHERE rowid=?1", [id])?;
    c.execute(
        "INSERT INTO smart_fts(rowid, name, camera, taken, place, labels, ocr)
         SELECT id, name, ifnull(camera,''), ifnull(taken,''), trim(ifnull(city,'')||' '||ifnull(region,'')||' '||ifnull(country,'')),
                ifnull(labels,''), ifnull(ocr,'') FROM files WHERE id=?1",
        [id],
    )?;
    Ok(())
}
