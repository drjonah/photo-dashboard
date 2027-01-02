//! Grouping files into items, picking keepers, piles, and keep/delete decisions.

use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::db::Db;
use crate::drives;
use crate::error::{Error, Result};
use crate::media;

pub const ITEM: &str = "state='ok' AND parent IS NULL AND kind!='sidecar'";
pub const OPEN: &str = "state='ok' AND parent IS NULL AND kind!='sidecar' AND protected=0 AND decision IS NULL";
const LIVE_MAX: f64 = 6.0;

fn edit_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)^(IMG_)E(\d+)$").unwrap())
}

pub fn alike_sql() -> String {
    format!(
        "similar IS NOT NULL AND similar IN (SELECT similar FROM files WHERE {ITEM} AND is_extra=0 AND similar IS NOT NULL GROUP BY similar HAVING COUNT(*)>1)"
    )
}

pub fn pile_pred(pile: &str) -> Option<String> {
    let alike = alike_sql();
    Some(match pile {
        "dup" => "is_extra=1".into(),
        "sim" => format!("is_extra=0 AND {alike}"),
        "shot" => "is_extra=0 AND shot=1".into(),
        "rest" => format!("is_extra=0 AND shot=0 AND NOT ({alike})"),
        _ => return None,
    })
}

#[derive(Clone, Debug)]
pub struct FileRow {
    pub id: i64,
    pub source: i64,
    pub rel: String,
    pub dir: String,
    pub name: String,
    pub ext: String,
    pub size: i64,
    pub mtime: i64,
    pub quick: Option<String>,
    pub full: Option<String>,
    pub kind: String,
    pub shot: i64,
    pub taken: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration: Option<f64>,
    pub camera: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub parent: Option<i64>,
    pub live: i64,
    pub edited: i64,
    pub item_size: i64,
    pub members: String,
    pub state: String,
    pub protected: i64,
    pub decision: Option<String>,
    pub copies: i64,
    pub is_extra: i64,
    pub safe_extra: i64,
    pub keeper: Option<i64>,
    pub phash: Option<String>,
    pub similar: Option<i64>,
    pub city: Option<String>,
    pub region: Option<String>,
    pub country: Option<String>,
    pub labels: Option<String>,
    pub ocr: Option<String>,
    pub fav: i64,
    pub albums: String,
    pub placeholder: Option<String>,
}

pub fn file_from_row(r: &rusqlite::Row) -> rusqlite::Result<FileRow> {
    Ok(FileRow {
        id: r.get("id")?,
        source: r.get("source")?,
        rel: r.get("rel")?,
        dir: r.get("dir")?,
        name: r.get("name")?,
        ext: r.get("ext")?,
        size: r.get("size")?,
        mtime: r.get("mtime")?,
        quick: r.get("quick")?,
        full: r.get("full")?,
        kind: r.get("kind")?,
        shot: r.get("shot")?,
        taken: r.get("taken")?,
        width: r.get("width")?,
        height: r.get("height")?,
        duration: r.get("duration")?,
        camera: r.get("camera")?,
        lat: r.get("lat")?,
        lon: r.get("lon")?,
        parent: r.get("parent")?,
        live: r.get("live")?,
        edited: r.get("edited")?,
        item_size: r.get("item_size")?,
        members: r.get::<_, Option<String>>("members")?.unwrap_or_default(),
        state: r.get("state")?,
        protected: r.get("protected")?,
        decision: r.get("decision")?,
        copies: r.get("copies")?,
        is_extra: r.get("is_extra")?,
        safe_extra: r.get("safe_extra")?,
        keeper: r.get("keeper")?,
        phash: r.get("phash")?,
        similar: r.get("similar")?,
        city: r.get("city").ok().flatten(),
        region: r.get("region").ok().flatten(),
        country: r.get("country").ok().flatten(),
        labels: r.get("labels").ok().flatten(),
        ocr: r.get("ocr").ok().flatten(),
        fav: r.get::<_, Option<i64>>("fav")?.unwrap_or(0),
        albums: r.get::<_, Option<String>>("albums")?.unwrap_or_default(),
        placeholder: r.get("placeholder").ok().flatten(),
    })
}

pub fn public(r: &FileRow) -> Value {
    json!({
        "id": r.id, "source": r.source, "dir": r.dir, "name": r.name, "kind": r.kind,
        "taken": r.taken, "width": r.width, "height": r.height, "duration": r.duration,
        "live": r.live, "edited": r.edited, "shot": r.shot, "camera": r.camera,
        "lat": r.lat, "lon": r.lon, "copies": r.copies, "is_extra": r.is_extra,
        "safe_extra": r.safe_extra, "keeper": r.keeper, "decision": r.decision,
        "protected": r.protected, "similar": r.similar, "size": r.item_size,
        "placeholder": r.placeholder, "fav": r.fav != 0, "albums": r.albums,
        "city": r.city, "region": r.region, "country": r.country,
        "quick": r.quick, "full": r.full, "rel": r.rel,
    })
}

