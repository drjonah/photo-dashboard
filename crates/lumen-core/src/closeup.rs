//! The faces in similar photos, side by side. A shot of several people is only as good as the
//! worst blink in it, and that can't be seen in a small picture.
//!
//! Only where faces are is kept here, not whose they are.

use rayon::prelude::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;

use crate::browse;
use crate::db::Db;
use crate::decode::{decode_rgb, write_jpeg};
use crate::error::Result;
use crate::indexer::{quiet_pool, roots, Ctl, WANTED};
use crate::library::FileRow;
use crate::people;
use crate::thumbs::Thumbs;
use crate::vision::{self, Found};

/// The faces of each photo as JSON, kept by content. No faces is an answer too.
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS closeups(quick TEXT PRIMARY KEY, faces TEXT NOT NULL);";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Near {
    /// Left, top, width and height, as shares of the picture's.
    place: [f64; 4],
    /// How far each eye is open.
    open: [f64; 2],
}

/// Both eyes are closed when neither is higher than this share of its width. Measured on 361 pictures
/// of 35 made-up people: closed eyes were at most 0.089, and laughing ones at least 0.109.
const CLOSED: f64 = 0.1;
/// Faces lower than this share of the picture are people in the background.
const SMALLEST: f64 = 0.05;
/// So are faces this much smaller than the largest one.
const BACKGROUND: f64 = 0.25;
/// More faces than this are a crowd. The largest ones are compared.
const MOST: usize = 30;
/// The longest side of the picture a face is cut from, and of one cut from a preview.
const WHOLE: u32 = 4096;
const PREVIEW: u32 = 1024;
/// The largest side of a cut face.
const SIDE: u32 = 640;

// ---- finding faces ----

/// Nobody is in the photo, as far as the scores say.
const NOBODY: &str = "EXISTS (SELECT 1 FROM scores s WHERE s.quick=files.quick AND s.people=0 AND s.faces=0)";

fn pending_sql() -> String {
    format!("{WANTED} AND kind='photo' AND is_extra=0 AND {} AND NOT {NOBODY} AND NOT EXISTS (SELECT 1 FROM closeups l WHERE l.quick=files.quick)", crate::library::alike_sql())
}

/// How many similar photos are still to be looked at.
pub fn pending(db: &Db) -> Result<i64> {
    if !vision::FINDS_FACES {
        return Ok(0);
    }
    db.read(|c| Ok(c.query_row(&format!("SELECT COUNT(DISTINCT quick) FROM files WHERE {}", pending_sql()), [], |r| r.get(0))?))
}

