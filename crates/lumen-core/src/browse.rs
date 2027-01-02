//! Library timeline, item lookup, and On this day.

use chrono::{Datelike, NaiveDate};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use crate::albums;
use crate::db::Db;
use crate::drives;
use crate::error::{Error, Result};
use crate::library::{self, file_from_row, public, FileRow, ITEM};
use crate::search;

const WHEN: &str = "COALESCE(NULLIF(taken,''), strftime('%Y-%m-%dT%H:%M:%S', mtime/1000000000, 'unixepoch'))";
const DAY: &str = "substr(COALESCE(NULLIF(taken,''), strftime('%Y-%m-%dT%H:%M:%S', mtime/1000000000, 'unixepoch')),1,10)";

pub fn leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub fn on_this_day_keys(today: NaiveDate) -> Vec<(u32, u32)> {
    let mut keys = vec![(today.month(), today.day())];
    if today.month() == 2 && today.day() == 28 && !leap(today.year()) {
        keys.push((2, 29));
    }
    keys
}

fn online_ids(db: &Db) -> Result<std::collections::HashSet<i64>> {
    db.with(online_ids_conn)
}

fn online_ids_conn(c: &rusqlite::Connection) -> Result<std::collections::HashSet<i64>> {
    let mut stmt = c.prepare("SELECT id, volume, rel FROM sources")?;
    let mut set = std::collections::HashSet::new();
    for r in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))? {
        let (id, v, rel) = r?;
        if drives::root(&v, &rel, false).is_some() {
            set.insert(id);
        }
    }
    Ok(set)
}

fn browse_public(r: &FileRow, online: &std::collections::HashSet<i64>, drive: &str) -> Value {
    let mut item = public(r);
    item["offline"] = json!(!online.contains(&r.source));
    item["drive"] = json!(drive);
    item["alike"] = json!(r.similar.is_some() && r.is_extra == 0);
    item
}

pub fn count(db: &Db) -> Result<i64> {
    db.with(|c| Ok(c.query_row(&format!("SELECT COUNT(*) FROM files WHERE {ITEM}"), [], |r| r.get(0))?))
}

pub fn items(db: &Db, q: &str, offset: i64, limit: i64, day: Option<&str>) -> Result<Value> {
    let today = chrono::Local::now().date_naive();
    let (extra, args) = if q.trim().is_empty() {
        (String::new(), vec![])
    } else {
        search::clause(q, today, &[])
    };
    db.with(|c| {
        let mut sql = format!("SELECT * FROM files WHERE {ITEM}");
        if !extra.is_empty() {
            sql.push_str(" AND ");
            sql.push_str(&extra);
        }
        if day.is_some() {
            sql.push_str(&format!(" AND {DAY}=?"));
        }
        let count_sql = sql.replacen("SELECT *", "SELECT COUNT(*)", 1);
        let mut count_args: Vec<&dyn rusqlite::ToSql> = args.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        let day_owned = day.map(|d| d.to_string());
        if let Some(d) = &day_owned {
            count_args.push(d);
        }
        let total: i64 = c.query_row(&count_sql, rusqlite::params_from_iter(count_args.iter().copied()), |r| r.get(0))?;
        sql.push_str(&format!(" ORDER BY {WHEN} DESC, id DESC LIMIT ? OFFSET ?"));
        let mut stmt = c.prepare(&sql)?;
        let mut qargs: Vec<Box<dyn rusqlite::ToSql>> = args.iter().map(|s| Box::new(s.clone()) as Box<dyn rusqlite::ToSql>).collect();
        if let Some(d) = day_owned {
            qargs.push(Box::new(d));
        }
        qargs.push(Box::new(limit.max(1)));
        qargs.push(Box::new(offset.max(0)));
        let refs: Vec<&dyn rusqlite::ToSql> = qargs.iter().map(|b| b.as_ref()).collect();
        let online = online_ids_conn(c)?;
        let names: std::collections::HashMap<i64, String> = {
            let mut ns = c.prepare("SELECT id, name FROM sources")?;
            let mapped = ns.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            mapped.filter_map(|r| r.ok()).collect()
        };
        let mut items = Vec::new();
        for r in stmt.query_map(refs.as_slice(), file_from_row)? {
            let r = r?;
            let drive = names.get(&r.source).cloned().unwrap_or_else(|| "Removed drive".into());
            items.push(browse_public(&r, &online, &drive));
        }
        Ok(json!({"items": items, "total": total, "offset": offset}))
    })
}

pub fn timeline(db: &Db, q: &str) -> Result<Value> {
    let today = chrono::Local::now().date_naive();
    let (extra, args) = if q.trim().is_empty() { (String::new(), vec![]) } else { search::clause(q, today, &[]) };
    db.with(|c| {
        let mut sql = format!(
            "SELECT substr({WHEN},1,4) y, substr({WHEN},6,2) m, {DAY} d, COUNT(*) n FROM files WHERE {ITEM}"
        );
        if !extra.is_empty() {
            sql.push_str(" AND ");
            sql.push_str(&extra);
        }
        sql.push_str(" GROUP BY 1,2,3 ORDER BY 1 DESC, 2 DESC, 3 DESC");
        let mut stmt = c.prepare(&sql)?;
        let refs: Vec<&dyn rusqlite::ToSql> = args.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        let mut years: Vec<Value> = Vec::new();
        for r in stmt.query_map(refs.as_slice(), |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?))
        })? {
            let (y, m, d, n) = r?;
            if years.last().and_then(|v| v["year"].as_str()) != Some(y.as_str()) {
                years.push(json!({"year": y, "count": 0, "months": []}));
            }
            let yi = years.len() - 1;
            years[yi]["count"] = json!(years[yi]["count"].as_i64().unwrap() + n);
            let month = format!("{y}-{m}");
            let months = years[yi]["months"].as_array_mut().unwrap();
            if months.last().and_then(|v| v["month"].as_str()) != Some(month.as_str()) {
                months.push(json!({"month": month, "count": 0, "days": []}));
            }
            let mi = months.len() - 1;
            months[mi]["count"] = json!(months[mi]["count"].as_i64().unwrap() + n);
            months[mi]["days"].as_array_mut().unwrap().push(json!({"day": d, "count": n}));
        }
        let total: i64 = years.iter().map(|y| y["count"].as_i64().unwrap_or(0)).sum();
        Ok(json!({"years": years, "total": total}))
    })
}