pub fn bundle(db: &Db, source: i64, folder: &str) -> Result<()> {
    db.tx(|c| {
        let mut stmt = c.prepare("SELECT * FROM files WHERE source=?1 AND dir=?2 AND state='ok'")?;
        let rows: Vec<FileRow> = stmt
            .query_map(params![source, folder], file_from_row)?
            .filter_map(|r| r.ok())
            .collect();
        let mut by_stem: HashMap<String, Vec<&FileRow>> = HashMap::new();
        for r in &rows {
            let stem = PathStem::of(&r.name);
            by_stem.entry(stem).or_default().push(r);
        }
        let only = |stem: &str, kinds: &[&str]| -> Option<&FileRow> {
            let found: Vec<_> = by_stem
                .get(stem)
                .into_iter()
                .flatten()
                .filter(|r| kinds.contains(&r.kind.as_str()))
                .copied()
                .collect();
            if found.len() == 1 {
                Some(found[0])
            } else {
                None
            }
        };
        let mut parent: HashMap<i64, i64> = HashMap::new();
        let mut live = HashSet::new();
        let mut edited = HashSet::new();
        for r in &rows {
            let stem = PathStem::of(&r.name);
            if r.kind == "photo" {
                if let Some(caps) = edit_re().captures(&stem) {
                    let orig_stem = format!("IMG_{}", &caps[2]);
                    if let Some(orig) = only(&orig_stem, &["photo"]) {
                        if orig.taken == r.taken {
                            parent.insert(r.id, orig.id);
                            edited.insert(orig.id);
                        }
                    }
                }
            } else if r.kind == "video" && r.duration.unwrap_or(0.0) > 0.0 && r.duration.unwrap_or(99.0) <= LIVE_MAX {
                if let Some(still) = only(&stem, &["photo"]) {
                    if still.ext != ".png" && only(&stem, &["video"]).is_some() {
                        parent.insert(r.id, still.id);
                        live.insert(still.id);
                    }
                }
            } else if r.kind == "sidecar" {
                if let Some(owner) = only(&stem, &["photo"]).or_else(|| only(&stem, &["video"])) {
                    parent.insert(r.id, owner.id);
                }
            }
        }
        let keys: Vec<i64> = parent.keys().copied().collect();
        for k in keys {
            while let Some(&p) = parent.get(&k) {
                if let Some(&gp) = parent.get(&p) {
                    parent.insert(k, gp);
                } else {
                    break;
                }
            }
        }
        let mut kids: HashMap<i64, Vec<&FileRow>> = HashMap::new();
        for r in &rows {
            if let Some(&p) = parent.get(&r.id) {
                kids.entry(p).or_default().push(r);
            }
        }
        for r in &rows {
            let p = parent.get(&r.id).copied();
            let group: Vec<&FileRow> = if p.is_some() {
                vec![]
            } else {
                let mut g = vec![r];
                if let Some(ch) = kids.get(&r.id) {
                    g.extend(ch.iter().copied());
                }
                g
            };
            let mut ids: Vec<i64> = group.iter().map(|x| x.id).collect();
            ids.sort();
            let members = ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
            let decision = if p.is_none() && (r.members.is_empty() || r.members == members) {
                r.decision.clone()
            } else {
                None
            };
            let is_live = live.contains(&r.id) || kids.get(&r.id).map(|ch| ch.iter().any(|k| live.contains(&k.id))).unwrap_or(false);
            let item_size: i64 = group.iter().map(|x| x.size).sum();
            c.execute(
                "UPDATE files SET parent=?1, live=?2, edited=?3, item_size=?4, members=?5, decision=?6 WHERE id=?7",
                params![p, is_live as i64, edited.contains(&r.id) as i64, item_size, members, decision, r.id],
            )?;
        }
        Ok(())
    })
}

struct PathStem;
impl PathStem {
    fn of(name: &str) -> String {
        std::path::Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(name)
            .to_uppercase()
    }
}

