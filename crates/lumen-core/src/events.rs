//! Auto-group photos into trips and events by time gaps and place.

use rusqlite::params;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

use crate::db::Db;
use crate::error::{Error, Result};
use crate::library::ITEM;

/// The most common value. A tie goes to the one seen first, so names don't change between runs.
fn most_common<T: Eq + std::hash::Hash + Clone>(items: impl Iterator<Item = T>) -> Option<T> {
    let mut seen: HashMap<T, (usize, usize)> = HashMap::new();
    for (i, k) in items.enumerate() {
        seen.entry(k).or_insert((0, i)).0 += 1;
    }
    seen.into_iter().max_by_key(|(_, (n, first))| (*n, std::cmp::Reverse(*first))).map(|(k, _)| k)
}

/// Two photos an hour apart are not an event.
const EVENT_MIN: usize = 6;

/// Close enough to home that it isn't a trip, even when the nearest town has another name.
const HOME_KM: f64 = 50.0;

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

#[derive(Clone, Debug)]
pub struct Photo {
    pub id: i64,
    pub taken: String,
    pub when: chrono::NaiveDateTime,
    pub city: Option<String>,
    pub region: Option<String>,
    pub country: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub kind: String,
    pub name: String,
}

pub fn parse_taken(value: &str) -> Option<chrono::NaiveDateTime> {
    let text = value.replace('Z', "");
    for fmt in ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S"] {
        if let Ok(d) = chrono::NaiveDateTime::parse_from_str(&text.chars().take(19).collect::<String>(), fmt) {
            return Some(d);
        }
    }
    chrono::NaiveDate::parse_from_str(&text.chars().take(10).collect::<String>(), "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
}

fn haversine(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let r = 6371.0;
    let p1 = lat1.to_radians();
    let p2 = lat2.to_radians();
    let dp = (lat2 - lat1).to_radians();
    let dl = (lon2 - lon1).to_radians();
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * r * a.sqrt().min(1.0).asin()
}

fn city_key(p: &Photo) -> Option<(String, String, String)> {
    p.city.as_ref().map(|c| (c.clone(), p.region.clone().unwrap_or_default(), p.country.clone().unwrap_or_default()))
}

pub fn home_of(photos: &[Photo]) -> Option<Value> {
    if let Some(key) = most_common(photos.iter().filter_map(city_key)) {
        let mut lats: Vec<f64> = photos.iter().filter(|p| city_key(p).as_ref() == Some(&key)).filter_map(|p| p.lat).collect();
        let mut lons: Vec<f64> = photos.iter().filter(|p| city_key(p).as_ref() == Some(&key)).filter_map(|p| p.lon).collect();
        lats.sort_by(|a, b| a.partial_cmp(b).unwrap());
        lons.sort_by(|a, b| a.partial_cmp(b).unwrap());
        return Some(json!({
            "city": key.0, "region": key.1, "country": key.2,
            "lat": lats.get(lats.len()/2), "lon": lons.get(lons.len()/2)
        }));
    }
    None
}

/// Whether a photo was taken away from home, or None when it doesn't say where it was taken.
fn is_away(photo: &Photo, home: &Value) -> Option<bool> {
    let n = |k: &str| home.get(k).and_then(|v| v.as_f64());
    if let (Some(lat), Some(lon), Some(hlat), Some(hlon)) = (photo.lat, photo.lon, n("lat"), n("lon")) {
        return Some(haversine(lat, lon, hlat, hlon) > HOME_KM);
    }
    let text = |k: &str| home.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    city_key(photo).map(|key| key != (text("city"), text("region"), text("country")))
}

fn same_place(a: &Photo, b: &Photo) -> bool {
    if let (Some(ka), Some(kb)) = (city_key(a), city_key(b)) {
        return ka == kb;
    }
    if let (Some(alat), Some(alon), Some(blat), Some(blon)) = (a.lat, a.lon, b.lat, b.lon) {
        return haversine(alat, alon, blat, blon) <= 80.0;
    }
    true
}

fn place_name(photos: &[Photo]) -> Option<String> {
    most_common(photos.iter().filter_map(|p| p.city.clone()))
}

pub fn name_for(place: Option<&str>, start: chrono::NaiveDateTime, end: chrono::NaiveDateTime) -> String {
    let when = if start.date() == end.date() {
        format!("{} {}, {}", MONTHS[start.month0() as usize], start.day(), start.year())
    } else if start.year() == end.year() && start.month() == end.month() {
        format!("{} {}", MONTHS[start.month0() as usize], start.year())
    } else if start.year() == end.year() {
        format!("{}–{} {}", MONTHS[start.month0() as usize], MONTHS[end.month0() as usize], start.year())
    } else {
        format!("{} {}–{} {}", MONTHS[start.month0() as usize], start.year(), MONTHS[end.month0() as usize], end.year())
    };
    match place {
        Some(p) => format!("{p}, {when}"),
        None => when,
    }
}

