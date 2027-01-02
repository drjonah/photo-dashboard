//! Who is in the photos. Faces that look alike are put together, and the person says who it is.
//! Off until it is asked for. What a face looks like never leaves this computer.
//!
//! A *bunch* is a set of faces close enough to be one person. A person can have several, because
//! someone at four and at forty doesn't look alike. Only the user joins those, by using one name.

use rayon::prelude::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

use crate::clip::{multiply, Table};
use crate::db::Db;
use crate::decode::{decode_rgb, write_jpeg, RgbImage};
use crate::error::{Error, Result};
use crate::facenet::{Face, Faces, DIM};
use crate::indexer::{quiet_pool, roots, Ctl, WANTED};
use crate::library::ONE;
use crate::meaning::{pack, unpack};
use crate::model::Model;
use crate::thumbs::Thumbs;
use crate::vision;

/// Kept by content, like `meaning`. `looked` also has the photos without a face in them.
pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS looked(quick TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS faces(
  id INTEGER PRIMARY KEY AUTOINCREMENT, quick TEXT NOT NULL, x REAL NOT NULL, y REAL NOT NULL, w REAL NOT NULL, h REAL NOT NULL,
  clear REAL NOT NULL, v BLOB NOT NULL, bunch INTEGER);
CREATE INDEX IF NOT EXISTS fa_quick ON faces(quick);
CREATE INDEX IF NOT EXISTS fa_bunch ON faces(bunch);
CREATE TABLE IF NOT EXISTS bunches(id INTEGER PRIMARY KEY AUTOINCREMENT, person INTEGER NOT NULL, n INTEGER NOT NULL, mean BLOB NOT NULL);
CREATE INDEX IF NOT EXISTS b_person ON bunches(person);
CREATE TABLE IF NOT EXISTS people(id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT, hidden INTEGER NOT NULL DEFAULT 0);
-- Faces the user said are someone else.
CREATE TABLE IF NOT EXISTS apart(face INTEGER NOT NULL, person INTEGER NOT NULL, PRIMARY KEY(face, person));";

// Measured on 2,656 pictures of 97 made-up people, in all kinds of light and poses. Faces of one
// person were 0.65 alike on average, and those of two people 0.18.
/// How alike two bunches are on average when they are one person. Mixing two people up is worse
/// than showing one twice, so this is on the strict side.
const SAME: f32 = 0.5;
/// Alike enough to ask about.
const MAYBE: f32 = 0.35;
/// The least alike that is worth a look when someone goes through who else it could be. In the same
/// pictures, about 1 in 20 of everything above this was right, against 1 in 3 above 0.4.
const GUESS: f32 = 0.25;
/// More guesses than anyone goes through at once.
const GUESSES: usize = 300;
/// Faces with fewer pixels than this from top to bottom look too much like each other.
const SMALLEST: f64 = 40.0;
/// Someone without a name is shown once they are in this many photos.
const OFTEN: i64 = 3;

// ---- finding faces ----

fn pending_sql() -> String {
    // Most photos have nobody in them, and where the system scored them that is already known.
    let someone = if vision::can_score() {
        "EXISTS (SELECT 1 FROM scores s WHERE s.quick=files.quick AND (s.people>0 OR s.faces>0))"
    } else {
        "1"
    };
    format!("{WANTED} AND kind='photo' AND shot=0 AND {someone} AND NOT EXISTS (SELECT 1 FROM looked l WHERE l.quick=files.quick)")
}

/// How many photos are still to be looked at. None while it is off.
pub fn pending(db: &Db, model: &Model) -> Result<i64> {
    if !model.ready() {
        return Ok(0);
    }
    db.read(|c| Ok(c.query_row(&format!("SELECT COUNT(DISTINCT quick) FROM files WHERE {}", pending_sql()), [], |r| r.get(0))?))
}

struct Todo {
    quick: String,
    source: i64,
    rel: String,
}

struct Seen {
    place: [f64; 4],
    clear: f64,
    v: Face,
}

/// Look for faces in the photos that weren't looked at yet, and put them together.
pub(crate) fn pass(db: &Db, thumbs: &Thumbs, ctl: &Ctl, model: &Model) -> Result<()> {
    if !model.ready() || !ctl.carry_on() {
        return Ok(());
    }
    let todo: Vec<Todo> = db.tx(|c| {
        // Faces with a name stay, so the person is known again when the drive comes back.
        let gone = "quick NOT IN (SELECT quick FROM files WHERE quick IS NOT NULL)";
        c.execute(&format!("DELETE FROM looked WHERE {gone}"), [])?;
        c.execute(
            &format!("DELETE FROM faces WHERE {gone} AND ifnull(bunch,0) NOT IN (SELECT b.id FROM bunches b JOIN people p ON p.id=b.person WHERE p.name IS NOT NULL)"),
            [],
        )?;
        tidy(c)?;
        let mut stmt = c.prepare(&format!("SELECT quick, source, rel FROM files WHERE {} GROUP BY quick ORDER BY MAX(taken) DESC", pending_sql()))?;
        let rows = stmt.query_map([], |r| Ok(Todo { quick: r.get(0)?, source: r.get(1)?, rel: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    if !todo.is_empty() {
        ctl.total.store(todo.len() as i64, Ordering::SeqCst);
        ctl.done.store(0, Ordering::SeqCst);
        let net = Faces::load(&model.weights())?;
        for (n, part) in todo.chunks(8).enumerate() {
            if !ctl.carry_on() || !model.ready() {
                break;
            }
            let roots = roots(db)?;
            let seen: Vec<Option<Vec<Seen>>> = quiet_pool().install(|| {
                part.par_iter()
                    .map(|t| {
                        let path = roots.get(&t.source).map(|r| r.join(&t.rel)).filter(|p| p.is_file()).or_else(|| thumbs.cached(&t.quick, 2048))?;
                        let Some((picture, found)) = vision::faces(&path).ok()? else { return Some(vec![]) };
                        let large = found.iter().filter(|f| f.place[3] * f64::from(picture.height) >= SMALLEST);
                        Some(large.filter_map(|f| Some(Seen { place: f.place, clear: f.clear, v: net.read(&picture, &f.points)? })).collect())
                    })
                    .collect()
            });
            // What failed is not written down, so it is tried again next time.
            db.tx(|c| {
                // Turned off meanwhile.
                if !model.ready() {
                    return Ok(());
                }
                for (t, faces) in part.iter().zip(&seen) {
                    if let Some(faces) = faces {
                        save(c, &t.quick, faces)?;
                    }
                }
                Ok(())
            })?;
            ctl.done.fetch_add(part.len() as i64, Ordering::SeqCst);
            // The first people show up early, then it gets rarer.
            if (n + 1).is_power_of_two() && n > 2 {
                group(db)?;
                db.bump();
            }
        }
    }
    group(db)?;
    db.bump();
    Ok(())
}

fn save(c: &Connection, quick: &str, faces: &[Seen]) -> Result<()> {
    c.execute("DELETE FROM faces WHERE quick=?1 AND bunch IS NULL", [quick])?;
    let known: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM faces WHERE quick=?1)", [quick], |r| r.get(0))?;
    // A photo that came back with its named faces has to keep those.
    for f in faces.iter().filter(|_| !known) {
        let [x, y, w, h] = f.place;
        c.execute(
            "INSERT INTO faces(quick,x,y,w,h,clear,v) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![quick, x, y, w, h, f.clear, pack(&f.v)],
        )?;
    }
    c.execute("INSERT OR IGNORE INTO looked VALUES(?1)", [quick])?;
    Ok(())
}

// ---- putting them together ----

/// A bunch, or a face that isn't in one yet.
#[derive(Clone)]
struct Node {
    bunch: Option<i64>,
    face: Option<i64>,
    person: Option<i64>,
    /// The average of its faces. Multiplying two of these gives how alike their faces are on average.
    mean: Face,
    n: i64,
    /// Who it is not.
    apart: Vec<i64>,
}

/// What the user decided, which must not change while faces are being compared.
#[derive(PartialEq)]
struct Decided {
    /// Named or hidden.
    settled: HashSet<i64>,
    bunches: Vec<(i64, i64)>,
    apart: Vec<(i64, i64)>,
}

fn pairs(c: &Connection, sql: &str) -> Result<Vec<(i64, i64)>> {
    let mut stmt = c.prepare(sql)?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn decided(c: &Connection) -> Result<Decided> {
    Ok(Decided {
        settled: pairs(c, "SELECT id, hidden FROM people WHERE name IS NOT NULL OR hidden=1")?.into_iter().map(|p| p.0).collect(),
        bunches: pairs(c, "SELECT id, person FROM bunches ORDER BY id")?,
        apart: pairs(c, "SELECT face, person FROM apart ORDER BY face, person")?,
    })
}

fn nodes(c: &Connection, d: &Decided) -> Result<Vec<Node>> {
    let person: HashMap<i64, i64> = d.bunches.iter().copied().collect();
    let mut out = Vec::new();
    let mut stmt = c.prepare("SELECT id, n, mean FROM bunches ORDER BY id")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let id = r.get(0)?;
        out.push(Node { bunch: Some(id), face: None, person: person.get(&id).copied(), mean: read_mean(r.get_ref(2)?.as_blob().unwrap_or_default()), n: r.get(1)?, apart: vec![] });
    }
    let mut stmt = c.prepare("SELECT id, v FROM faces WHERE bunch IS NULL ORDER BY id")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        if let Some(mean) = unpack(r.get_ref(1)?.as_blob().unwrap_or_default()) {
            out.push(Node { bunch: None, face: Some(r.get(0)?), person: None, mean, n: 1, apart: vec![] });
        }
    }
    let at: HashMap<(Option<i64>, Option<i64>), usize> = out.iter().enumerate().map(|(i, n)| ((n.bunch, n.face), i)).collect();
    let mut bunch_of = c.prepare("SELECT bunch FROM faces WHERE id=?1")?;
    for (face, person) in &d.apart {
        let bunch: Option<i64> = bunch_of.query_row([face], |r| r.get(0)).optional()?.flatten();
        if let Some(i) = at.get(&(bunch, if bunch.is_some() { None } else { Some(*face) })) {
            out[*i].apart.push(*person);
        }
    }
    Ok(out)
}

fn read_mean(b: &[u8]) -> Face {
    std::array::from_fn(|i| b.get(i * 4..i * 4 + 4).map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])))
}

fn write_mean(v: &Face) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn alike(a: &Face, b: &Face) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Pairs that are alike enough, the closest first. Only the closest few for each, because the rest
/// are found again once those are joined.
fn close_pairs(nodes: &[Node]) -> Vec<(f32, usize, usize)> {
    const ROWS: usize = 512;
    const EACH: usize = 32;
    let all: Vec<f32> = nodes.iter().flat_map(|n| n.mean).collect();
    let n = nodes.len();
    let mut out = Vec::new();
    let mut alike = vec![0.0; ROWS * n];
    for (b, rows) in all.chunks(ROWS * DIM).enumerate() {
        let k = rows.len() / DIM;
        multiply(1.0, Table::new(rows, k, DIM, DIM), Table::new(&all, n, DIM, DIM).turned(), &mut alike, n);
        for (i, row) in alike.chunks_exact(n).take(k).enumerate() {
            let i = b * ROWS + i;
            let mut near: Vec<(f32, usize, usize)> = (i + 1..n).filter(|j| row[*j] >= SAME).map(|j| (row[j], i, j)).collect();
            if near.len() > EACH {
                near.select_nth_unstable_by(EACH, |a, b| b.0.total_cmp(&a.0));
                near.truncate(EACH);
            }
            out.extend(near);
        }
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    out
}

/// Join what is alike until nothing is. Returns which nodes belong together.
fn join(mut nodes: Vec<Node>, settled: &HashSet<i64>) -> Vec<(Node, Vec<usize>)> {
    let fixed = |p: Option<i64>| p.filter(|p| settled.contains(p));
    let may = |a: &Node, b: &Node| {
        let one_person = a.person.is_some() && a.person == b.person;
        let told_apart = a.person.is_some_and(|p| b.apart.contains(&p)) || b.person.is_some_and(|p| a.apart.contains(&p));
        one_person || (!told_apart && (fixed(a.person).is_none() || fixed(b.person).is_none()))
    };
    let mut members: Vec<Vec<usize>> = (0..nodes.len()).map(|i| vec![i]).collect();
    loop {
        // Where each node went in this round.
        let mut into: Vec<usize> = (0..nodes.len()).collect();
        let mut joined = false;
        for (_, a, b) in close_pairs(&nodes) {
            let find = |mut i: usize| {
                while into[i] != i {
                    i = into[i];
                }
                i
            };
            let (a, b) = (find(a), find(b));
            if a == b || alike(&nodes[a].mean, &nodes[b].mean) < SAME || !may(&nodes[a], &nodes[b]) {
                continue;
            }
            let (a, b) = (a.min(b), a.max(b));
            let other = nodes[b].clone();
            let (n, m) = (nodes[a].n as f32, other.n as f32);
            let to = &mut nodes[a];
            to.mean = std::array::from_fn(|i| (to.mean[i] * n + other.mean[i] * m) / (n + m));
            to.n += other.n;
            to.person = fixed(to.person).or(fixed(other.person)).or(match (to.person, other.person) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            });
            to.apart.extend(other.apart);
            let more = std::mem::take(&mut members[b]);
            members[a].extend(more);
            into[b] = a;
            joined = true;
        }
        if !joined {
            return nodes.into_iter().zip(members).collect();
        }
        let left = |i: &usize| into[*i] == *i;
        nodes = nodes.iter().enumerate().filter(|(i, _)| left(i)).map(|(_, n)| n.clone()).collect();
        members = members.into_iter().filter(|m| !m.is_empty()).collect();
    }
}

/// Put new faces with the people they belong to, and find new people among the rest. Nobody the
/// user named or hid is ever joined with someone else.
pub fn group(db: &Db) -> Result<()> {
    loop {
        let (before, was) = db.with(|c| {
            let d = decided(c)?;
            let n = nodes(c, &d)?;
            Ok((d, n))
        })?;
        let now = join(was.clone(), &before.settled);
        let fits = db.tx(|c| {
            // The user may have named or moved someone meanwhile.
            if decided(c)? != before {
                return Ok(false);
            }
            for (node, members) in now.iter().filter(|(_, m)| m.len() > 1) {
                let members: Vec<&Node> = members.iter().map(|i| &was[*i]).collect();
                let person = match node.person {
                    Some(p) => p,
                    None => {
                        c.execute("INSERT INTO people DEFAULT VALUES", [])?;
                        c.last_insert_rowid()
                    }
                };
                let bunch = match node.bunch.or_else(|| members.iter().find_map(|m| m.bunch)) {
                    Some(b) => b,
                    None => {
                        c.execute("INSERT INTO bunches(person, n, mean) VALUES(?1, 0, x'')", [person])?;
                        c.last_insert_rowid()
                    }
                };
                c.execute("UPDATE bunches SET person=?1, n=?2, mean=?3 WHERE id=?4", params![person, node.n, write_mean(&node.mean), bunch])?;
                for m in members {
                    match (m.bunch, m.face) {
                        (Some(b), _) if b != bunch => {
                            c.execute("UPDATE faces SET bunch=?1 WHERE bunch=?2", [bunch, b])?;
                            c.execute("DELETE FROM bunches WHERE id=?1", [b])?;
                        }
                        (None, Some(f)) => {
                            c.execute("UPDATE faces SET bunch=?1 WHERE id=?2", [bunch, f])?;
                        }
                        _ => {}
                    }
                }
            }
            tidy(c)?;
            Ok(true)
        })?;
        if fits {
            return Ok(());
        }
    }
}

/// Count a bunch again after faces were taken out or added by hand.
fn recount(c: &Connection, bunch: i64) -> Result<()> {
    let mut stmt = c.prepare_cached("SELECT v FROM faces WHERE bunch=?1")?;
    let (mut sum, mut n) = ([0.0; DIM], 0);
    for v in stmt.query_map([bunch], |r| r.get::<_, Vec<u8>>(0))? {
        if let Some(v) = unpack::<DIM>(&v?) {
            sum.iter_mut().zip(v).for_each(|(s, v)| *s += v);
            n += 1;
        }
    }
    let mean = sum.map(|s| s / n.max(1) as f32);
    c.execute("UPDATE bunches SET n=?1, mean=?2 WHERE id=?3", params![n, write_mean(&mean), bunch])?;
    Ok(())
}

/// Drop what nothing belongs to any more. A name stays as long as one face has it.
fn tidy(c: &Connection) -> Result<()> {
    let mut stmt = c.prepare("SELECT b.id FROM bunches b WHERE b.n != (SELECT COUNT(*) FROM faces f WHERE f.bunch=b.id)")?;
    let changed: Vec<i64> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    for b in changed {
        recount(c, b)?;
    }
    c.execute_batch(
        "DELETE FROM bunches WHERE n=0;
         DELETE FROM people WHERE id NOT IN (SELECT person FROM bunches);
         DELETE FROM apart WHERE person NOT IN (SELECT id FROM people) OR face NOT IN (SELECT id FROM faces);",
    )?;
    Ok(())
}

// ---- what the user says ----

/// A face `?1` and those in its bunch.
const TOGETHER: &str = "SELECT ?1 UNION SELECT f.id FROM faces f JOIN faces g ON g.bunch=f.bunch WHERE g.id=?1";

fn person_of(c: &Connection, face: i64) -> Result<Option<i64>> {
    Ok(c.query_row("SELECT b.person FROM faces f JOIN bunches b ON b.id=f.bunch WHERE f.id=?1", [face], |r| r.get(0)).optional()?)
}

fn clean(name: &str) -> Result<String> {
    let name: String = name.trim().chars().take(60).collect();
    if name.is_empty() { Err(Error::msg("Give this person a name.")) } else { Ok(name) }
}

/// Whoever has this name already, however it is written.
fn called(c: &Connection, name: &str) -> Result<Option<i64>> {
    let name = name.to_lowercase();
    Ok(named(c)?.into_iter().find(|(_, n)| n.to_lowercase() == name).map(|p| p.0))
}

fn named(c: &Connection) -> Result<Vec<(i64, String)>> {
    let mut stmt = c.prepare_cached("SELECT id, name FROM people WHERE name IS NOT NULL")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Every name that was given, for searching.
pub fn names(db: &Db) -> Result<Vec<String>> {
    db.read(|c| Ok(named(c)?.into_iter().map(|p| p.1).collect()))
}

/// Say who someone is. When that name is taken, the two are the same person from now on. Returns
/// who it is now.
pub fn name(db: &Db, person: i64, name: &str) -> Result<i64> {
    let name = clean(name)?;
    let id = db.tx(|c| {
        if let Some(same) = called(c, &name)?.filter(|p| *p != person) {
            c.execute("DELETE FROM apart WHERE person=?1 AND face IN (SELECT f.id FROM faces f JOIN bunches b ON b.id=f.bunch WHERE b.person=?2)", [same, person])?;
            c.execute("UPDATE bunches SET person=?1 WHERE person=?2", [same, person])?;
            c.execute("UPDATE people SET hidden=0 WHERE id=?1", [same])?;
            tidy(c)?;
            return Ok(same);
        }
        if c.execute("UPDATE people SET name=?1, hidden=0 WHERE id=?2", params![name, person])? == 0 {
            return Err(Error::msg("That person isn't in the list any more."));
        }
        Ok(person)
    })?;
    db.bump();
    Ok(id)
}

/// Give one face to someone. It wasn't put with them, so it must look different, and it gets a
/// bunch of its own.
fn give(c: &Connection, face: i64, person: i64) -> Result<()> {
    c.execute("INSERT INTO bunches(person, n, mean) VALUES(?1, 0, x'')", [person])?;
    if c.execute("UPDATE faces SET bunch=?1 WHERE id=?2", [c.last_insert_rowid(), face])? == 0 {
        return Err(Error::msg("That face isn't in the library any more."));
    }
    Ok(())
}

/// Say who one face is. Everyone it was put together with gets the name too, unless they had one.
pub fn name_face(db: &Db, face: i64, name: &str) -> Result<i64> {
    let name = clean(name)?;
    let (now, known) = db.read(|c| {
        let now = person_of(c, face)?;
        let known = match now {
            Some(p) => c.query_row("SELECT name IS NOT NULL FROM people WHERE id=?1", [p], |r| r.get(0))?,
            None => false,
        };
        Ok((now, known))
    })?;
    if let Some(p) = now.filter(|_| !known) {
        return self::name(db, p, &name);
    }
    let id = db.tx(|c| {
        let to = match called(c, &name)? {
            Some(p) => p,
            None => {
                c.execute("INSERT INTO people(name) VALUES(?1)", [&name])?;
                c.last_insert_rowid()
            }
        };
        if now == Some(to) {
            return Ok(to);
        }
        if let Some(was) = now {
            c.execute("INSERT OR IGNORE INTO apart VALUES(?1,?2)", [face, was])?;
        }
        c.execute("DELETE FROM apart WHERE face=?1 AND person=?2", [face, to])?;
        give(c, face, to)?;
        tidy(c)?;
        Ok(to)
    })?;
    group(db)?;
    db.bump();
    Ok(id)
}

/// Say that these photos don't show someone after all.
pub fn not(db: &Db, person: i64, photos: &[i64]) -> Result<()> {
    db.tx(|c| {
        let list = json!(photos).to_string();
        let mine = "SELECT f.id FROM faces f JOIN bunches b ON b.id=f.bunch WHERE b.person=?1 AND f.quick IN (SELECT quick FROM files WHERE id IN (SELECT value FROM json_each(?2)))";
        c.execute(&format!("INSERT OR IGNORE INTO apart SELECT id, ?1 FROM ({mine})"), params![person, list])?;
        c.execute(&format!("UPDATE faces SET bunch=NULL WHERE id IN ({mine})"), params![person, list])?;
        tidy(c)
    })?;
    group(db)?;
    db.bump();
    Ok(())
}

/// Answer a guess from `possible`: this face is them, and so are the ones it was put with.
pub fn yes(db: &Db, person: i64, face: i64) -> Result<()> {
    db.tx(|c| {
        let settled = decided(c)?.settled;
        if !settled.contains(&person) {
            return Err(Error::msg("That person isn't in the list any more."));
        }
        if person_of(c, face)?.is_some_and(|p| settled.contains(&p)) {
            return Err(Error::msg("Someone else has that face by now."));
        }
        c.execute(&format!("DELETE FROM apart WHERE person=?2 AND face IN ({TOGETHER})"), [face, person])?;
        if c.execute("UPDATE bunches SET person=?1 WHERE id=(SELECT bunch FROM faces WHERE id=?2)", [person, face])? == 0 {
            give(c, face, person)?;
        }
        tidy(c)
    })?;
    // Others may be close enough to this one.
    group(db)?;
    db.bump();
    Ok(())
}

/// Answer guesses from `possible`: these aren't them, and neither are the ones they were put with.
pub fn no(db: &Db, person: i64, faces: &[i64]) -> Result<()> {
    db.tx(|c| {
        for face in faces {
            c.execute(&format!("INSERT OR IGNORE INTO apart SELECT id, ?2 FROM faces WHERE id IN ({TOGETHER})"), [face, &person])?;
        }
        Ok(())
    })?;
    db.bump();
    Ok(())
}

/// Leave someone out of the list, or bring them back.
pub fn hide(db: &Db, person: i64, on: bool) -> Result<()> {
    db.with(|c| Ok(c.execute("UPDATE people SET hidden=?1 WHERE id=?2", params![on, person])?))?;
    db.bump();
    Ok(())
}

/// Forget every face and every name.
pub fn forget(db: &Db, thumbs: &Thumbs) -> Result<()> {
    db.tx(|c| Ok(c.execute_batch("DELETE FROM apart; DELETE FROM faces; DELETE FROM bunches; DELETE FROM people; DELETE FROM looked;")?))?;
    for f in std::fs::read_dir(&thumbs.dir)?.flatten().filter(|f| f.file_name().to_string_lossy().starts_with("face-")) {
        std::fs::remove_file(f.path())?;
    }
    db.bump();
    Ok(())
}

// ---- what the app shows ----

/// Photos that someone is in, as a condition.
pub fn photos_sql(person: i64) -> String {
    format!("quick IN (SELECT f.quick FROM faces f JOIN bunches b ON b.id=f.bunch WHERE b.person={person})")
}

/// Each person with their photos and their best face: `(person, photos, face)`.
fn counts(c: &Connection) -> Result<Vec<(i64, i64, i64)>> {
    let mut stmt = c.prepare_cached(&format!(
        // The face is the one from the row with the largest value. A large and clear one.
        "SELECT b.person, COUNT(DISTINCT files.id), f.id, MAX(f.clear + min(f.h, 0.4))
         FROM faces f JOIN bunches b ON b.id=f.bunch JOIN files ON files.quick=f.quick AND {ONE} GROUP BY b.person"
    ))?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Everyone worth showing: those with a name first, then those in the most photos. Someone without
/// a name may come with who it could be.
pub fn list(db: &Db) -> Result<Vec<Value>> {
    db.read(|c| {
        let names: HashMap<i64, String> = named(c)?.into_iter().collect();
        let hidden: HashSet<i64> = pairs(c, "SELECT id, hidden FROM people WHERE hidden=1")?.into_iter().map(|p| p.0).collect();
        let mut stmt = c.prepare_cached("SELECT person, mean FROM bunches")?;
        let mut bunches: HashMap<i64, Vec<Face>> = HashMap::new();
        for r in stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, Vec<u8>>(1)?)))? {
            let (person, mean) = r?;
            bunches.entry(person).or_default().push(read_mean(&mean));
        }
        let near = |a: i64, b: i64| bunches[&a].iter().flat_map(|x| bunches[&b].iter().map(move |y| alike(x, y))).fold(-1.0, f32::max);
        let mut people = counts(c)?;
        people.retain(|(id, n, _)| names.contains_key(id) || *n >= OFTEN);
        people.sort_by_key(|(id, n, _)| (!names.contains_key(id), -n, *id));
        Ok(people
            .into_iter()
            .map(|(id, n, face)| {
                let maybe = if names.contains_key(&id) { None } else {
                    names.iter().filter(|(k, _)| bunches.contains_key(k)).map(|(k, name)| (near(id, *k), name)).filter(|(a, _)| *a >= MAYBE).max_by(|a, b| a.0.total_cmp(&b.0))
                };
                json!({"id": id, "name": names.get(&id), "count": n, "face": face, "hidden": hidden.contains(&id), "maybe": maybe.map(|m| m.1)})
            })
            .collect())
    })
}