pub fn apply_rules(db: &Db, source: i64) -> Result<()> {
    db.tx(|c| {
        let mut stmt = c.prepare("SELECT dir, rule FROM rules WHERE source=?1")?;
        let rules: Vec<(String, String)> = stmt
            .query_map([source], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(|r| r.ok())
            .collect();
        let skip: Vec<_> = rules.iter().filter(|r| r.1 == "skip").map(|r| r.0.clone()).collect();
        let keep: Vec<_> = rules.iter().filter(|r| r.1 == "protect").map(|r| r.0.clone()).collect();
        let mut dirs = c.prepare("SELECT DISTINCT dir FROM files WHERE source=?1 AND state='ok'")?;
        let dir_list: Vec<String> = dirs.query_map([source], |r| r.get(0))?.filter_map(|r| r.ok()).collect();
        for d in dir_list {
            if skip.iter().any(|s| drives::inside(&d, s)) {
                c.execute("DELETE FROM files WHERE source=?1 AND dir=?2 AND state='ok'", params![source, d])?;
                continue;
            }
            let p = keep.iter().any(|k| drives::inside(&d, k));
            c.execute(
                "UPDATE files SET protected=?1, decision=CASE WHEN ?1 AND decision='delete' THEN NULL ELSE decision END WHERE source=?2 AND dir=?3 AND state='ok'",
                params![p as i64, source, d],
            )?;
        }
        Ok(())
    })
}

pub fn regroup(db: &Db) -> Result<()> {
    db.tx(|c| {
        c.execute(
            &format!("UPDATE files SET copies=1, is_extra=0, safe_extra=0, keeper=NULL WHERE {ITEM}"),
            [],
        )?;
        let mut stmt = c.prepare(&format!(
            "SELECT * FROM files WHERE {ITEM} AND full IN (SELECT full FROM files WHERE {ITEM} AND full IS NOT NULL GROUP BY full HAVING COUNT(*)>1)"
        ))?;
        let members: Vec<FileRow> = stmt.query_map([], file_from_row)?.filter_map(|r| r.ok()).collect();
        if !members.is_empty() {
            pick_keepers(c, &members)?;
        }
        Ok(())
    })?;
    db.bump();
    Ok(())
}

fn pick_keepers(c: &Connection, members: &[FileRow]) -> Result<()> {
    let mut position = HashMap::new();
    {
        let mut stmt = c.prepare("SELECT id, position FROM sources")?;
        for r in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
            let (id, pos) = r?;
            position.insert(id, pos);
        }
    }
    let mut chosen = HashMap::new();
    {
        let mut stmt = c.prepare("SELECT full, file FROM keepers")?;
        for r in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (f, id) = r?;
            chosen.insert(f, id);
        }
    }
    let mut content: HashMap<i64, HashSet<String>> = HashMap::new();
    for m in members {
        content.insert(m.id, HashSet::from([m.full.clone().unwrap_or_default()]));
    }
    for m in members {
        let mut stmt = c.prepare("SELECT id, full FROM files WHERE state='ok' AND parent=?1")?;
        for r in stmt.query_map([m.id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)))? {
            let (id, full) = r?;
            content.get_mut(&m.id).unwrap().insert(full.unwrap_or_else(|| format!("unread:{id}")));
        }
    }
    let mut groups: HashMap<String, Vec<&FileRow>> = HashMap::new();
    for m in members {
        groups.entry(m.full.clone().unwrap_or_default()).or_default().push(m);
    }
    for (full, g) in groups {
        let rank = |m: &FileRow| {
            let covers = g.iter().filter(|o| content[&o.id].is_subset(&content[&m.id])).count();
            (
                m.decision.as_deref() == Some("delete"),
                m.id != *chosen.get(&full).unwrap_or(&-1),
                -(covers as i64),
                m.protected == 0,
                *position.get(&m.source).unwrap_or(&999),
                m.rel.len() as i64,
                m.rel.clone(),
            )
        };
        let keeper = g.iter().min_by_key(|m| rank(m)).unwrap();
        for m in &g {
            let extra = m.id != keeper.id && m.protected == 0;
            let safe = extra
                && keeper.decision.as_deref() != Some("delete")
                && content[&m.id].is_subset(&content[&keeper.id]);
            c.execute(
                "UPDATE files SET copies=?1, is_extra=?2, safe_extra=?3, keeper=?4 WHERE id=?5",
                params![g.len() as i64, extra as i64, safe as i64, keeper.id, m.id],
            )?;
        }
    }
    Ok(())
}

pub fn regroup_similar(db: &Db) -> Result<()> {
    let rows: Vec<(i64, String)> = db.with(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT id, phash FROM files WHERE {ITEM} AND kind='photo' AND phash IS NOT NULL"
        ))?;
        let v = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(|r| r.ok())
            .collect();
        Ok(v)
    })?;
    let mut parent: HashMap<i64, i64> = rows.iter().map(|(id, _)| (*id, *id)).collect();
    fn find(parent: &mut HashMap<i64, i64>, mut x: i64) -> i64 {
        while parent[&x] != x {
            let p = parent[&x];
            parent.insert(x, parent[&p]);
            x = parent[&x];
        }
        x
    }
    for i in 0..rows.len() {
        for j in i + 1..rows.len() {
            if crate::phash::alike(&rows[i].1, &rows[j].1) {
                let ra = find(&mut parent, rows[i].0);
                let rb = find(&mut parent, rows[j].0);
                if ra != rb {
                    parent.insert(rb, ra);
                }
            }
        }
    }
    let mut groups: HashMap<i64, Vec<i64>> = HashMap::new();
    let ids: Vec<i64> = parent.keys().copied().collect();
    for i in ids {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    db.tx(|c| {
        c.execute(&format!("UPDATE files SET similar=NULL WHERE {ITEM}"), [])?;
        for members in groups.values() {
            if members.len() < 2 {
                continue;
            }
            let gid = *members.iter().min().unwrap();
            for id in members {
                c.execute("UPDATE files SET similar=?1 WHERE id=?2", params![gid, id])?;
            }
        }
        Ok(())
    })?;
    db.bump();
    Ok(())
}

