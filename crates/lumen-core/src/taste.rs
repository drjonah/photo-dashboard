//! Suggestions learned from what the person kept and deleted. A photo is suggested when nearly all
//! of the past choices most like it were deletions, so the reason given is simply what happened.

use rusqlite::Connection;
use std::collections::{HashMap, HashSet};

use crate::clip::{multiply, Table, DIM};
use crate::db::Db;
use crate::error::Result;
use crate::library::ITEM;
use crate::{meaning, recommend};

/// `choices` is kept by content and outlives the photo, because deleting a photo is the clearest
/// choice there is. `taste` holds how many of the photos most like one were deleted.
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS choices(id INTEGER PRIMARY KEY, quick TEXT NOT NULL UNIQUE, gone INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS taste(quick TEXT PRIMARY KEY, gone INTEGER NOT NULL);";

// Measured on 1,200 labelled photos, pretending to delete one kind of thing and getting one choice
// in 20 wrong. After 600 choices, 9 in 10 suggestions were right, and choices without any pattern
// led to no suggestions.
/// How many past choices a photo is compared with.
const NEAREST: usize = 10;
/// How many of those have to be deletions.
const ENOUGH: usize = 8;
/// Photos less alike than this say nothing about each other.
const ALIKE: f32 = 0.5;
/// Nothing is suggested before there are this many choices, with some of each kind.
const CHOICES: usize = 200;
const OF_EACH: usize = 20;
/// How often this has to be right about choices already made, and on how many of them.
const RIGHT: f32 = 0.8;
const TRIED: usize = 10;
/// Only the latest choices count, so it follows a change of mind and stays quick.
const LATEST: usize = 4000;
const AT_ONCE: usize = 1024;

/// Photos that look like ones deleted before.
pub fn pile_sql() -> String {
    format!("kind='photo' AND {} AND quick IN (SELECT quick FROM taste)", recommend::spare_sql())
}

pub fn reason(c: &Connection, quick: &str) -> Result<Option<String>> {
    use rusqlite::OptionalExtension;
    let gone: Option<i64> = c.query_row("SELECT gone FROM taste WHERE quick=?1", [quick], |r| r.get(0)).optional()?;
    Ok(gone.map(|n| format!("You deleted {n} of the {NEAREST} photos most like this")))
}

/// Write down the choices that say something about a photo itself. Marking an extra copy, or one
/// of several similar shots, only says that one of them was enough.
pub fn remember(db: &Db) -> Result<()> {
    db.tx(|c| {
        c.execute(&format!("DELETE FROM choices WHERE quick IN (SELECT quick FROM files WHERE {ITEM} AND decision IS NULL)"), [])?;
        c.execute(
            &format!(
                "INSERT INTO choices(quick, gone) SELECT quick, MAX(decision='delete') FROM files
                 WHERE {ITEM} AND kind='photo' AND quick IS NOT NULL AND decision IS NOT NULL AND copies=1 AND shot=0
                   AND (decision='keep' OR similar IS NULL)
                 GROUP BY quick
                 ON CONFLICT(quick) DO UPDATE SET gone=excluded.gone WHERE gone!=excluded.gone"
            ),
            [],
        )?;
        Ok(())
    })
}

struct Known {
    rows: Vec<f32>,
    gone: Vec<bool>,
}

/// Work out the suggestions again from every choice so far.
pub fn learn(db: &Db) -> Result<()> {
    remember(db)?;
    let known = db.read(|c| {
        let mut stmt = c.prepare(&format!("SELECT m.v, c.gone FROM choices c JOIN meaning m ON m.quick=c.quick ORDER BY c.id DESC LIMIT {LATEST}"))?;
        let mut rows = stmt.query([])?;
        let mut out = Known { rows: vec![], gone: vec![] };
        while let Some(r) = rows.next()? {
            if let Some(v) = meaning::unpack(r.get_ref(0)?.as_blob().unwrap_or_default()) {
                out.rows.extend(v);
                out.gone.push(r.get(1)?);
            }
        }
        Ok(out)
    })?;
    let found = if known.trusted() { known.suggest(db)? } else { HashMap::new() };
    let old: HashMap<String, i64> = db.read(|c| {
        let mut stmt = c.prepare("SELECT quick, gone FROM taste")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    if found == old {
        return Ok(());
    }
    db.tx(|c| {
        c.execute("DELETE FROM taste", [])?;
        let mut stmt = c.prepare("INSERT INTO taste(quick, gone) VALUES(?1,?2)")?;
        for (quick, gone) in &found {
            stmt.execute((quick, gone))?;
        }
        Ok(())
    })?;
    db.bump();
    Ok(())
}

impl Known {
    /// For each row, how many of the choices most like it were deletions, if that is enough. With
    /// `own`, the rows are choices themselves from that place on, and don't count for themselves.
    fn judge(&self, rows: &[f32], own: Option<usize>) -> Vec<Option<usize>> {
        let (n, all) = (rows.len() / DIM, self.gone.len());
        let mut close = vec![0.0; n * all];
        multiply(1.0, Table::new(rows, n, DIM, DIM), Table::new(&self.rows, all, DIM, DIM).turned(), &mut close, all);
        let mut order: Vec<usize> = Vec::with_capacity(all);
        close
            .chunks_exact(all)
            .enumerate()
            .map(|(i, close)| {
                order.clear();
                order.extend((0..all).filter(|k| close[*k] > ALIKE && own.map(|from| from + i) != Some(*k)));
                if order.len() > NEAREST {
                    order.select_nth_unstable_by(NEAREST - 1, |a, b| close[*b].total_cmp(&close[*a]));
                    order.truncate(NEAREST);
                }
                let gone = order.iter().filter(|k| self.gone[**k]).count();
                (gone >= ENOUGH).then_some(gone)
            })
            .collect()
    }

    /// Whether the choices follow a pattern this can see. It is tried on each choice as if that one
    /// hadn't been made. It has to be right often, and much more often than guessing.
    fn trusted(&self) -> bool {
        let all = self.gone.len();
        let gone = self.gone.iter().filter(|g| **g).count();
        if all < CHOICES || gone < OF_EACH || all - gone < OF_EACH {
            return false;
        }
        let (mut tried, mut right) = (0, 0);
        for (i, rows) in self.rows.chunks(AT_ONCE * DIM).enumerate() {
            let from = i * AT_ONCE;
            for (k, _) in self.judge(rows, Some(from)).iter().enumerate().filter(|(_, j)| j.is_some()) {
                tried += 1;
                right += usize::from(self.gone[from + k]);
            }
        }
        let (right, usual) = (right as f32 / tried.max(1) as f32, gone as f32 / all as f32);
        tried >= TRIED && right >= RIGHT && 1.0 - right <= (1.0 - usual) / 2.0
    }

    fn suggest(&self, db: &Db) -> Result<HashMap<String, i64>> {
        let open: HashSet<String> = db.read(|c| {
            let mut stmt = c.prepare(&format!("SELECT quick FROM files WHERE {} AND kind='photo' AND quick IS NOT NULL", crate::library::OPEN))?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        let mut out = HashMap::new();
        let (mut keys, mut rows) = (Vec::with_capacity(AT_ONCE), Vec::with_capacity(AT_ONCE * DIM));
        let mut settle = |keys: &mut Vec<String>, rows: &mut Vec<f32>| {
            if !keys.is_empty() {
                let judged = self.judge(rows, None);
                out.extend(keys.drain(..).zip(judged).filter_map(|(k, gone)| Some((k, gone? as i64))));
                rows.clear();
            }
        };
        db.read(|c| {
            let mut stmt = c.prepare("SELECT quick, v FROM meaning")?;
            let mut all = stmt.query([])?;
            while let Some(r) = all.next()? {
                let quick: String = r.get(0)?;
                let Some(v) = open.contains(&quick).then(|| meaning::unpack(r.get_ref(1).ok()?.as_blob().ok()?)).flatten() else { continue };
                keys.push(quick);
                rows.extend(v);
                if keys.len() == AT_ONCE {
                    settle(&mut keys, &mut rows);
                }
            }
            settle(&mut keys, &mut rows);
            Ok(())
        })?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run with --release to see what learning costs: cargo test --release learned_quickly -- --ignored --nocapture
    #[test]
    #[ignore]
    fn a_large_library_is_learned_quickly() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(tmp.path()).unwrap();
        db.tx(|c| {
            for i in 0..100_000u32 {
                let v: Vec<u8> = (0..DIM as u32).map(|d| if d % 2 == i % 2 { 100 } else { (i.wrapping_mul(2_654_435_761).wrapping_add(d * 977) >> 28) as u8 }).collect();
                let quick = format!("{i:064}");
                let decision = (i < 5000).then_some(if i % 2 == 0 { "delete" } else { "keep" });
                c.execute("INSERT INTO meaning VALUES(?1,?2)", (&quick, v))?;
                c.execute(
                    "INSERT INTO files(source,rel,dir,name,ext,size,mtime,quick,kind,decision) VALUES(1,?1,'','','jpg',1,1,?1,'photo',?2)",
                    (&quick, decision),
                )?;
            }
            Ok(())
        })
        .unwrap();
        let t = std::time::Instant::now();
        learn(&db).unwrap();
        let n: i64 = db.read(|c| Ok(c.query_row("SELECT COUNT(*) FROM taste", [], |r| r.get(0))?)).unwrap();
        println!("{n} suggested, {:?}", t.elapsed());
        assert_eq!(n, 47_500);
    }
}