/// Faces that could be someone with a name and weren't put with them, the most alike first. Ones
/// that were put together are one guess.
pub fn possible(db: &Db, person: i64) -> Result<Vec<Value>> {
    db.read(|c| {
        let d = decided(c)?;
        let all = nodes(c, &d)?;
        let mine: Vec<&Face> = all.iter().filter(|n| n.person == Some(person)).map(|n| &n.mean).collect();
        if !d.settled.contains(&person) {
            return Ok(vec![]);
        }
        let mut near: Vec<(f32, &Node)> = all
            .iter()
            .filter(|n| !n.apart.contains(&person) && n.person.is_none_or(|p| !d.settled.contains(&p)))
            .map(|n| (mine.iter().map(|m| alike(m, &n.mean)).fold(-1.0, f32::max), n))
            .filter(|(a, _)| *a >= GUESS)
            .collect();
        near.sort_by(|a, b| b.0.total_cmp(&a.0));
        // Whoever is in a photo together with them is someone else.
        let mut stmt = c.prepare(&format!(
            "SELECT f.id, files.id, COUNT(DISTINCT files.id), MAX(f.clear + min(f.h, 0.4)) FROM faces f JOIN files ON files.quick=f.quick AND {ONE}
             WHERE (f.id=?1 OR f.bunch=?2) AND NOT EXISTS (
               SELECT 1 FROM faces g JOIN faces h ON h.quick=g.quick JOIN bunches b ON b.id=h.bunch WHERE (g.id=?1 OR g.bunch=?2) AND b.person=?3)
             HAVING COUNT(*)>0"
        ))?;
        let mut out = Vec::new();
        for (a, n) in near {
            let found = stmt.query_row(params![n.face, n.bunch, person], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))).optional()?;
            if let Some((face, photo, count)) = found {
                out.push(json!({"face": face, "photo": photo, "count": count, "alike": a}));
            }
            if out.len() == GUESSES {
                break;
            }
        }
        Ok(out)
    })
}