pub fn decide(db: &Db, ids: &[i64], decision: Option<&str>, all_copies: bool) -> Result<i64> {
    if !matches!(decision, None | Some("keep") | Some("delete")) {
        return Err(Error::msg("decision"));
    }
    let n = db.tx(|c| {
        let mut rows = by_ids(c, ids)?;
        rows.retain(|r| r.state == "ok" && r.parent.is_none());
        if all_copies {
            let keys: HashSet<String> = rows.iter().filter(|r| r.full.is_some() && r.copies > 1).filter_map(|r| r.full.clone()).collect();
            let mut seen: HashSet<i64> = rows.iter().map(|r| r.id).collect();
            for k in keys {
                let mut stmt = c.prepare(&format!("SELECT * FROM files WHERE {ITEM} AND full=?1"))?;
                for r in stmt.query_map([&k], file_from_row)? {
                    let r = r?;
                    if !seen.contains(&r.id) && r.decision.as_deref() != decision {
                        seen.insert(r.id);
                        rows.push(r);
                    }
                }
            }
        }
        rows.retain(|r| r.decision.as_deref() != decision && !(r.protected != 0 && decision == Some("delete")));
        if rows.is_empty() {
            return Ok(0);
        }
        let batch: i64 = c.query_row("SELECT MAX(batch) FROM history", [], |r| r.get::<_, Option<i64>>(0))?.unwrap_or(0) + 1;
        for r in &rows {
            c.execute("INSERT INTO history VALUES(?1,?2,?3)", params![batch, r.id, r.decision])?;
            c.execute("UPDATE files SET decision=?1 WHERE id=?2", params![decision, r.id])?;
        }
        pick_keepers_after(c, &rows)?;
        Ok(rows.len() as i64)
    })?;
    db.bump();
    Ok(n)
}

fn pick_keepers_after(c: &Connection, changed: &[FileRow]) -> Result<()> {
    let keys: Vec<String> = changed.iter().filter_map(|r| r.full.clone()).collect();
    if keys.is_empty() {
        return Ok(());
    }
    c.execute(
        &format!("UPDATE files SET copies=1, is_extra=0, safe_extra=0, keeper=NULL WHERE {ITEM}"),
        [],
    )?;
    let mut stmt = c.prepare(&format!(
        "SELECT * FROM files WHERE {ITEM} AND full IN (SELECT full FROM files WHERE {ITEM} AND full IS NOT NULL GROUP BY full HAVING COUNT(*)>1)"
    ))?;
    let members: Vec<FileRow> = stmt.query_map([], file_from_row)?.filter_map(|r| r.ok()).collect();
    if !members.is_empty() {
        pick_keepers(c, &members)?;
    }
    let _ = keys;
    Ok(())
}

pub fn undo(db: &Db) -> Result<i64> {
    let n = db.tx(|c| {
        let b: Option<i64> = c.query_row("SELECT MAX(batch) FROM history", [], |r| r.get(0))?;
        let Some(b) = b else { return Ok(0) };
        let mut stmt = c.prepare(
            "SELECT h.file, h.prev, f.full, f.protected FROM history h JOIN files f ON f.id=h.file WHERE h.batch=?1 AND f.state='ok' AND f.parent IS NULL",
        )?;
        let rows: Vec<(i64, Option<String>, Option<String>, i64)> = stmt
            .query_map([b], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .filter_map(|r| r.ok())
            .collect();
        for (file, prev, _, protected) in &rows {
            let prev = if *protected != 0 && prev.as_deref() == Some("delete") {
                None
            } else {
                prev.clone()
            };
            c.execute("UPDATE files SET decision=?1 WHERE id=?2", params![prev, file])?;
        }
        c.execute("DELETE FROM history WHERE batch=?1", [b])?;
        Ok(rows.len() as i64)
    })?;
    regroup(db)?;
    Ok(n)
}

pub fn set_keeper(db: &Db, file_id: i64) -> Result<()> {
    db.tx(|c| {
        let r = c
            .query_row(&format!("SELECT * FROM files WHERE id=?1 AND {ITEM}"), [file_id], file_from_row)
            .optional()?;
        let Some(r) = r else { return Err(Error::msg("That copy is no longer in the library.")) };
        let Some(full) = r.full.clone() else { return Err(Error::msg("That copy is no longer in the library.")) };
        c.execute("INSERT OR REPLACE INTO keepers VALUES(?1,?2)", params![full, file_id])?;
        c.execute("UPDATE files SET decision=NULL WHERE id=?1 AND decision='delete'", [file_id])?;
        Ok(())
    })?;
    regroup(db)
}

pub fn set_similar_keep(db: &Db, file_id: i64) -> Result<()> {
    db.tx(|c| {
        let r = c
            .query_row(&format!("SELECT * FROM files WHERE id=?1 AND {ITEM}"), [file_id], file_from_row)
            .optional()?;
        let Some(r) = r else { return Err(Error::msg("That photo is no longer in a similar group.")) };
        if r.similar.is_none() || r.is_extra != 0 {
            return Err(Error::msg("That photo is no longer in a similar group."));
        }
        c.execute("INSERT OR REPLACE INTO similar_keepers VALUES(?1,?2)", params![r.similar, file_id])?;
        c.execute("UPDATE files SET decision=NULL WHERE id=?1 AND decision='delete'", [file_id])?;
        Ok(())
    })?;
    db.bump();
    Ok(())
}

pub fn mark_extras(db: &Db, keys: &[String]) -> Result<i64> {
    let mut ids = Vec::new();
    db.with(|c| {
        for k in keys {
            let mut stmt = c.prepare(&format!(
                "SELECT id FROM files WHERE {OPEN} AND full=?1 AND is_extra=1 AND safe_extra=1"
            ))?;
            for r in stmt.query_map([k], |r| r.get::<_, i64>(0))? {
                ids.push(r?);
            }
        }
        Ok(())
    })?;
    decide(db, &ids, Some("delete"), false)
}

pub fn similar_group(db: &Db, gid: i64) -> Result<Value> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT f.* FROM files f JOIN sources s ON s.id=f.source WHERE f.state='ok' AND f.parent IS NULL AND f.kind!='sidecar' AND f.is_extra=0 AND f.similar=?1 ORDER BY s.position, f.rel",
        )?;
        let rows: Vec<FileRow> = stmt.query_map([gid], file_from_row)?.filter_map(|r| r.ok()).collect();
        if rows.is_empty() {
            return Ok(json!({"key": format!("s:{gid}"), "items": [], "similar": true}));
        }
        let mut position = HashMap::new();
        {
            let mut ps = c.prepare("SELECT id, position FROM sources")?;
            for r in ps.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
                let (id, pos) = r?;
                position.insert(id, pos);
            }
        }
        let chosen: Option<i64> = c
            .query_row("SELECT file FROM similar_keepers WHERE grp=?1", [gid], |r| r.get(0))
            .optional()?;
        let rank = |m: &FileRow| {
            let px = m.width.unwrap_or(0) * m.height.unwrap_or(0);
            (
                m.decision.as_deref() == Some("delete"),
                m.id != chosen.unwrap_or(-1),
                -px,
                m.live == 0,
                m.edited != 0,
                *position.get(&m.source).unwrap_or(&999),
                m.rel.len(),
                m.rel.clone(),
            )
        };
        let keep = rows.iter().min_by_key(|m| rank(m)).unwrap();
        let mut items: Vec<Value> = rows
            .iter()
            .map(|r| {
                let mut o = public(r);
                o["keeper"] = json!(keep.id);
                o["is_extra"] = json!(if r.id != keep.id { 1 } else { 0 });
                o["safe_extra"] = json!(0);
                o
            })
            .collect();
        items.sort_by_key(|o| (o["id"] != keep.id, o["rel"].as_str().unwrap_or("").to_string()));
        Ok(json!({"key": format!("s:{gid}"), "items": items, "similar": true}))
    })
}