use chrono::Datelike;

pub fn cluster_events(photos: &[Photo]) -> Vec<Vec<Photo>> {
    if photos.is_empty() {
        return vec![];
    }
    let mut groups = Vec::new();
    let mut current = vec![photos[0].clone()];
    for p in photos.iter().skip(1) {
        let gap = p.when - current.last().unwrap().when;
        if gap > chrono::Duration::hours(4) || !same_place(current.last().unwrap(), p) {
            groups.push(current);
            current = vec![p.clone()];
        } else {
            current.push(p.clone());
        }
    }
    groups.push(current);
    groups.into_iter().filter(|g| g.len() >= EVENT_MIN).collect()
}

pub fn cluster_trips(photos: &[Photo], home: &Option<Value>) -> Vec<Vec<Photo>> {
    let Some(home) = home else { return vec![] };
    let mut trips: Vec<Vec<Photo>> = Vec::new();
    let mut current: Vec<Photo> = Vec::new();
    // Screenshots and saved pictures have no place. They belong to a trip only if the trip
    // carries on after them, and they never end one.
    let mut unplaced: Vec<Photo> = Vec::new();
    for p in photos {
        match is_away(p, home) {
            Some(true) => {
                if current.last().is_some_and(|prev| p.when - prev.when > chrono::Duration::hours(36)) {
                    trips.push(std::mem::take(&mut current));
                    unplaced.clear();
                }
                current.append(&mut unplaced);
                current.push(p.clone());
            }
            Some(false) => {
                unplaced.clear();
                if !current.is_empty() {
                    trips.push(std::mem::take(&mut current));
                }
            }
            None if !current.is_empty() => unplaced.push(p.clone()),
            None => {}
        }
    }
    if !current.is_empty() {
        trips.push(current);
    }
    trips
        .into_iter()
        .filter(|g| {
            let span = g.last().unwrap().when - g.first().unwrap().when;
            g.len() >= 3 && (span >= chrono::Duration::hours(3) || g.first().unwrap().when.date() != g.last().unwrap().when.date())
        })
        .collect()
}

fn record(kind: &str, group: &[Photo]) -> Value {
    let start = group[0].when;
    let end = group.last().unwrap().when;
    let place = place_name(group);
    json!({
        "kind": kind,
        "name": name_for(place.as_deref(), start, end),
        "start": group[0].taken,
        "end": group.last().unwrap().taken,
        "place": place,
        "city": place,
        "region": group.iter().find(|p| p.city == place).and_then(|p| p.region.clone()),
        "country": group.iter().find(|p| p.city == place).and_then(|p| p.country.clone()),
        "cover": group.iter().find(|p| p.kind == "photo").unwrap_or(&group[group.len()/2]).id,
        "count": group.len(),
        "ids": group.iter().map(|p| p.id).collect::<Vec<_>>(),
    })
}

pub fn group(mut photos: Vec<Photo>) -> Value {
    photos.sort_by(|a, b| a.when.cmp(&b.when).then(a.id.cmp(&b.id)));
    let home = home_of(&photos);
    let trips: Vec<Value> = cluster_trips(&photos, &home).iter().map(|g| record("trip", g)).collect();
    let events: Vec<Value> = cluster_events(&photos).iter().map(|g| record("event", g)).collect();
    json!({"home": home, "trips": trips, "events": events})
}

fn load(db: &Db) -> Result<Vec<Photo>> {
    db.with(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT id, taken, city, region, country, lat, lon, kind, name FROM files WHERE {ITEM} ORDER BY taken, id"
        ))?;
        let mut photos = Vec::new();
        for r in stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<f64>>(5)?,
                r.get::<_, Option<f64>>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        })? {
            let (id, taken, city, region, country, lat, lon, kind, name) = r?;
            let Some(taken) = taken else { continue };
            let Some(when) = parse_taken(&taken) else { continue };
            photos.push(Photo { id, taken, when, city, region, country, lat, lon, kind, name });
        }
        Ok(photos)
    })
}

fn signature(db: &Db) -> Result<String> {
    db.with(|c| {
        let mut h = Sha256::new();
        let mut stmt = c.prepare(&format!(
            "SELECT id, taken, city, lat, lon, state FROM files WHERE {ITEM} ORDER BY id"
        ))?;
        for r in stmt.query_map([], |r| {
            Ok(format!(
                "{}|{}|{}|{}|{}|{}\n",
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, Option<f64>>(3).ok().flatten().map(|x| x.to_string()).unwrap_or_default(),
                r.get::<_, Option<f64>>(4).ok().flatten().map(|x| x.to_string()).unwrap_or_default(),
                r.get::<_, String>(5)?,
            ))
        })? {
            h.update(r?.as_bytes());
        }
        Ok(hex::encode(h.finalize()))
    })
}