/// How many people the list has, without the hidden ones.
pub fn count(db: &Db) -> Result<i64> {
    db.read(|c| {
        Ok(c.query_row(
            &format!(
                "SELECT COUNT(*) FROM (SELECT p.name FROM faces f JOIN bunches b ON b.id=f.bunch JOIN people p ON p.id=b.person AND p.hidden=0
                 JOIN files ON files.quick=f.quick AND {ONE} GROUP BY p.id HAVING p.name IS NOT NULL OR COUNT(DISTINCT files.id)>={OFTEN})"
            ),
            [],
            |r| r.get(0),
        )?)
    })
}

/// The faces in one photo, from left to right, with who they are when that is known.
pub fn in_photo(c: &Connection, quick: &str) -> Result<Vec<Value>> {
    let mut stmt = c.prepare_cached(
        "SELECT f.id, p.id, p.name FROM faces f LEFT JOIN bunches b ON b.id=f.bunch LEFT JOIN people p ON p.id=b.person WHERE f.quick=?1 ORDER BY f.x",
    )?;
    let rows = stmt.query_map([quick], |r| Ok(json!({"face": r.get::<_, i64>(0)?, "person": r.get::<_, Option<i64>>(1)?, "name": r.get::<_, Option<String>>(2)?})))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Where a face is, and a photo in the library that shows it.
pub(crate) fn whereabouts(db: &Db, face: i64) -> Result<Option<(i64, [f64; 4])>> {
    db.read(|c| {
        Ok(c.query_row(
            "SELECT files.id, f.x, f.y, f.w, f.h FROM faces f JOIN files ON files.quick=f.quick AND files.parent IS NULL WHERE f.id=?1 ORDER BY files.is_extra LIMIT 1",
            [face],
            |r| Ok((r.get(0)?, [r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?])),
        )
        .optional()?)
    })
}

/// Save a square picture of a face, cut from the photo it is in.
pub(crate) fn portrait(photo: &std::path::Path, place: [f64; 4], to: &std::path::Path) -> Option<()> {
    write_jpeg(to, &cut(&decode_rgb(photo, 2048)?, place, 240, 240)?, 85).ok()
}

/// The square around a face, made to have from `least` to `most` pixels on a side.
pub(crate) fn cut(img: &RgbImage, place: [f64; 4], least: u32, most: u32) -> Option<RgbImage> {
    let (w, h) = (f64::from(img.width), f64::from(img.height));
    let [x, y, fw, fh] = [place[0] * w, place[1] * h, place[2] * w, place[3] * h];
    // Some hair and chin around the face, but never more than the photo has.
    let side = (fw.max(fh) * 1.6).min(w).min(h).max(1.0);
    let left = (x + fw / 2.0 - side / 2.0).clamp(0.0, w - side);
    let top = (y + fh * 0.45 - side / 2.0).clamp(0.0, h - side);
    let (left, top, side) = (left as usize, top as usize, side as u32);
    let wide = img.width as usize;
    let lines = (top..top + side as usize).map(|y| (y * wide + left) * 3);
    let pixels: Vec<u8> = lines.flat_map(|i| &img.pixels[i..i + side as usize * 3]).copied().collect();
    let part = image::RgbImage::from_raw(side, side, pixels)?;
    let to = side.clamp(least, most);
    let small = image::imageops::resize(&part, to, to, image::imageops::FilterType::Triangle);
    Some(RgbImage { width: to, height: to, pixels: small.into_raw() })
}