pub fn mark_similar_others(db: &Db, key: &str) -> Result<i64> {
    let gid: i64 = key.trim_start_matches("s:").parse().map_err(|_| Error::msg("bad group"))?;
    let g = similar_group(db, gid)?;
    let items = g["items"].as_array().cloned().unwrap_or_default();
    let keep = items.iter().find(|i| i["id"] == i["keeper"]).and_then(|i| i["id"].as_i64());
    let ids: Vec<i64> = items
        .iter()
        .filter(|i| i["id"].as_i64() != keep && i["decision"].is_null() && i["protected"].as_i64() == Some(0))
        .filter_map(|i| i["id"].as_i64())
        .collect();
    decide(db, &ids, Some("delete"), false)
}

fn by_ids(c: &Connection, ids: &[i64]) -> Result<Vec<FileRow>> {
    let mut out = Vec::new();
    for id in ids {
        if let Some(r) = c
            .query_row("SELECT * FROM files WHERE id=?1", [id], file_from_row)
            .optional()?
        {
            out.push(r);
        }
    }
    Ok(out)
}

pub fn counts(db: &Db) -> Result<Value> {
    db.with(|c| {
        let mut out = serde_json::Map::new();
        for p in ["dup", "sim", "shot", "rest"] {
            let pred = pile_pred(p).unwrap();
            let sql = format!("SELECT COUNT(*), COALESCE(SUM(item_size),0) FROM files WHERE {OPEN} AND {pred}");
            let (n, b): (i64, i64) = c.query_row(&sql, [], |r| Ok((r.get(0)?, r.get(1)?)))?;
            out.insert(p.into(), json!({"count": n, "bytes": b}));
        }
        let (n, b): (i64, i64) = c.query_row(
            &format!("SELECT COUNT(*), COALESCE(SUM(item_size),0) FROM files WHERE {ITEM} AND decision='delete'"),
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        out.insert("marked".into(), json!({"count": n, "bytes": b}));
        Ok(Value::Object(out))
    })
}

pub fn pile_sql(pile: &str, f: &Value) -> (String, Vec<rusqlite::types::Value>) {
    use rusqlite::types::Value as V;
    let mut where_ = vec![if pile == "marked" {
        format!("{ITEM} AND decision='delete'")
    } else if pile == "library" {
        ITEM.to_string()
    } else {
        OPEN.to_string()
    }];
    let mut args: Vec<V> = Vec::new();
    if let Some(pred) = pile_pred(pile) {
        where_.push(pred);
    }
    if let Some(ids) = f.get("sources").and_then(|v| v.as_array()) {
        if ids.is_empty() {
            where_.push("0".into());
        } else {
            let marks = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            where_.push(format!("source IN ({marks})"));
            for id in ids {
                args.push(V::Integer(id.as_i64().unwrap_or(0)));
            }
        }
    }
    if let Some(folder) = f.get("folder").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        where_.push("instr(lower(dir), lower(?))>0".into());
        args.push(V::Text(folder.into()));
    }
    if let Some(from) = f.get("from").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        where_.push("taken>=?".into());
        args.push(V::Text(from.into()));
    }
    if let Some(to) = f.get("to").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        where_.push("substr(taken,1,10)<=?".into());
        args.push(V::Text(to.into()));
    }
    if let Some(kind) = f.get("kind").and_then(|v| v.as_str()) {
        if kind == "photo" || kind == "video" {
            where_.push("kind=?".into());
            args.push(V::Text(kind.into()));
        }
    }
    if let Some(min) = f.get("min_size").and_then(|v| v.as_i64()).filter(|n| *n > 0) {
        where_.push("item_size>=?".into());
        args.push(V::Integer(min));
    }
    match f.get("camera").and_then(|v| v.as_str()) {
        Some("-") => where_.push("camera IS NULL".into()),
        Some(cam) if !cam.is_empty() => {
            where_.push("camera=?".into());
            args.push(V::Text(cam.into()));
        }
        _ => {}
    }
    match f.get("place").and_then(|v| v.as_str()) {
        Some("yes") => where_.push("lat IS NOT NULL".into()),
        Some("no") => where_.push("lat IS NULL".into()),
        _ => {}
    }
    if f.get("safe").and_then(|v| v.as_bool()).unwrap_or(false) || f.get("safe").and_then(|v| v.as_i64()) == Some(1) {
        where_.push("safe_extra=1".into());
    }
    if let Some(q) = f.get("q").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        let today = chrono::Local::now().date_naive();
        let (extra, extra_args) = crate::search::clause(q, today, &[]);
        if !extra.is_empty() {
            where_.push(extra);
            for a in extra_args {
                args.push(V::Text(a));
            }
        }
    }
    (where_.join(" AND "), args)
}