/// Trips and events are rebuilt when photos change. An ID taken from the first photo keeps an
/// open trip pointing at the same trip afterwards.
fn event_id(rec: &Value) -> Option<i64> {
    Some(rec["ids"].get(0)?.as_i64()? * 2 + i64::from(rec["kind"] == "trip"))
}

pub fn recompute(db: &Db, force: bool) -> Result<bool> {
    let sig = signature(db)?;
    if !force && db.setting("events_sig")?.as_deref() == Some(&sig) {
        return Ok(false);
    }
    let built = group(load(db)?);
    db.tx(|c| {
        c.execute("DELETE FROM event_items", [])?;
        c.execute("DELETE FROM events", [])?;
        for rec in built["trips"].as_array().into_iter().flatten().chain(built["events"].as_array().into_iter().flatten()) {
            c.execute(
                "INSERT INTO events(kind,name,start,end,place,city,region,country,cover,count,id) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![
                    rec["kind"].as_str(), rec["name"].as_str(), rec["start"].as_str(), rec["end"].as_str(),
                    rec["place"].as_str(), rec["city"].as_str(), rec["region"].as_str(), rec["country"].as_str(),
                    rec["cover"].as_i64(), rec["count"].as_i64(), event_id(rec)
                ],
            )?;
            let eid = c.last_insert_rowid();
            if let Some(ids) = rec["ids"].as_array() {
                for id in ids {
                    c.execute("INSERT INTO event_items(event,file) VALUES(?1,?2)", params![eid, id.as_i64()])?;
                }
            }
        }
        c.execute(
            "INSERT INTO settings(key,value) VALUES('events_sig',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [&sig],
        )?;
        Ok(())
    })?;
    db.bump();
    Ok(true)
}

pub fn listing(db: &Db, kind: Option<&str>) -> Result<Vec<Value>> {
    recompute(db, false)?;
    db.with(|c| {
        let sql = if kind.is_some() {
            "SELECT * FROM events WHERE kind=?1 ORDER BY start DESC, id DESC"
        } else {
            "SELECT * FROM events ORDER BY start DESC, id DESC"
        };
        let mut stmt = c.prepare(sql)?;
        let mut rows = Vec::new();
        let push = |r: &rusqlite::Row| -> rusqlite::Result<Value> {
            Ok(json!({
                "id": r.get::<_, i64>("id")?,
                "kind": r.get::<_, String>("kind")?,
                "name": r.get::<_, String>("name")?,
                "start": r.get::<_, String>("start")?,
                "end": r.get::<_, String>("end")?,
                "place": r.get::<_, Option<String>>("place")?,
                "city": r.get::<_, Option<String>>("city")?,
                "region": r.get::<_, Option<String>>("region")?,
                "country": r.get::<_, Option<String>>("country")?,
                "cover": r.get::<_, Option<i64>>("cover")?,
                "count": r.get::<_, i64>("count")?,
            }))
        };
        if let Some(k) = kind {
            for r in stmt.query_map([k], |r| push(r))? {
                rows.push(r?);
            }
        } else {
            for r in stmt.query_map([], |r| push(r))? {
                rows.push(r?);
            }
        }
        Ok(rows)
    })
}

pub fn one(db: &Db, eid: i64) -> Result<Value> {
    recompute(db, false)?;
    db.with(|c| {
        let mut item = c
            .query_row("SELECT * FROM events WHERE id=?1", [eid], |r| {
                Ok(json!({
                    "id": r.get::<_, i64>("id")?,
                    "kind": r.get::<_, String>("kind")?,
                    "name": r.get::<_, String>("name")?,
                    "start": r.get::<_, String>("start")?,
                    "end": r.get::<_, String>("end")?,
                    "place": r.get::<_, Option<String>>("place")?,
                    "cover": r.get::<_, Option<i64>>("cover")?,
                    "count": r.get::<_, i64>("count")?,
                }))
            })
            .map_err(|_| Error::msg("That trip or event is gone."))?;
        let mut stmt = c.prepare(&format!(
            "SELECT e.file FROM event_items e JOIN files f ON f.id=e.file WHERE e.event=?1 AND {ITEM} ORDER BY f.taken, f.id"
        ))?;
        let ids: Vec<i64> = stmt.query_map([eid], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        item["count"] = json!(ids.len());
        item["ids"] = json!(ids);
        Ok(item)
    })
}
