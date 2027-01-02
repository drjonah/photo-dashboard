//! Grouping files into items, picking keepers, piles, and keep/delete decisions.

use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::dates;
use crate::db::Db;
use crate::drives;
use crate::error::{Error, Result};
use crate::films::{self, Film};
use crate::phash::{Alike, Print};
use crate::recommend;
use crate::settings::Settings;

pub const ITEM: &str = "state='ok' AND parent IS NULL AND kind!='sidecar'";
/// One of each photo: what the library shows, so that backups don't fill it with repeats.
pub const ONE: &str = "state='ok' AND parent IS NULL AND kind!='sidecar' AND is_extra=0";
pub const OPEN: &str = "state='ok' AND parent IS NULL AND kind!='sidecar' AND protected=0 AND decision IS NULL";
/// Put aside to decide later, so it is in no other pile.
const LATER: &str = "state='ok' AND parent IS NULL AND kind!='sidecar' AND protected=0 AND decision='later'";
/// The month a photo was taken in, only the year when no more is known, or nothing when its date isn't known.
const MONTH: &str = "CASE WHEN dated='folder-year' THEN substr(taken,1,4) WHEN taken GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]*' THEN substr(taken,1,7) ELSE '' END";
const LIVE_MAX: f64 = 6.0;

/// The clip of a live photo that can go while the photo stays. A short video with the same name can
/// also come from another camera, so both have to be from the same moment, and say so
/// themselves: a guessed date can be the same for everything in a folder.
pub const CLIP: &str = "state='ok' AND parent IS NOT NULL AND kind='video' AND protected=0 AND EXISTS (SELECT 1 FROM files p
  WHERE p.id=files.parent AND p.state='ok' AND p.kind='photo' AND p.decision IS NOT 'delete'
    AND p.dated IS NULL AND files.dated IS NULL AND abs(strftime('%s', p.taken)-strftime('%s', files.taken))<=10)";
/// Clips waiting to be deleted. With the whole photo staged, its clip is a part of that.
pub const STAGED_CLIP: &str = "state='ok' AND parent IS NOT NULL AND decision='delete' AND EXISTS (SELECT 1 FROM files p
  WHERE p.id=files.parent AND p.state='ok' AND p.decision IS NOT 'delete')";
/// The size of a photo with all its parts, or of a part on its own.
const BYTES: &str = "CASE WHEN parent IS NULL THEN item_size ELSE size END";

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
        "rest" | "rest_all" => format!("is_extra=0 AND shot=0 AND NOT ({alike})"),
        // What is suggested is a part of "rest", not a pile beside it.
        "ideas" => format!("is_extra=0 AND shot=0 AND {} AND NOT ({alike})", crate::recommend::ideas_sql()),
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
    /// Where `taken` comes from when it is a guess. See `dates`.
    pub dated: Option<String>,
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

impl FileRow {
    pub fn moment(&self) -> Option<String> {
        dates::moment(self.taken.clone(), self.dated.as_deref(), self.mtime)
    }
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
        dated: r.get("dated")?,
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
        "taken": r.taken, "dated": r.dated, "width": r.width, "height": r.height, "duration": r.duration,
        "live": r.live, "edited": r.edited, "shot": r.shot, "camera": r.camera,
        "lat": r.lat, "lon": r.lon, "copies": r.copies, "is_extra": r.is_extra,
        "safe_extra": r.safe_extra, "keeper": r.keeper, "decision": r.decision,
        "protected": r.protected, "similar": r.similar, "size": if r.parent.is_some() { r.size } else { r.item_size },
        "clip": r.kind == "video" && r.parent.is_some(),
        "placeholder": r.placeholder.clone().or_else(|| r.phash.as_deref().and_then(crate::phash::color_of)), "fav": r.fav != 0, "albums": r.albums,
        "city": r.city, "region": r.region, "country": r.country,
        "quick": r.quick, "full": r.full, "rel": r.rel,
    })
}