fn sort_sql(sort: &str) -> &'static str {
    match sort {
        "new" => "taken DESC, id DESC",
        "old" => "taken, id",
        _ => "item_size DESC, id",
    }
}

pub fn items(db: &Db, pile: &str, offset: i64, limit: i64) -> Result<Value> {
    items_filtered(db, pile, &json!({}), "big", offset, limit)
}

pub fn items_filtered(db: &Db, pile: &str, f: &Value, sort: &str, offset: i64, limit: i64) -> Result<Value> {
    let (w, args) = pile_sql(pile, f);
    db.with(|c| {
        let total: i64 = c.query_row(
            &format!("SELECT COUNT(*) FROM files WHERE {w}"),
            rusqlite::params_from_iter(args.iter()),
            |r| r.get(0),
        )?;
        let mut stmt = c.prepare(&format!(
            "SELECT * FROM files WHERE {w} ORDER BY {} LIMIT ? OFFSET ?",
            sort_sql(sort)
        ))?;
        let mut qargs = args.clone();
        qargs.push(rusqlite::types::Value::Integer(limit.max(1)));
        qargs.push(rusqlite::types::Value::Integer(offset.max(0)));
        let rows: Vec<FileRow> = stmt
            .query_map(rusqlite::params_from_iter(qargs.iter()), file_from_row)?
            .filter_map(|r| r.ok())
            .collect();
        let mut out: Vec<Value> = rows.iter().map(public).collect();
        let keepers: Vec<i64> = rows.iter().filter_map(|r| r.keeper).collect();
        let mut where_kept = HashMap::new();
        for id in keepers {
            if let Some(k) = c.query_row("SELECT source, dir FROM files WHERE id=?1", [id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            }).optional()? {
                where_kept.insert(id, k);
            }
        }
        for o in &mut out {
            if let Some(kid) = o["keeper"].as_i64() {
                if let Some((src, dir)) = where_kept.get(&kid) {
                    o["keeper_source"] = json!(src);
                    o["keeper_dir"] = json!(dir);
                }
            }
        }
        Ok(json!({"items": out, "total": total}))
    })
}

pub fn groups(db: &Db, similar: bool, offset: i64, limit: i64) -> Result<Value> {
    groups_filtered(db, similar, &json!({}), "big", offset, limit)
}

pub fn groups_filtered(db: &Db, similar: bool, f: &Value, sort: &str, offset: i64, limit: i64) -> Result<Value> {
    let pile = if similar { "sim" } else { "dup" };
    let (w, args) = pile_sql(pile, f);
    let order = match sort {
        "new" => "MAX(taken) DESC",
        "old" => "MIN(taken)",
        _ => "MAX(item_size)*COUNT(*) DESC",
    };
    let key_col = if similar { "similar" } else { "full" };
    let raw = db.with(|c| {
        let total: i64 = c.query_row(
            &format!("SELECT COUNT(DISTINCT {key_col}) FROM files WHERE {w}"),
            rusqlite::params_from_iter(args.iter()),
            |r| r.get(0),
        )?;
        let mut stmt = c.prepare(&format!(
            "SELECT {key_col} FROM files WHERE {w} GROUP BY {key_col} ORDER BY {order}, {key_col} LIMIT ? OFFSET ?"
        ))?;
        let mut qargs = args.clone();
        qargs.push(rusqlite::types::Value::Integer(limit.max(1)));
        qargs.push(rusqlite::types::Value::Integer(offset.max(0)));
        if similar {
            let keys: Vec<i64> = stmt
                .query_map(rusqlite::params_from_iter(qargs.iter()), |r| r.get(0))?
                .filter_map(|r| r.ok())
                .collect();
            return Ok(json!({"total": total, "keys": keys}));
        }
        let keys: Vec<String> = stmt
            .query_map(rusqlite::params_from_iter(qargs.iter()), |r| r.get(0))?
            .filter_map(|r| r.ok())
            .collect();
        let mut groups = Vec::new();
        for k in keys {
            let mut gs = c.prepare(
                "SELECT f.* FROM files f JOIN sources s ON s.id=f.source WHERE f.state='ok' AND f.parent IS NULL AND f.kind!='sidecar' AND f.full=?1 ORDER BY f.id!=f.keeper, s.position, f.rel",
            )?;
            let items: Vec<Value> = gs.query_map([&k], file_from_row)?.filter_map(|r| r.ok()).map(|r| public(&r)).collect();
            groups.push(json!({"key": k, "items": items}));
        }
        Ok(json!({"total": total, "groups": groups}))
    })?;
    if similar {
        let keys = raw["keys"].as_array().cloned().unwrap_or_default();
        let mut groups = Vec::new();
        for k in keys {
            if let Some(id) = k.as_i64() {
                groups.push(similar_group(db, id)?);
            }
        }
        return Ok(json!({"total": raw["total"], "groups": groups}));
    }
    Ok(raw)
}