pub fn item(db: &Db, fid: i64) -> Result<Value> {
    let r = db.with(|c| {
        c.query_row(&format!("SELECT * FROM files WHERE id=?1 AND {ITEM}"), [fid], file_from_row)
            .optional()?
            .ok_or_else(|| Error::msg("That photo is no longer in the library."))
    })?;
    let src = db.with(|c| {
        Ok(c.query_row("SELECT name, volume, rel FROM sources WHERE id=?1", [r.source], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
        }).optional()?)
    })?;
    let online = online_ids(db)?;
    let drive = src.as_ref().map(|s| s.0.clone()).unwrap_or_else(|| "Removed drive".into());
    let mut out = browse_public(&r, &online, &drive);
    out["path"] = json!(format!("{drive} / {}", r.rel));
    let root = src.as_ref().and_then(|s| drives::root(&s.1, &s.2, false));
    out["original"] = json!(root.is_some());
    if root.is_none() {
        out["offline_message"] = json!(format!("Plug in {drive} to open the original."));
    }
    out["fav"] = json!(albums::is_fav(db, &r)?);
    out["album_list"] = json!(albums::albums_for(db, &r)?);
    let kids: Vec<Value> = db.with(|c| {
        let mut stmt = c.prepare("SELECT id, name, kind, rel, size FROM files WHERE parent=?1 AND state='ok'")?;
        let v = stmt
            .query_map([fid], |k| {
                Ok(json!({"id": k.get::<_, i64>(0)?, "name": k.get::<_, String>(1)?, "kind": k.get::<_, String>(2)?, "rel": k.get::<_, String>(3)?, "size": k.get::<_, i64>(4)?}))
            })?
            .filter_map(|x| x.ok())
            .collect();
        Ok(v)
    })?;
    out["parts"] = json!(kids);
    if let Some(gid) = r.similar {
        if r.is_extra == 0 {
            out["alike_items"] = library::similar_group(db, gid)?["items"].clone();
        }
    }
    Ok(out)
}

pub fn on_this_day(db: &Db, today: NaiveDate) -> Result<Value> {
    let keys = on_this_day_keys(today);
    let year = today.year();
    db.with(|c| {
        let mut bits = Vec::new();
        let mut args: Vec<String> = Vec::new();
        for (month, day) in &keys {
            bits.push(format!("(substr({DAY},6,2)=? AND substr({DAY},9,2)=? AND substr({DAY},1,4)<?)"));
            args.push(format!("{month:02}"));
            args.push(format!("{day:02}"));
            args.push(year.to_string());
        }
        let sql = format!("SELECT * FROM files WHERE {ITEM} AND ({}) ORDER BY {WHEN} DESC, id DESC", bits.join(" OR "));
        let mut stmt = c.prepare(&sql)?;
        let refs: Vec<&dyn rusqlite::ToSql> = args.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        let online = online_ids_conn(c)?;
        let names: std::collections::HashMap<i64, String> = {
            let mut ns = c.prepare("SELECT id, name FROM sources")?;
            let mapped = ns.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            mapped.filter_map(|r| r.ok()).collect()
        };
        let mut years: Vec<Value> = Vec::new();
        for r in stmt.query_map(refs.as_slice(), file_from_row)? {
            let r = r?;
            let y = r.taken.as_deref().unwrap_or("").chars().take(4).collect::<String>();
            if years.last().and_then(|v| v["year"].as_str()) != Some(y.as_str()) {
                years.push(json!({"year": y, "count": 0, "items": []}));
            }
            let yi = years.len() - 1;
            let drive = names.get(&r.source).cloned().unwrap_or_else(|| "Removed drive".into());
            years[yi]["items"].as_array_mut().unwrap().push(browse_public(&r, &online, &drive));
            years[yi]["count"] = json!(years[yi]["count"].as_i64().unwrap() + 1);
        }
        let total: i64 = years.iter().map(|y| y["count"].as_i64().unwrap_or(0)).sum();
        Ok(json!({"today": today.to_string(), "years": years, "total": total}))
    })
}

pub fn original_path(db: &Db, fid: i64) -> Result<(FileRow, String)> {
    let r = db.with(|c| {
        c.query_row("SELECT * FROM files WHERE id=?1", [fid], file_from_row)
            .optional()?
            .ok_or_else(|| Error::msg("That photo is no longer in the library."))
    })?;
    let src = db.with(|c| {
        c.query_row("SELECT name, volume, rel FROM sources WHERE id=?1", [r.source], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
        })
        .optional()?
        .ok_or_else(|| Error::msg("That drive is no longer in the list."))
    })?;
    let root = drives::root(&src.1, &src.2, false).ok_or_else(|| Error::msg(format!("Plug in {} to open the original.", src.0)))?;
    let path = root.join(&r.rel);
    if !path.is_file() {
        return Err(Error::msg(format!("Plug in {} to open the original.", src.0)));
    }
    Ok((r, path.to_string_lossy().into()))
}

#[allow(dead_code)]
fn _p() {
    let _ = params![1];
}
