//! Search by what a photo shows. Every picture gets a short list of numbers from the model in
//! `clip`, kept in the index, and a search is a comparison of its own list with each of them.

use parking_lot::Mutex;
use rayon::prelude::*;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::clip::{Pictures, Vector, Words, DIM};
use crate::db::Db;
use crate::decode::decode_rgb;
use crate::error::Result;
use crate::indexer::{quiet_pool, roots, Ctl, WANTED};
use crate::library;
use crate::model::Model;
use crate::people;
use crate::search;
use crate::thumbs::Thumbs;

/// Kept by content, so copies on other drives share one and it outlives a moved file.
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS meaning(quick TEXT PRIMARY KEY, v BLOB NOT NULL);";

const MISSING: &str = "NOT EXISTS (SELECT 1 FROM meaning m WHERE m.quick=files.quick)";

// Measured on 1,200 labelled photos from COCO with 48 searches, 16 of them for things that
// weren't there: 9 in 10 photos shown were right, and a search for something absent found 0.6.
/// A photo closer than this to the words is shown.
const CLOSE: f32 = 0.19;
/// Much weaker than the best one is left out, even when it is close enough.
const BEHIND_BEST: f32 = 0.08;
/// Some photos are a little close to any words at all. This much of that is taken off.
const COMMON: f32 = 0.5;
/// How close a photo is to everyday words on average.
const USUAL: f32 = 0.1;
/// Words of many kinds, none of them a better guess than another.
const EVERYDAY: &str = "beach mountain city street garden kitchen office party wedding family friends baby children \
    man woman food dinner drink flower tree sky sunset snow rain night river lake house building road shop music \
    sport game school hospital art painting sign document map screen toy shoes dress hat hand face animal fish insect";

const MOST: usize = 500;

// ---- the index ----

/// How many pictures are still to be read. None while it is off.
pub fn pending(db: &Db, model: &Model) -> Result<i64> {
    if !model.ready() {
        return Ok(0);
    }
    db.read(|c| Ok(c.query_row(&format!("SELECT COUNT(*) FROM files WHERE {WANTED} AND {MISSING}"), [], |r| r.get(0))?))
}

/// Whole numbers from -127 to 127. An eighth of the room, and the same photos are found.
pub(crate) fn pack(v: &[f32]) -> Vec<u8> {
    let top = v.iter().fold(1e-12f32, |m, x| m.max(x.abs()));
    v.iter().map(|x| (x / top * 127.0).round() as i8 as u8).collect()
}

/// The list again, at length one.
pub(crate) fn unpack<const N: usize>(packed: &[u8]) -> Option<[f32; N]> {
    let v: [f32; N] = std::array::from_fn(|i| packed.get(i).map_or(0.0, |p| *p as i8 as f32));
    let long = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    (packed.len() == N && long > 0.0).then(|| v.map(|x| x / long))
}

/// How close two lists are, from -1 to 1 when `q` has length one.
fn closeness(q: &Vector, packed: &[u8]) -> f32 {
    let (mut dot, mut long) = ([0f32; 8], 0i32);
    for (q, p) in q.chunks_exact(8).zip(packed.chunks_exact(8)) {
        for i in 0..8 {
            let p = p[i] as i8;
            dot[i] += q[i] * p as f32;
            long += p as i32 * p as i32;
        }
    }
    dot.iter().sum::<f32>() / (long as f32).sqrt().max(1.0)
}

struct Todo {
    quick: String,
    source: i64,
    rel: String,
    kind: String,
}