pub fn cameras(db: &Db, pile: &str) -> Result<Value> {
    let (w, args) = pile_sql(pile, &json!({}));
    db.with(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT camera, COUNT(*) n FROM files WHERE {w} GROUP BY camera ORDER BY n DESC LIMIT 40"
        ))?;
        let rows: Vec<Value> = stmt
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok(json!({"camera": r.get::<_, Option<String>>(0)?, "n": r.get::<_, i64>(1)?}))
            })?
            .filter_map(|r| r.ok())
            .collect();
        Ok(json!(rows))
    })
}

pub fn points(db: &Db, pile: &str, f: &Value, cell: f64) -> Result<Value> {
    let (w, mut args) = pile_sql(pile, f);
    let cell = cell.max(1e-5);
    args.push(rusqlite::types::Value::Real(cell * 0.7));
    args.push(rusqlite::types::Value::Real(cell));
    db.with(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT AVG(lat) lat, AVG(lon) lon, COUNT(*) n, MAX(id) id FROM files WHERE {w} AND lat IS NOT NULL GROUP BY CAST((lat+90)/? AS INT), CAST((lon+180)/? AS INT) ORDER BY n DESC LIMIT 400"
        ))?;
        let rows: Vec<Value> = stmt
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok(json!({"lat": r.get::<_, f64>(0)?, "lon": r.get::<_, f64>(1)?, "n": r.get::<_, i64>(2)?, "id": r.get::<_, i64>(3)?}))
            })?
            .filter_map(|r| r.ok())
            .collect();
        Ok(json!(rows))
    })
}

pub fn extent(db: &Db, pile: &str, f: &Value) -> Result<Value> {
    let (w, args) = pile_sql(pile, f);
    db.with(|c| {
        c.query_row(
            &format!("SELECT COUNT(*) total, COUNT(lat) n, MIN(lon) west, MIN(lat) south, MAX(lon) east, MAX(lat) north FROM files WHERE {w}"),
            rusqlite::params_from_iter(args.iter()),
            |r| {
                Ok(json!({
                    "total": r.get::<_, i64>(0)?,
                    "n": r.get::<_, i64>(1)?,
                    "west": r.get::<_, Option<f64>>(2)?,
                    "south": r.get::<_, Option<f64>>(3)?,
                    "east": r.get::<_, Option<f64>>(4)?,
                    "north": r.get::<_, Option<f64>>(5)?,
                }))
            },
        )
        .map_err(Into::into)
    })
}

pub fn storage(db: &Db) -> Result<HashMap<i64, Value>> {
    db.with(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT source, is_extra, shot, SUM(item_size) b FROM files WHERE {ITEM} GROUP BY 1,2,3"
        ))?;
        let mut out: HashMap<i64, (i64, i64, i64)> = HashMap::new();
        for r in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)))? {
            let (source, extra, shot, bytes) = r?;
            let e = out.entry(source).or_insert((0, 0, 0));
            if extra != 0 {
                e.0 += bytes;
            } else if shot != 0 {
                e.1 += bytes;
            } else {
                e.2 += bytes;
            }
        }
        Ok(out
            .into_iter()
            .map(|(k, (dup, shot, rest))| (k, json!({"dup": dup, "shot": shot, "rest": rest})))
            .collect())
    })
}

fn ancestors(dir: &str) -> Vec<String> {
    if dir.is_empty() {
        return vec![String::new()];
    }
    let mut out = vec![String::new()];
    let mut cur = String::new();
    for part in dir.split('/') {
        if !cur.is_empty() {
            cur.push('/');
        }
        cur.push_str(part);
        out.push(cur.clone());
    }
    out
}