/// Look for faces in similar photos ahead of time, so that closed eyes are known in the list.
pub(crate) fn pass(db: &Db, thumbs: &Thumbs, ctl: &Ctl) -> Result<()> {
    if !vision::FINDS_FACES || !ctl.carry_on() {
        return Ok(());
    }
    let todo: Vec<(String, i64, String)> = db.tx(|c| {
        c.execute("DELETE FROM closeups WHERE quick NOT IN (SELECT quick FROM files WHERE quick IS NOT NULL)", [])?;
        let mut stmt = c.prepare(&format!("SELECT quick, source, rel FROM files WHERE {} GROUP BY quick ORDER BY MAX(taken) DESC", pending_sql()))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    if todo.is_empty() {
        return Ok(());
    }
    ctl.total.store(todo.len() as i64, Ordering::SeqCst);
    ctl.done.store(0, Ordering::SeqCst);
    for part in todo.chunks(8) {
        if !ctl.carry_on() {
            break;
        }
        let roots = roots(db)?;
        let seen: Vec<(&str, Option<Vec<Near>>)> = quiet_pool().install(|| {
            part.par_iter()
                .map(|(quick, source, rel)| {
                    let path = roots.get(source).map(|r| r.join(rel)).filter(|p| p.is_file()).or_else(|| thumbs.cached(quick, 2048));
                    (quick.as_str(), path.and_then(|p| vision::find(&p).ok()).map(near))
                })
                .collect()
        });
        save(db, &seen)?;
        ctl.done.fetch_add(part.len() as i64, Ordering::SeqCst);
    }
    db.bump();
    Ok(())
}

fn near(mut found: Vec<Found>) -> Vec<Near> {
    found.sort_by(|a, b| b.place[3].total_cmp(&a.place[3]));
    found.truncate(MOST);
    found.into_iter().map(|f| Near { place: f.place, open: f.open }).collect()
}

/// What failed is not written down, so it is tried again. What is known stays, because the
/// pictures of the faces go by their order.
fn save(db: &Db, seen: &[(&str, Option<Vec<Near>>)]) -> Result<()> {
    db.tx(|c| {
        for (quick, faces) in seen {
            if let Some(faces) = faces {
                c.execute("INSERT OR IGNORE INTO closeups VALUES(?1,?2)", params![quick, json!(faces).to_string()])?;
            }
        }
        Ok(())
    })
}

/// The faces in a photo. None when nobody looked yet.
fn known(c: &Connection, quick: &str) -> Result<Option<Vec<Near>>> {
    let faces: Option<String> = c.prepare_cached("SELECT faces FROM closeups WHERE quick=?1")?.query_row([quick], |r| r.get(0)).optional()?;
    if let Some(faces) = faces {
        return Ok(Some(serde_json::from_str(&faces).unwrap_or_default()));
    }
    let nobody: bool = c.prepare_cached("SELECT EXISTS(SELECT 1 FROM scores WHERE quick=?1 AND people=0 AND faces=0)")?.query_row([quick], |r| r.get(0))?;
    Ok(nobody.then(Vec::new))
}

// ---- whose is whose ----

/// One photo in a group, and the faces in it.
struct Shot {
    /// Width by height.
    ratio: f64,
    faces: Vec<Near>,
    /// Who each face is, and whether the user said so, when people are recognized.
    who: Vec<Option<(i64, bool)>>,
}

/// Where a face is and how high it is, in heights of the picture.
#[derive(Clone, Copy)]
struct Spot {
    x: f64,
    y: f64,
    size: f64,
    who: Option<(i64, bool)>,
}

impl Shot {
    fn spots(&self) -> Vec<Spot> {
        let spot = |(n, f): (usize, &Near)| {
            let [x, y, w, h] = f.place;
            Spot { x: (x + w / 2.0) * self.ratio, y: y + h / 2.0, size: h.max(1e-6), who: self.who.get(n).copied().flatten() }
        };
        self.faces.iter().enumerate().map(spot).collect()
    }
}

/// How far apart two faces are, in faces. None when they can't be the same person.
fn apart(a: &Spot, b: &Spot, moved: (f64, f64)) -> Option<f64> {
    match (a.who, b.who) {
        (Some((p, _)), Some((q, _))) if p == q => return Some(0.0),
        (Some((_, true)), Some((_, true))) => return None,
        _ => {}
    }
    let ratio = a.size / b.size;
    let far = (b.x - a.x - moved.0).hypot(b.y - a.y - moved.1) * 2.0 / (a.size + b.size);
    ((0.4..2.5).contains(&ratio) && far < 1.0).then_some(far)
}

/// Pair the faces of two shots, when the camera moved this much between them: `(a, b)`, and how
/// well that fits.
fn pair(a: &[Spot], b: &[Spot], moved: (f64, f64)) -> (Vec<(usize, usize)>, f64) {
    let mut near: Vec<(f64, usize, usize)> =
        a.iter().enumerate().flat_map(|(i, x)| b.iter().enumerate().filter_map(move |(j, y)| Some((apart(x, y, moved)?, i, j)))).collect();
    near.sort_by(|x, y| x.0.total_cmp(&y.0));
    let (mut out, mut fit) = (vec![], -0.5 * moved.0.hypot(moved.1));
    for (far, i, j) in near {
        if out.iter().all(|(x, y)| *x != i && *y != j) {
            out.push((i, j));
            fit += 1.0 - far;
        }
    }
    (out, fit)
}

/// A row for each person, from left to right, with which face is theirs in each shot.
///
/// People hardly move between two shots, but the camera does, and then everyone moves together.
fn line_up(shots: &[Shot]) -> Vec<Vec<Option<usize>>> {
    let Some(first) = (0..shots.len()).max_by_key(|i| (shots[*i].faces.len(), shots.len() - i)) else { return vec![] };
    let mut spots = shots[first].spots();
    let mut rows: Vec<Vec<Option<usize>>> = (0..spots.len())
        .map(|n| {
            let mut row = vec![None; shots.len()];
            row[first] = Some(n);
            row
        })
        .collect();
    for (s, shot) in shots.iter().enumerate().filter(|(s, _)| *s != first) {
        let here = shot.spots();
        let still = (0.0, 0.0);
        let moves = spots.iter().flat_map(|a| here.iter().map(move |b| (b.x - a.x, b.y - a.y)));
        let (moved, (pairs, _)) = std::iter::once(still)
            .chain(moves)
            .map(|m| (m, pair(&spots, &here, m)))
            .reduce(|a, b| if b.1 .1 > a.1 .1 { b } else { a })
            .unwrap_or((still, (vec![], 0.0)));
        for (row, n) in &pairs {
            rows[*row][s] = Some(*n);
        }
        // Someone who wasn't in the shots before this one.
        for (n, new) in here.iter().enumerate().filter(|(n, _)| pairs.iter().all(|p| p.1 != *n)) {
            let mut row = vec![None; shots.len()];
            row[s] = Some(n);
            rows.push(row);
            spots.push(Spot { x: new.x - moved.0, y: new.y - moved.1, ..*new });
        }
    }
    let size = |row: &Vec<Option<usize>>| row.iter().zip(shots).filter_map(|(n, s)| Some(s.faces[(*n)?].place[3])).fold(0.0, f64::max);
    let largest = rows.iter().map(size).fold(0.0, f64::max);
    let mut out: Vec<(f64, Vec<Option<usize>>)> =
        spots.iter().map(|s| s.x).zip(rows).filter(|(_, r)| size(r) >= SMALLEST.max(largest * BACKGROUND)).collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|r| r.1).collect()
}

fn closed(f: &Near) -> bool {
    f.open[0].max(f.open[1]) < CLOSED
}

// ---- what the app shows ----

/// The faces of these photos, lined up. None while one of them wasn't looked at yet.
fn group(c: &Connection, rows: &[&FileRow]) -> Result<Option<(Vec<Shot>, Vec<Vec<Option<usize>>>)>> {
    let mut shots = vec![];
    for r in rows {
        let quick = r.quick.as_deref().unwrap_or_default();
        let Some(faces) = known(c, quick)? else { return Ok(None) };
        let ratio = match (r.width, r.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => w as f64 / h as f64,
            _ => 4.0 / 3.0,
        };
        let who = if faces.is_empty() { vec![] } else { who(c, quick, &faces)? };
        shots.push(Shot { ratio, faces, who });
    }
    let lines = line_up(&shots);
    Ok(Some((shots, lines)))
}

/// Who the faces are, for those that were recognized.
fn who(c: &Connection, quick: &str, faces: &[Near]) -> Result<Vec<Option<(i64, bool)>>> {
    let mut stmt = c.prepare_cached(
        "SELECT f.x+f.w/2, f.y+f.h/2, p.id, p.name IS NOT NULL FROM faces f JOIN bunches b ON b.id=f.bunch JOIN people p ON p.id=b.person WHERE f.quick=?1",
    )?;
    let seen: Vec<(f64, f64, i64, bool)> = stmt.query_map([quick], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?;
    let same = |f: &Near| {
        let [x, y, w, h] = f.place;
        seen.iter().find(|s| (s.0 - x - w / 2.0).abs() < w / 4.0 && (s.1 - y - h / 2.0).abs() < h / 4.0).map(|s| (s.2, s.3))
    };
    Ok(faces.iter().map(same).collect())
}

/// How many people there are to compare in a group, and how many of them have their eyes closed in
/// each photo. None while that isn't known.
pub fn closed_eyes(c: &Connection, rows: &[FileRow]) -> Result<Option<(usize, HashMap<i64, usize>)>> {
    if rows.iter().any(|r| r.kind != "photo") {
        return Ok(Some((0, HashMap::new())));
    }
    let mut rows: Vec<&FileRow> = rows.iter().collect();
    rows.sort_by_key(|r| r.id);
    let Some((shots, lines)) = group(c, &rows)? else { return Ok(None) };
    let count = |s: usize| lines.iter().filter_map(|l| l[s]).filter(|n| closed(&shots[s].faces[*n])).count();
    Ok(Some((lines.len(), rows.iter().enumerate().map(|(s, r)| (r.id, count(s))).collect())))
}

/// Each person in these photos as a row, with their face in each photo in the order given. Null
/// where they weren't found. The pictures of the faces are ready when this returns.
pub fn compare(db: &Db, thumbs: &Thumbs, ids: &[i64]) -> Result<Value> {
    let photos: Vec<(FileRow, Option<PathBuf>)> = ids.iter().map(|id| browse::locate(db, *id)).collect::<Result<_>>()?;
    let unread: Vec<&(FileRow, Option<PathBuf>)> = db.read(|c| {
        let mut out = vec![];
        for p in &photos {
            if known(c, p.0.quick.as_deref().unwrap_or_default())?.is_none() {
                out.push(p);
            }
        }
        Ok(out)
    })?;
    if vision::FINDS_FACES && !unread.is_empty() {
        let seen: Vec<(&str, Option<Vec<Near>>)> = pool().install(|| {
            unread
                .par_iter()
                .filter_map(|(r, path)| {
                    let quick = r.quick.as_deref()?;
                    let path = path.clone().or_else(|| thumbs.cached(quick, 2048));
                    Some((quick, path.and_then(|p| vision::find(&p).ok()).map(near)))
                })
                .collect()
        });
        save(db, &seen)?;
        // The list shows closed eyes too.
        db.bump();
    }
    // Always lined up in the same order, whichever photo is the one to keep.
    let mut order: Vec<usize> = (0..photos.len()).collect();
    order.sort_by_key(|i| photos[*i].0.id);
    let rows: Vec<&FileRow> = order.iter().map(|i| &photos[*i].0).collect();
    let Some((shots, lines)) = db.read(|c| group(c, &rows))? else { return Ok(json!({"rows": [], "unread": true})) };
    let at = |photo: usize| order.iter().position(|i| *i == photo).unwrap_or(0);
    pool().install(|| {
        (0..photos.len()).into_par_iter().for_each(|i| {
            let s = at(i);
            let wanted: Vec<usize> = lines.iter().filter_map(|l| l[s]).collect();
            let (row, path) = &photos[i];
            // A picture that can't be made now is shown as missing.
            cut(thumbs, row.quick.as_deref().unwrap_or_default(), path.as_ref(), &shots[s].faces, &wanted);
        })
    });
    let cell = |l: &Vec<Option<usize>>, i: usize| {
        let s = at(i);
        l[s].map(|n| json!({"n": n, "closed": closed(&shots[s].faces[n])}))
    };
    let rows: Vec<Vec<Option<Value>>> = lines.iter().map(|l| (0..photos.len()).map(|i| cell(l, i)).collect()).collect();
    Ok(json!({"rows": rows, "unread": false}))
}

/// A few at a time, because whole photos take a lot of memory.
fn pool() -> &'static rayon::ThreadPool {
    static P: OnceLock<rayon::ThreadPool> = OnceLock::new();
    P.get_or_init(|| rayon::ThreadPoolBuilder::new().num_threads(4).build().expect("threads"))
}

fn key(quick: &str, n: usize) -> String {
    // The cache goes by the first 40 letters.
    format!("close{n}-{}", quick.get(..32).unwrap_or(quick))
}

/// Cut these faces out of a photo, all at once because opening it is the slow part.
fn cut(thumbs: &Thumbs, quick: &str, path: Option<&PathBuf>, faces: &[Near], wanted: &[usize]) {
    let have = |n: &usize, px| thumbs.have(&key(quick, *n), px);
    let missing: Vec<usize> = wanted.iter().copied().filter(|n| !have(n, WHOLE) && (path.is_some() || !have(n, PREVIEW))).collect();
    if missing.is_empty() {
        return;
    }
    let (px, img) = match path {
        Some(p) => (WHOLE, decode_rgb(p, WHOLE)),
        None => (PREVIEW, [WHOLE, 2048, 480].iter().find_map(|px| decode_rgb(&thumbs.cached(quick, *px)?, *px))),
    };
    let Some(img) = img else { return };
    for n in missing {
        if let Some(face) = faces.get(n).and_then(|f| people::cut(&img, f.place, 1, SIDE)) {
            let _ = write_jpeg(&thumbs.path_for(&key(quick, n), px), &face, 88);
        }
    }
}

/// A square JPEG of one face in a photo.
pub fn path(db: &Db, thumbs: &Thumbs, photo: i64, n: usize) -> Result<Option<PathBuf>> {
    let (row, path) = browse::locate(db, photo)?;
    let quick = row.quick.unwrap_or_default();
    let here = || [WHOLE, PREVIEW].iter().find_map(|px| thumbs.cached(&key(&quick, n), *px));
    if let Some(p) = here() {
        return Ok(Some(p));
    }
    let faces = db.read(|c| known(c, &quick))?.unwrap_or_default();
    pool().install(|| cut(thumbs, &quick, path.as_ref(), &faces, &[n]));
    Ok(here())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Faces given by their middle and height, in a picture twice as wide as it is high.
    fn shot(faces: &[(f64, f64, f64)]) -> Shot {
        let near = |(x, y, h): &(f64, f64, f64)| Near { place: [x - h / 4.0, y - h / 2.0, h / 2.0, *h], open: [0.3, 0.3] };
        Shot { ratio: 2.0, faces: faces.iter().map(near).collect(), who: vec![None; faces.len()] }
    }

    #[test]
    fn faces_stay_in_their_row_when_the_camera_moves() {
        // Everyone moved by more than the distance between two of them, and is listed in another order.
        let a = shot(&[(0.2, 0.5, 0.2), (0.35, 0.45, 0.2), (0.5, 0.52, 0.2)]);
        let b = shot(&[(0.67, 0.55, 0.2), (0.37, 0.53, 0.2), (0.52, 0.48, 0.2)]);
        assert_eq!(line_up(&[a, b]), [[Some(0), Some(1)], [Some(1), Some(2)], [Some(2), Some(0)]]);
    }

    #[test]
    fn someone_who_is_missing_or_joins_later_gets_an_empty_place() {
        let a = shot(&[(0.3, 0.5, 0.2), (0.6, 0.5, 0.2)]);
        let b = shot(&[(0.61, 0.5, 0.2)]);
        let c = shot(&[(0.31, 0.5, 0.2), (0.1, 0.5, 0.2)]);
        assert_eq!(line_up(&[a, b, c]), [[None, None, Some(1)], [Some(0), None, Some(0)], [Some(1), Some(0), None]]);
    }

    #[test]
    fn people_in_the_background_are_left_out() {
        let a = shot(&[(0.3, 0.5, 0.4), (0.6, 0.5, 0.06), (0.8, 0.5, 0.15)]);
        let b = shot(&[(0.3, 0.5, 0.4), (0.8, 0.5, 0.15)]);
        assert_eq!(line_up(&[a, b]), [[Some(0), Some(0)], [Some(2), Some(1)]]);
        assert!(line_up(&[shot(&[(0.5, 0.5, 0.03)]), shot(&[])]).is_empty());
        assert!(line_up(&[]).is_empty());
    }

    #[test]
    fn two_people_who_swap_places_are_told_apart_once_they_have_names() {
        let named = |p: i64| Some((p, true));
        let mut a = shot(&[(0.3, 0.5, 0.2), (0.6, 0.5, 0.2)]);
        let mut b = shot(&[(0.3, 0.5, 0.2), (0.6, 0.5, 0.2)]);
        assert_eq!(line_up(&[shot(&[(0.3, 0.5, 0.2), (0.6, 0.5, 0.2)]), shot(&[(0.3, 0.5, 0.2), (0.6, 0.5, 0.2)])]), [[Some(0), Some(0)], [Some(1), Some(1)]]);
        a.who = vec![named(1), named(2)];
        b.who = vec![named(2), named(1)];
        assert_eq!(line_up(&[a, b]), [[Some(0), Some(1)], [Some(1), Some(0)]]);
    }
}