/// Read the pictures that weren't read yet. They are read from thumbnails, so a drive that is
/// unplugged is no problem once it was looked at.
pub(crate) fn pass(db: &Db, thumbs: &Thumbs, ctl: &Ctl, model: &Model) -> Result<()> {
    if !model.ready() || !ctl.carry_on() {
        return Ok(());
    }
    let todo: Vec<Todo> = db.tx(|c| {
        c.execute("DELETE FROM meaning WHERE quick NOT IN (SELECT quick FROM files WHERE quick IS NOT NULL UNION SELECT quick FROM choices)", [])?;
        let mut stmt = c.prepare(&format!("SELECT quick, source, rel, kind FROM files WHERE {WANTED} AND {MISSING} ORDER BY taken DESC, id DESC"))?;
        let rows = stmt.query_map([], |r| Ok(Todo { quick: r.get(0)?, source: r.get(1)?, rel: r.get(2)?, kind: r.get(3)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    if todo.is_empty() {
        return Ok(());
    }
    ctl.total.store(todo.len() as i64, Ordering::SeqCst);
    ctl.done.store(0, Ordering::SeqCst);
    let pictures = Pictures::load(&model.weights())?;
    let mut read = std::collections::HashSet::new();
    for (n, part) in todo.chunks(8).enumerate() {
        if !ctl.carry_on() || !model.ready() {
            break;
        }
        let roots = roots(db)?;
        let new: Vec<&Todo> = part.iter().filter(|t| !read.contains(&t.quick)).collect();
        let (keys, vectors) = quiet_pool().install(|| {
            let (keys, images): (Vec<&String>, Vec<_>) = new
                .par_iter()
                .filter_map(|t| {
                    let path: PathBuf = match thumbs.cached(&t.quick, 480) {
                        Some(p) => p,
                        None => thumbs.get(&t.quick, 480, &roots.get(&t.source)?.join(&t.rel), &t.kind)?,
                    };
                    Some((&t.quick, decode_rgb(&path, 480)?))
                })
                .unzip();
            let vectors = pictures.read(&images);
            (keys, vectors)
        });
        db.tx(|c| {
            let mut stmt = c.prepare_cached("INSERT OR REPLACE INTO meaning(quick, v) VALUES(?1,?2)")?;
            for (quick, v) in keys.iter().zip(&vectors) {
                stmt.execute(params![quick, pack(v)])?;
            }
            Ok(())
        })?;
        read.extend(keys.into_iter().cloned());
        ctl.done.fetch_add(part.len() as i64, Ordering::SeqCst);
        if n % 25 == 24 {
            db.bump();
        }
    }
    db.bump();
    Ok(())
}

// ---- searching ----

/// Turns words into numbers. The model is loaded for the first search and let go when nobody has
/// searched for a while.
#[derive(Default)]
pub struct Finder {
    loaded: Mutex<Option<Loaded>>,
    last: Mutex<Option<(String, Vector)>>,
}

struct Loaded {
    words: Words,
    everyday: Vector,
    used: Instant,
}

impl Finder {
    /// The numbers to look for. Every photo's closeness to these, plus `COMMON * USUAL`, is how
    /// well it fits.
    fn aim(&self, model: &Model, phrase: &str) -> Result<Vector> {
        if let Some((_, v)) = self.last.lock().as_ref().filter(|(p, _)| p == phrase) {
            return Ok(*v);
        }
        let mut slot = self.loaded.lock();
        if slot.is_none() {
            let mut words = Words::load(&model.weights(), &model.merges())?;
            let each = EVERYDAY.split_whitespace().map(|w| words.read(w)).collect::<Result<Vec<_>>>()?;
            let everyday = std::array::from_fn(|i| each.iter().map(|v| v[i]).sum::<f32>() / each.len() as f32);
            *slot = Some(Loaded { words, everyday, used: Instant::now() });
        }
        let l = slot.as_mut().expect("just loaded");
        l.used = Instant::now();
        let v = l.words.read(phrase)?;
        let aim = std::array::from_fn(|i| v[i] - COMMON * l.everyday[i]);
        *self.last.lock() = Some((phrase.to_string(), aim));
        Ok(aim)
    }

    /// Give the memory back when it isn't being used.
    pub fn rest(&self, after: Duration) {
        if let Some(mut slot) = self.loaded.try_lock() {
            if slot.as_ref().is_some_and(|l| l.used.elapsed() >= after) {
                *slot = None;
            }
        }
    }

    /// Photos that look like what was typed and that the normal search didn't find, best first.
    /// Dates and other limits in the words, and the pile and its filters, still count.
    pub fn grid(&self, db: &Db, model: &Model, pile: &str, f: &Value) -> Result<Value> {
        let q = f["q"].as_str().unwrap_or("");
        let phrase = search::parse(q, chrono::Local::now().date_naive()).phrase(&people::names(db)?);
        if !model.ready() || phrase.is_empty() {
            return library::grid_of(db, &[]);
        }
        let aim = self.aim(model, &phrase)?;
        let fits = db.read(|c| fits(c, &aim))?;
        library::grid_of(db, &best(db, &fits, pile, f)?)
    }
}

fn fits(c: &Connection, aim: &Vector) -> Result<HashMap<String, f32>> {
    let mut stmt = c.prepare_cached("SELECT quick, v FROM meaning")?;
    let mut rows = stmt.query([])?;
    let mut out = HashMap::new();
    while let Some(r) = rows.next()? {
        let v = r.get_ref(1)?.as_blob().unwrap_or_default();
        if v.len() == DIM {
            let fit = closeness(aim, v) + COMMON * USUAL;
            if fit >= CLOSE {
                out.insert(r.get(0)?, fit);
            }
        }
    }
    Ok(out)
}

fn best(db: &Db, fits: &HashMap<String, f32>, pile: &str, f: &Value) -> Result<Vec<i64>> {
    let mut wide = f.clone();
    wide["limits"] = json!(true);
    let ((every, mut args), (exact, more)) = (library::pile_sql(pile, &wide), library::pile_sql(pile, f));
    args.extend(more);
    let keys = json!(fits.keys().collect::<Vec<_>>()).to_string();
    args.push(keys.into());
    let mut found: Vec<(f32, i64)> = db.read(|c| {
        let mut stmt = c.prepare(&format!(
            "SELECT id, quick FROM files WHERE ({every}) AND NOT ifnull(({exact}),0) AND quick IN (SELECT value FROM json_each(?))"
        ))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?;
        Ok(rows.map(|r| r.map(|(id, quick)| (fits[&quick], id))).collect::<rusqlite::Result<_>>()?)
    })?;
    found.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
    let top = found.first().map_or(0.0, |x| x.0);
    Ok(found.into_iter().take_while(|x| x.0 >= top - BEHIND_BEST).take(MOST).map(|x| x.1).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packing_keeps_closeness() {
        let unit = |seed: u32| -> Vector {
            let mut x = seed;
            let mut v: Vector = std::array::from_fn(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 8) as f32 / (1 << 24) as f32 - 0.5
            });
            // The real model always has one number far larger than the rest.
            v[133] = 6.0;
            let long = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            v.map(|x| x / long)
        };
        for s in 0..50 {
            let (a, b) = (unit(s * 2 + 1), unit(s * 2 + 2));
            let exact: f32 = a.iter().zip(&b).map(|(a, b)| a * b).sum();
            assert!((closeness(&a, &pack(&b)) - exact).abs() < 0.005);
        }
    }

    /// Run with --release to see what a search costs: cargo test --release large -- --ignored --nocapture
    #[test]
    #[ignore]
    fn a_large_library_is_searched_quickly() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(tmp.path()).unwrap();
        db.tx(|c| {
            for i in 0..100_000u32 {
                let v: Vec<u8> = (0..DIM as u32).map(|d| (i.wrapping_mul(2_654_435_761).wrapping_add(d * 977) >> 7) as u8).collect();
                c.execute("INSERT INTO meaning VALUES(?1,?2)", params![format!("{i:064}"), v])?;
            }
            Ok(())
        })
        .unwrap();
        let aim = [1.0 / (DIM as f32).sqrt(); DIM];
        for _ in 0..3 {
            let t = Instant::now();
            let n = db.read(|c| fits(c, &aim)).unwrap().len();
            println!("{n} fit, {:?}", t.elapsed());
        }
    }
}