pub fn bundle(db: &Db, source: i64, folder: &str) -> Result<()> {
    db.tx(|c| {
        let mut stmt = c.prepare("SELECT * FROM files WHERE source=?1 AND dir=?2 AND state='ok'")?;
        let rows: Vec<FileRow> = stmt
            .query_map(params![source, folder], file_from_row)?
            .collect::<rusqlite::Result<_>>()?;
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
                        if orig.moment() == r.moment() {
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
            let same = if p.is_some() { p == r.parent } else { r.members.is_empty() || r.members == members };
            let decision = if same {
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

/// A part of a photo was taken away or put back, so what is known about the whole changes. The
/// choice made about the photo stays.
pub(crate) fn part_changed(c: &Connection, file: i64) -> Result<()> {
    c.execute(
        "UPDATE files SET
           live=EXISTS(SELECT 1 FROM files k WHERE k.parent=files.id AND k.state='ok' AND k.kind='video'),
           item_size=size+(SELECT COALESCE(SUM(k.size),0) FROM files k WHERE k.parent=files.id AND k.state='ok'),
           members=(SELECT group_concat(id) FROM (SELECT k.id FROM files k WHERE (k.id=files.id OR k.parent=files.id) AND k.state='ok' ORDER BY k.id))
         WHERE state='ok' AND id=(SELECT parent FROM files WHERE id=?1)",
        [file],
    )?;
    Ok(())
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
            .collect::<rusqlite::Result<_>>()?;
        let skip: Vec<_> = rules.iter().filter(|r| r.1 == "skip").map(|r| r.0.clone()).collect();
        let keep: Vec<_> = rules.iter().filter(|r| r.1 == "protect").map(|r| r.0.clone()).collect();
        let mut dirs = c.prepare("SELECT DISTINCT dir FROM files WHERE source=?1 AND state='ok'")?;
        let dir_list: Vec<String> = dirs.query_map([source], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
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
            &format!("UPDATE files SET copies=1, is_extra=0, safe_extra=0, keeper=NULL WHERE {ITEM} AND (copies!=1 OR is_extra!=0 OR safe_extra!=0 OR keeper IS NOT NULL)"),
            [],
        )?;
        let mut stmt = c.prepare(&format!(
            "SELECT * FROM files WHERE {ITEM} AND full IN (SELECT full FROM files WHERE {ITEM} AND full IS NOT NULL GROUP BY full HAVING COUNT(*)>1)"
        ))?;
        let members: Vec<FileRow> = stmt.query_map([], file_from_row)?.collect::<rusqlite::Result<_>>()?;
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
    let mut top: HashMap<i64, String> = HashMap::new();
    {
        let mut stmt = c.prepare("SELECT id, position, rel FROM sources")?;
        for r in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get(2)?)))? {
            let (id, pos, rel) = r?;
            position.insert(id, pos);
            top.insert(id, rel);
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
        let mut stmt = c.prepare_cached("SELECT id, full FROM files WHERE state='ok' AND parent=?1")?;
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
                // Deleting the copy that knows the date would lose it.
                !dates::tells_the_day(m, top.get(&m.source).map_or("", String::as_str)),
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
    // Photos are grouped after a scan and videos in the background, so this could run twice at once.
    static ONE_AT_A_TIME: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock();
    let (prints, films, before) = db.with(|c| {
        let mut stmt = c.prepare(&format!("SELECT id, phash, similar, taken, kind, duration, dated, mtime FROM files WHERE {ITEM} AND phash IS NOT NULL"))?;
        let (mut prints, mut films) = (Vec::new(), Vec::new());
        let mut before: HashMap<i64, i64> = HashMap::new();
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (id, phash): (i64, String) = (r.get(0)?, r.get(1)?);
            let taken = dates::moment(r.get(3)?, r.get::<_, Option<String>>(6)?.as_deref(), r.get(7)?);
            if r.get::<_, String>(4)? == "video" {
                films.extend(Film::parse(id, &phash, r.get(5)?, taken.as_deref()));
            } else {
                prints.extend(Print::parse(id, &phash, taken.as_deref()));
            }
            if let Some(g) = r.get(2)? {
                before.insert(id, g);
            }
        }
        Ok((prints, films, before))
    })?;
    let how = Settings::load(db)?.similar;
    let mut after: HashMap<i64, i64> = HashMap::new();
    for group in crate::phash::groups(prints, how).into_iter().chain(films::groups(films, how)) {
        for id in &group {
            after.insert(*id, group[0]);
        }
    }
    db.tx(|c| {
        let mut set = c.prepare("UPDATE files SET similar=?1 WHERE id=?2")?;
        for id in before.keys().filter(|id| !after.contains_key(id)) {
            set.execute(params![None::<i64>, id])?;
        }
        for (id, g) in after.iter().filter(|(id, g)| before.get(id) != Some(g)) {
            set.execute(params![g, id])?;
        }
        Ok(())
    })?;
    db.bump();
    Ok(())
}

pub fn decide(db: &Db, ids: &[i64], decision: Option<&str>, all_copies: bool) -> Result<i64> {
    if !matches!(decision, None | Some("keep") | Some("delete") | Some("later")) {
        return Err(Error::msg("decision"));
    }
    let n = db.tx(|c| {
        let mut rows = by_ids(c, ids)?;
        let mut once = HashSet::new();
        rows.retain(|r| r.state == "ok" && once.insert(r.id));
        let (parts, mut rows): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r.parent.is_some());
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
        rows.extend(clips(c, &parts, decision)?);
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

/// The clips among these parts that can be decided on, and the same clips in other copies of the
/// photo. If one copy kept its clip, it would no longer be a copy of the others.
fn clips(c: &Connection, parts: &[FileRow], decision: Option<&str>) -> Result<Vec<FileRow>> {
    let which = if decision == Some("delete") { CLIP } else { "state='ok' AND kind='video' AND parent IS NOT NULL" };
    let mut one = c.prepare_cached(&format!("SELECT * FROM files WHERE id=?1 AND {which}"))?;
    let mut copies = c.prepare_cached(&format!(
        "SELECT * FROM files WHERE full=?1 AND id!=?2 AND {which} AND (SELECT o.full FROM files o WHERE o.id=files.parent)=(SELECT o.full FROM files o WHERE o.id=?3)"
    ))?;
    let mut out: Vec<FileRow> = Vec::new();
    let mut seen = HashSet::new();
    // Clips have no pile to wait in until later.
    for part in parts.iter().filter(|_| decision != Some("later")) {
        let Some(clip) = one.query_row([part.id], file_from_row).optional()? else { continue };
        let others: Vec<FileRow> = copies.query_map(params![clip.full, clip.id, clip.parent], file_from_row)?.collect::<rusqlite::Result<_>>()?;
        out.extend(others.into_iter().chain([clip]).filter(|r| seen.insert(r.id)));
    }
    Ok(out)
}

/// A mark can change which copy is kept, but only among copies of the same picture.
fn pick_keepers_after(c: &Connection, changed: &[FileRow]) -> Result<()> {
    let keys: HashSet<&String> = changed.iter().filter_map(|r| r.full.as_ref()).collect();
    for key in keys {
        let mut stmt = c.prepare_cached(&format!("SELECT * FROM files WHERE {ITEM} AND full=?1"))?;
        let members: Vec<FileRow> = stmt.query_map([key], file_from_row)?.collect::<rusqlite::Result<_>>()?;
        if members.len() > 1 {
            pick_keepers(c, &members)?;
        }
    }
    Ok(())
}

pub fn undo(db: &Db) -> Result<i64> {
    let n = db.tx(|c| {
        let b: Option<i64> = c.query_row("SELECT MAX(batch) FROM history", [], |r| r.get(0))?;
        let Some(b) = b else { return Ok(0) };
        let mut stmt = c.prepare(
            "SELECT h.file, h.prev, f.full, f.protected FROM history h JOIN files f ON f.id=h.file WHERE h.batch=?1 AND f.state='ok'",
        )?;
        let rows: Vec<(i64, Option<String>, Option<String>, i64)> = stmt
            .query_map([b], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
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
    db.read(|c| {
        let mut stmt = c.prepare(
            "SELECT f.* FROM files f JOIN sources s ON s.id=f.source WHERE f.state='ok' AND f.parent IS NULL AND f.kind!='sidecar' AND f.is_extra=0 AND f.similar=?1 ORDER BY s.position, f.rel",
        )?;
        let rows: Vec<FileRow> = stmt.query_map([gid], file_from_row)?.collect::<rusqlite::Result<_>>()?;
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
        let quality = recommend::for_rows(c, &rows)?;
        let shots = recommend::Shots::compare(&rows, &quality);
        let small = recommend::small(&rows);
        let eyes = crate::closeup::closed_eyes(c, &rows)?;
        let closed = |id: i64| eyes.as_ref().and_then(|e| e.1.get(&id)).copied().unwrap_or(0);
        let rank = |m: &FileRow| {
            let px = m.width.unwrap_or(0) * m.height.unwrap_or(0);
            (
                m.decision.as_deref() == Some("delete"),
                m.id != chosen.unwrap_or(-1),
                m.fav == 0,
                small.contains(&m.id),
                shots.as_ref().is_some_and(|s| !s.good(m.id)),
                -px,
                m.kind == "video" && m.camera.is_none(), // sent or exported, and not the recording itself
                m.live == 0,
                m.edited != 0,
                m.dated.is_some(), // one that says when it was taken
                -m.item_size, // same dimensions: the less compressed one
                (*position.get(&m.source).unwrap_or(&999), m.rel.len(), m.rel.clone()),
            )
        };
        let keep = rows.iter().min_by_key(|m| rank(m)).unwrap();
        let why = recommend::reasons(&rows, keep, chosen, &quality, shots.as_ref());
        let mut items: Vec<Value> = rows
            .iter()
            .map(|r| {
                let mut o = public(r);
                o["keeper"] = json!(keep.id);
                o["is_extra"] = json!(if r.id != keep.id { 1 } else { 0 });
                o["reason"] = json!(why.get(&r.id));
                o["safe_extra"] = json!(0);
                o["closed"] = json!(closed(r.id));
                o
            })
            .collect();
        items.sort_by_key(|o| (o["id"] != keep.id, o["rel"].as_str().unwrap_or("").to_string()));
        Ok(json!({"key": format!("s:{gid}"), "items": items, "similar": true, "faces": eyes.map(|e| e.0)}))
    })
}

pub fn mark_similar_others(db: &Db, key: &str) -> Result<i64> {
    let gid: i64 = key.trim_start_matches("s:").parse().map_err(|_| Error::msg("bad group"))?;
    let g = similar_group(db, gid)?;
    let items = g["items"].as_array().cloned().unwrap_or_default();
    let keep = items.iter().find(|i| i["id"] == i["keeper"]).and_then(|i| i["id"].as_i64());
    let Some(keep) = keep else { return Ok(0) };
    let others: Vec<i64> = items
        .iter()
        .filter(|i| i["decision"].is_null() && i["protected"].as_i64() == Some(0) && i["fav"] != true)
        .filter_map(|i| i["id"].as_i64())
        .filter(|id| *id != keep)
        .collect();
    // A group forms around its centre, and the kept photo may not be that one. Only mark
    // photos that look like the photo being kept.
    let (others, kept) = db.with(|c| Ok((by_ids(c, &others)?, by_ids(c, &[keep])?)))?;
    let Some(kept) = kept.first() else { return Ok(0) };
    let how = Settings::load(db)?.similar;
    let ids: Vec<i64> = others.iter().filter(|r| alike(r, kept, how)).map(|r| r.id).collect();
    decide(db, &ids, Some("delete"), false)
}

fn alike(a: &FileRow, b: &FileRow, how: Alike) -> bool {
    let both = if a.kind == "video" {
        let film = |r: &FileRow| Film::parse(r.id, r.phash.as_deref()?, r.duration, r.moment().as_deref());
        film(a).zip(film(b)).map(|(a, b)| a.alike(&b, how))
    } else {
        let print = |r: &FileRow| Print::parse(r.id, r.phash.as_deref()?, r.moment().as_deref());
        print(a).zip(print(b)).map(|(a, b)| a.alike(&b, how))
    };
    both.unwrap_or(false)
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
    db.read(|c| {
        let mut out = serde_json::Map::new();
        for p in ["dup", "sim", "shot", "rest", "ideas"] {
            let pred = pile_pred(p).unwrap();
            let sql = format!("SELECT COUNT(*), COALESCE(SUM(item_size),0) FROM files WHERE {OPEN} AND {pred}");
            let (n, b): (i64, i64) = c.query_row(&sql, [], |r| Ok((r.get(0)?, r.get(1)?)))?;
            out.insert(p.into(), json!({"count": n, "bytes": b}));
        }
        let clips = format!("{CLIP} AND decision IS NULL AND (SELECT p.is_extra FROM files p WHERE p.id=files.parent)=0");
        for (pile, which) in [("live", clips), ("marked", format!("(({ITEM} AND decision='delete') OR ({STAGED_CLIP}))")), ("later", LATER.to_string())] {
            let (n, b): (i64, i64) =
                c.query_row(&format!("SELECT COUNT(*), COALESCE(SUM({BYTES}),0) FROM files WHERE {which}"), [], |r| Ok((r.get(0)?, r.get(1)?)))?;
            out.insert(pile.into(), json!({"count": n, "bytes": b}));
        }
        Ok(Value::Object(out))
    })
}

pub fn pile_sql(pile: &str, f: &Value) -> (String, Vec<rusqlite::types::Value>) {
    use rusqlite::types::Value as V;
    if pile == "live" {
        // The clips themselves, found by what is known about their photos.
        let (photos, args) = pile_sql("library", f);
        return (format!("{CLIP} AND decision IS NULL AND parent IN (SELECT id FROM files WHERE {photos} AND is_extra=0)"), args);
    }
    let mut where_ = vec![if pile == "staged" {
        format!("(({ITEM} AND decision='delete') OR ({STAGED_CLIP}) OR id IN (SELECT item FROM trash WHERE status='moved'))")
    } else if pile == "library" {
        // Asked about certain drives, show all that is on them.
        if f.get("sources").is_some_and(|v| v.is_array()) { ITEM } else { ONE }.to_string()
    } else if pile == "later" {
        LATER.to_string()
    } else if pile == "rest_all" {
        // With what was decided already.
        format!("{ITEM} AND protected=0")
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
        where_.push(format!("{}<=?", dates::LAST_DAY));
        args.push(V::Text(to.into()));
    }
    if let Some(month) = f.get("month").and_then(|v| v.as_str()) {
        where_.push(format!("{MONTH}=?"));
        args.push(V::Text(month.into()));
    }
    match f.get("kind").and_then(|v| v.as_str()) {
        Some(kind @ ("photo" | "video")) => {
            where_.push("kind=?".into());
            args.push(V::Text(kind.into()));
        }
        Some("live") => where_.push("live=1".into()),
        Some("shot") => where_.push("shot=1".into()),
        // Left out of the library, but not of a search.
        None if f["hide_shots"] == true && f["q"].as_str().is_none_or(|q| q.trim().is_empty()) => where_.push("shot=0".into()),
        _ => {}
    }
    if let Some(city) = f.get("city").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        where_.push("city=?".into());
        args.push(V::Text(city.into()));
    }
    if let Some(b) = f.get("box").and_then(|v| v.as_array()).filter(|b| b.len() == 4) {
        // west, south, east, north
        let n = |i: usize| b[i].as_f64().unwrap_or(0.0);
        where_.push("lat BETWEEN ? AND ?".into());
        args.extend([V::Real(n(1)), V::Real(n(3))]);
        // A box across the date line has its west side east of its east side.
        where_.push(if n(0) <= n(2) { "lon BETWEEN ? AND ?" } else { "(lon>=? OR lon<=?)" }.into());
        args.extend([V::Real(n(0)), V::Real(n(2))]);
    }
    if f.get("fav").and_then(|v| v.as_bool()) == Some(true) {
        where_.push("fav=1".into());
    }
    if let Some(id) = f.get("album").and_then(|v| v.as_i64()) {
        where_.push(crate::albums::in_album(id));
    }
    if let Some(id) = f.get("person").and_then(|v| v.as_i64()) {
        where_.push(crate::people::photos_sql(id));
    }
    if let Some(id) = f.get("event").and_then(|v| v.as_i64()) {
        where_.push(format!("id IN (SELECT file FROM event_items WHERE event={id})"));
    }
    if let Some(day) = f.get("day").and_then(|v| v.as_str()).and_then(|d| d.parse::<chrono::NaiveDate>().ok()) {
        use chrono::Datelike;
        let keys = crate::browse::on_this_day_keys(day);
        where_.push(format!("substr(taken,6,5) IN ({})", keys.iter().map(|(m, d)| format!("'{m:02}-{d:02}'")).collect::<Vec<_>>().join(",")));
        where_.push("substr(taken,1,4)<?".into());
        where_.push(dates::DAY_KNOWN.into());
        args.push(V::Text(day.year().to_string()));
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
        let (extra, extra_args) = crate::search::clause(q, today, f["limits"] == true);
        if !extra.is_empty() {
            where_.push(extra);
            for a in extra_args {
                args.push(V::Text(a));
            }
        }
    }
    (where_.join(" AND "), args)
}

fn sort_sql(sort: &str) -> String {
    match sort {
        "new" => "taken DESC, id DESC".into(),
        "old" => "taken, id".into(),
        _ => format!("{BYTES} DESC, id"),
    }
}

/// Everything a grid needs to lay out a whole pile at once, as parallel lists. Details of a
/// single photo are read when it is opened.
pub fn grid(db: &Db, pile: &str, f: &Value, sort: &str) -> Result<Value> {
    let (w, args) = pile_sql(pile, f);
    lay_out(db, &w, args, &sort_sql(sort))
}

/// The largest few of a pile, to show what is in it.
pub fn peek(db: &Db, pile: &str, f: &Value, limit: i64) -> Result<Value> {
    let (w, args) = pile_sql(pile, f);
    lay_out(db, &w, args, &format!("{} LIMIT {limit}", sort_sql("big")))
}

/// The same for chosen photos, in the order given.
pub fn grid_of(db: &Db, ids: &[i64]) -> Result<Value> {
    let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    lay_out(db, &format!("id IN ({list})"), vec![], &format!("instr(',{list},', ','||id||',')"))
}

fn lay_out(db: &Db, w: &str, args: Vec<rusqlite::types::Value>, order: &str) -> Result<Value> {
    db.read(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT id, source, width, height, kind, live, fav, shot, protected, decision, copies, similar IS NOT NULL AND is_extra=0, duration, phash, {}, city, {BYTES}, parent IS NOT NULL FROM files WHERE {w} ORDER BY {order}",
            dates::KNOWN_PART
        ))?;
        let (mut ids, mut src, mut ratio, mut flags, mut color) = (vec![], vec![], vec![], vec![], vec![]);
        let mut secs = serde_json::Map::new();
        let mut days: Vec<(String, i64, HashMap<String, i64>)> = Vec::new();
        let mut bytes = 0i64;
        let mut rows = stmt.query(rusqlite::params_from_iter(args.iter()))?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let (wide, tall): (Option<i64>, Option<i64>) = (r.get(2)?, r.get(3)?);
            let on = |i: usize, bit: i64| -> rusqlite::Result<i64> { Ok(if r.get::<_, i64>(i)? != 0 { bit } else { 0 }) };
            let kind: String = r.get(4)?;
            let decision: Option<String> = r.get(9)?;
            let mut flag = on(5, 2)? | on(6, 4)? | on(7, 8)? | on(8, 16)? | on(11, 256)?;
            flag |= i64::from(kind == "video") | on(17, 1024)?;
            flag |= match decision.as_deref() {
                Some("delete") => 32,
                Some("keep") => 64,
                _ => 0,
            };
            flag |= if r.get::<_, i64>(10)? > 1 { 128 } else { 0 };
            ids.push(id);
            src.push(r.get::<_, i64>(1)?);
            ratio.push(match (wide, tall) {
                (Some(w), Some(h)) if w > 0 && h > 0 => (w * 100 / h).clamp(30, 400),
                _ => 133,
            });
            flags.push(flag);
            color.push(r.get::<_, Option<String>>(13)?.and_then(|p| p.get(16..22).map(str::to_string)).unwrap_or_default());
            if let Some(d) = r.get::<_, Option<f64>>(12)? {
                secs.insert(id.to_string(), json!(d.round() as i64));
            }
            let day = r.get::<_, Option<String>>(14)?.unwrap_or_default();
            if days.last().map(|d| &d.0) != Some(&day) {
                days.push((day, 0, HashMap::new()));
            }
            let last = days.last_mut().unwrap();
            last.1 += 1;
            if let Some(city) = r.get::<_, Option<String>>(15)? {
                *last.2.entry(city).or_insert(0) += 1;
            }
            bytes += r.get::<_, i64>(16)?;
        }
        let days: Vec<Value> = days
            .into_iter()
            .map(|(d, n, cities)| {
                let mut cities: Vec<_> = cities.into_iter().collect();
                cities.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                json!([d, n, cities.into_iter().take(2).map(|c| c.0).collect::<Vec<_>>().join(", ")])
            })
            .collect();
        Ok(json!({"ids": ids, "src": src, "ratio": ratio, "flags": flags, "color": color, "secs": secs, "days": days, "bytes": bytes}))
    })
}

/// "Everything else" by month, newest first, and how much of each is still to go through.
pub fn months(db: &Db, f: &Value) -> Result<Value> {
    let (w, args) = pile_sql("rest_all", f);
    db.read(|c| {
        // SQLite takes the id from the row with the highest MAX, so the cover is a favorite if there
        // is one, and nothing that is staged.
        let mut stmt = c.prepare(&format!(
            "SELECT {MONTH} m, COUNT(*), SUM(decision IS NULL), SUM(CASE WHEN decision IS NULL THEN item_size ELSE 0 END),
                    COALESCE(SUM(decision='later'),0), id, MAX((decision IS NOT 'delete')*4 + (fav!=0)*2 + (kind='photo'))
             FROM files WHERE {w} GROUP BY m ORDER BY m DESC"
        ))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), |r| {
            Ok(json!({"month": r.get::<_, String>(0)?, "total": r.get::<_, i64>(1)?, "left": r.get::<_, i64>(2)?,
                "bytes": r.get::<_, i64>(3)?, "later": r.get::<_, i64>(4)?, "cover": r.get::<_, i64>(5)?}))
        })?;
        Ok(Value::Array(rows.collect::<rusqlite::Result<_>>()?))
    })
}

/// What a pile can be narrowed down by.
pub fn facets(db: &Db, pile: &str, f: &Value) -> Result<Value> {
    // A clip is narrowed down by what is known about its photo.
    let (mut w, args) = pile_sql(pile, f);
    if pile == "live" {
        w = format!("id IN (SELECT parent FROM files WHERE {w})");
    }
    db.read(|c| {
        let list = |col: &str, order: &str| -> Result<Vec<Value>> {
            let mut stmt = c.prepare(&format!("SELECT {col} v, COUNT(*) n FROM files WHERE {w} GROUP BY 1 ORDER BY {order} LIMIT 60"))?;
            let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok(json!([r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?]))
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        Ok(json!({
            "cameras": list("camera", "n DESC, v")?,
            "cities": list("city", "n DESC, v")?,
            "years": list("substr(taken,1,4)", "v DESC")?,
        }))
    })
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
    let raw = db.read(|c| {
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
            .collect::<rusqlite::Result<_>>()?;
            return Ok(json!({"total": total, "keys": keys}));
        }
        let keys: Vec<String> = stmt
            .query_map(rusqlite::params_from_iter(qargs.iter()), |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut groups = Vec::new();
        for k in keys {
            let mut gs = c.prepare(
                "SELECT f.* FROM files f JOIN sources s ON s.id=f.source WHERE f.state='ok' AND f.parent IS NULL AND f.kind!='sidecar' AND f.full=?1 ORDER BY f.id!=f.keeper, s.position, f.rel",
            )?;
            let items: Vec<Value> = gs.query_map([&k], file_from_row)?.map(|r| r.map(|r| public(&r))).collect::<rusqlite::Result<_>>()?;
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

pub fn points(db: &Db, pile: &str, f: &Value, cell: f64) -> Result<Value> {
    let (w, mut args) = pile_sql(pile, f);
    let cell = cell.max(1e-5);
    args.push(rusqlite::types::Value::Real(cell * 0.7));
    args.push(rusqlite::types::Value::Real(cell));
    db.read(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT AVG(lat) lat, AVG(lon) lon, COUNT(*) n, MAX(id) id, MAX(city) city, MIN(lon), MIN(lat), MAX(lon), MAX(lat) FROM files WHERE {w} AND lat IS NOT NULL GROUP BY CAST((lat+90)/? AS INT), CAST((lon+180)/? AS INT) ORDER BY n DESC LIMIT 400"
        ))?;
        let rows: Vec<Value> = stmt
            .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok(json!({"lat": r.get::<_, f64>(0)?, "lon": r.get::<_, f64>(1)?, "n": r.get::<_, i64>(2)?, "id": r.get::<_, i64>(3)?,
                    "city": r.get::<_, Option<String>>(4)?, "box": [r.get::<_, f64>(5)?, r.get::<_, f64>(6)?, r.get::<_, f64>(7)?, r.get::<_, f64>(8)?]}))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(json!(rows))
    })
}

pub fn extent(db: &Db, pile: &str, f: &Value) -> Result<Value> {
    let (w, args) = pile_sql(pile, f);
    db.read(|c| {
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
    db.read(|c| {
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
    db.read(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT id, source, dir, keeper, safe_extra, item_size, decision FROM files WHERE {ITEM} AND decision IS NOT 'delete'"
        ))?;
        let rows: Vec<(i64, i64, String, Option<i64>, i64, i64, Option<String>)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?
            .collect::<rusqlite::Result<_>>()?;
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
    db.read(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT * FROM files WHERE {ITEM} AND source=?1 AND decision IS NOT 'delete' ORDER BY taken, id"
        ))?;
        let mut rows: Vec<FileRow> = stmt.query_map([source], file_from_row)?.collect::<rusqlite::Result<_>>()?;
        rows.retain(|r| drives::inside(&r.dir, folder));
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