pub fn folder_matches(db: &Db) -> Result<Vec<Value>> {
    db.with(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT id, source, dir, keeper, safe_extra, item_size, decision FROM files WHERE {ITEM} AND decision IS NOT 'delete'"
        ))?;
        let rows: Vec<(i64, i64, String, Option<i64>, i64, i64, Option<String>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?
            .filter_map(|r| r.ok())
            .collect();
        let at: HashMap<i64, (i64, String)> = rows.iter().map(|r| (r.0, (r.1, r.2.clone()))).collect();
        let mut total: HashMap<(i64, String), i64> = HashMap::new();
        let mut clear: HashMap<(i64, String), i64> = HashMap::new();
        let mut size: HashMap<(i64, String), i64> = HashMap::new();
        let mut partner: HashMap<(i64, String), HashMap<(i64, String), i64>> = HashMap::new();
        for r in &rows {
            let k = if r.4 != 0 && r.6.is_none() { r.3.and_then(|id| at.get(&id).cloned()) } else { None };
            for a in ancestors(&r.2) {
                let f = (r.1, a.clone());
                *total.entry(f.clone()).or_insert(0) += 1;
                if let Some(ref keeper) = k {
                    if !(keeper.0 == r.1 && drives::inside(&keeper.1, &a)) {
                        *clear.entry(f.clone()).or_insert(0) += 1;
                        *size.entry(f.clone()).or_insert(0) += r.5;
                        *partner.entry(f).or_default().entry(keeper.clone()).or_insert(0) += 1;
                    }
                }
            }
        }
        let mut ranked: Vec<_> = clear.iter().map(|(f, n)| (f.clone(), *n)).collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then(b.0 .1.len().cmp(&a.0 .1.len())));
        let mut out = Vec::new();
        for (f, n) in ranked {
            if n < 3 || n * 2 < *total.get(&f).unwrap_or(&0) {
                continue;
            }
            if out.iter().any(|o: &Value| {
                o["source"] == f.0
                    && (drives::inside(o["dir"].as_str().unwrap_or(""), &f.1)
                        || drives::inside(&f.1, o["dir"].as_str().unwrap_or("")))
            }) {
                continue;
            }
            let partners = partner.get(&f).cloned().unwrap_or_default();
            let ((ks, kd), _) = partners.iter().max_by_key(|(_, n)| *n).map(|(k, n)| (k.clone(), *n)).unwrap_or(((0, String::new()), 0));
            out.push(json!({
                "source": f.0, "dir": f.1, "total": total.get(&f).copied().unwrap_or(0),
                "clear": n, "bytes": size.get(&f).copied().unwrap_or(0),
                "keeper_source": ks, "keeper_dir": kd, "keeper_folders": partners.len()
            }));
        }
        Ok(out)
    })
}

fn folder_rows(db: &Db, source: i64, folder: &str) -> Result<Vec<FileRow>> {
    db.with(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT * FROM files WHERE {ITEM} AND source=?1 AND decision IS NOT 'delete' ORDER BY taken, id"
        ))?;
        let rows: Vec<FileRow> = stmt
            .query_map([source], file_from_row)?
            .filter_map(|r| r.ok())
            .filter(|r| drives::inside(&r.dir, folder))
            .collect();
        Ok(rows)
    })
}

pub fn folder_detail(db: &Db, source: i64, folder: &str, limit: i64) -> Result<Value> {
    let rows = folder_rows(db, source, folder)?;
    let mut kept = HashMap::new();
    for r in &rows {
        if let Some(k) = r.keeper {
            if let Ok(row) = db.with(|c| Ok(c.query_row("SELECT * FROM files WHERE id=?1", [k], file_from_row).optional()?)) {
                if let Some(row) = row {
                    kept.insert(k, row);
                }
            }
        }
    }
    let mut pairs = Vec::new();
    let mut clear = 0i64;
    let mut size = 0i64;
    for r in &rows {
        let k = r.keeper.and_then(|id| kept.get(&id));
        let ok = r.safe_extra != 0
            && r.decision.is_none()
            && k.is_some()
            && !k.is_some_and(|k| k.source == source && drives::inside(&k.dir, folder));
        if ok {
            clear += 1;
            size += r.item_size;
        }
        if (pairs.len() as i64) < limit {
            let why = if ok {
                "copy"
            } else if r.copies == 1 {
                "only"
            } else if r.protected != 0 {
                "protected"
            } else {
                "kept"
            };
            pairs.push(json!({"item": public(r), "keeper": if ok { k.map(public) } else { None }, "why": why}));
        }
    }
    Ok(json!({"source": source, "dir": folder, "total": rows.len(), "clear": clear, "bytes": size, "pairs": pairs}))
}

pub fn mark_folder(db: &Db, source: i64, folder: &str) -> Result<i64> {
    let rows = folder_rows(db, source, folder)?;
    let mut kept = HashMap::new();
    for r in &rows {
        if let Some(k) = r.keeper {
            if let Ok(Some(row)) = db.with(|c| Ok(c.query_row("SELECT * FROM files WHERE id=?1", [k], file_from_row).optional()?)) {
                kept.insert(k, row);
            }
        }
    }
    let ids: Vec<i64> = rows
        .iter()
        .filter(|r| {
            r.safe_extra != 0
                && r.decision.is_none()
                && r.keeper.is_some_and(|k| {
                    kept.get(&k).is_some_and(|kept| !(kept.source == source && drives::inside(&kept.dir, folder)))
                })
        })
        .map(|r| r.id)
        .collect();
    decide(db, &ids, Some("delete"), false)
}

#[allow(dead_code)]
fn _media() {
    let _ = media::PHOTO;
}
