//! Background Vision, place names and optional CLIP embeddings.

use rusqlite::params;
use serde_json::json;

use crate::clip;
use crate::db::{now, Db};
use crate::drives;
use crate::error::Result;
use crate::library::ITEM;
use crate::places;
use crate::vision;

pub fn status(db: &Db) -> Result<serde_json::Value> {
    db.with(|c| {
        let photos: i64 = c.query_row(&format!("SELECT COUNT(*) FROM files WHERE {ITEM} AND kind IN ('photo','video')"), [], |r| r.get(0))?;
        let placed: i64 = c.query_row("SELECT COUNT(*) FROM places", [], |r| r.get(0))?;
        let seen: i64 = c.query_row("SELECT COUNT(*) FROM vision", [], |r| r.get(0))?;
        Ok(serde_json::json!({
            "running": false,
            "photos": photos,
            "places": placed,
            "vision": seen,
            "pending": (photos - seen).max(0),
        }))
    })
}

pub fn run(db: &Db) -> Result<()> {
    places_pass(db)?;
    vision_pass(db)?;
    if db.setting("clip_enabled")?.as_deref() == Some("1") && clip::ready(&db.home) {
        clip_pass(db)?;
    }
    crate::albums::sync(db)?;
    crate::events::recompute(db, false)?;
    Ok(())
}

fn places_pass(db: &Db) -> Result<()> {
    let rows: Vec<(i64, f64, f64)> = db.with(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT f.id, f.lat, f.lon FROM files f LEFT JOIN places p ON p.file=f.id WHERE {ITEM} AND f.lat IS NOT NULL AND p.file IS NULL"
        ))?;
        let v = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.filter_map(|r| r.ok()).collect();
        Ok(v)
    })?;
    for (id, lat, lon) in rows {
        let hit = places::lookup(Some(lat), Some(lon));
        db.with(|c| {
            if let Some(h) = &hit {
                c.execute(
                    "INSERT OR REPLACE INTO places(file,city,region,country,cc) VALUES(?1,?2,?3,?4,?5)",
                    params![id, h.city, h.region, h.country, h.cc],
                )?;
                c.execute(
                    "UPDATE files SET city=?1, region=?2, country=?3 WHERE id=?4",
                    params![h.city, h.region, h.country, id],
                )?;
            } else {
                c.execute(
                    "INSERT OR REPLACE INTO places(file,city,region,country,cc) VALUES(?1,NULL,NULL,NULL,NULL)",
                    [id],
                )?;
            }
            Ok(())
        })?;
        refresh_fts(db, id)?;
    }
    Ok(())
}

fn vision_pass(db: &Db) -> Result<()> {
    let rows: Vec<(i64, i64, String, String, Option<String>)> = db.with(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT f.id, f.source, f.rel, f.kind, f.quick FROM files f LEFT JOIN vision v ON v.file=f.id WHERE {ITEM} AND f.kind IN ('photo','video') AND (v.file IS NULL OR v.quick IS NOT f.quick)"
        ))?;
        let v = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .filter_map(|r| r.ok())
            .collect();
        Ok(v)
    })?;
    for (id, source, rel, kind, quick) in rows {
        let path = file_path(db, source, &rel)?;
        let Some(path) = path else { continue };
        let analyze_path = if kind == "video" {
            path.clone()
        } else {
            path.clone()
        };
        let got = vision::analyze(std::path::Path::new(&analyze_path)).unwrap_or(json!({"labels": [], "ocr": ""}));
        let labels = got.get("labels").cloned().unwrap_or(json!([]));
        let ocr = got.get("ocr").and_then(|v| v.as_str()).unwrap_or("").to_string();
        db.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO vision(file,quick,labels,ocr,at) VALUES(?1,?2,?3,?4,?5)",
                params![id, quick, labels.to_string(), ocr, now()],
            )?;
            c.execute(
                "UPDATE files SET labels=?1, ocr=?2 WHERE id=?3",
                params![vision::labels_text(&labels), ocr, id],
            )?;
            Ok(())
        })?;
        refresh_fts(db, id)?;
    }
    Ok(())
}

fn clip_pass(db: &Db) -> Result<()> {
    let _ = db;
    Ok(())
}

fn file_path(db: &Db, source: i64, rel: &str) -> Result<Option<String>> {
    db.with(|c| {
        let src = c.query_row("SELECT volume, rel FROM sources WHERE id=?1", [source], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let Some(root) = drives::root(&src.0, &src.1, false) else { return Ok(None) };
        let p = root.join(rel);
        Ok(p.is_file().then(|| p.to_string_lossy().into()))
    })
}

pub fn refresh_fts(db: &Db, file_id: i64) -> Result<()> {
    db.with(|c| {
        c.execute("DELETE FROM smart_fts WHERE rowid=?1", [file_id])?;
        let row = c.query_row(
            "SELECT f.name, f.camera, f.taken, p.city, p.region, p.country, v.labels, v.ocr FROM files f LEFT JOIN places p ON p.file=f.id LEFT JOIN vision v ON v.file=f.id WHERE f.id=?1",
            [file_id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                ))
            },
        );
        if let Ok((name, camera, taken, city, region, country, labels, ocr)) = row {
            let place = [city, region, country].into_iter().flatten().collect::<Vec<_>>().join(" ");
            let labels = labels.unwrap_or_default();
            c.execute(
                "INSERT INTO smart_fts(rowid, name, camera, taken, place, labels, ocr) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![file_id, name.unwrap_or_default(), camera.unwrap_or_default(), taken.unwrap_or_default(), place, labels, ocr.unwrap_or_default()],
            )?;
        }
        Ok(())
    })
}
