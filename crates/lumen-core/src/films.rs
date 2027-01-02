//! Finding videos that are the same recording saved again, such as one sent through a chat app.
//!
//! A few frames of each are compared, at the same moments. Different takes of one scene are not the
//! same recording, and are left apart.

use rayon::prelude::*;
use rusqlite::params;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::Ordering;

use crate::db::Db;
use crate::decode::video_frames;
use crate::error::Result;
use crate::indexer::{quiet_pool, roots, Ctl};
use crate::library::{self, ITEM};
use crate::phash::{self, gather, Alike, Print};

/// Where the frames are taken, as parts of the whole length.
const MOMENTS: [f64; 5] = [0.1, 0.3, 0.5, 0.7, 0.9];
/// Frames with a picture in them that it takes to say anything.
const ENOUGH: usize = 3;
/// The length of the fingerprint of one frame.
const ONE: usize = 22;
/// Written down for a video that can't be read, so that it isn't tried over and over.
const UNREADABLE: &str = "-";
/// Videos read before the groups are made again.
const OFTEN: usize = 200;

/// Saving a video again changes its length by a few frames at most.
fn same_length(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.5 + 0.005 * a.max(b)
}

/// The fingerprints of a few frames, one after the other.
fn fingerprint(path: &Path, secs: f64) -> Option<String> {
    let at = MOMENTS.map(|m| m * secs);
    video_frames(path, phash::DECODE, &at)?.iter().map(phash::of).collect()
}

/// A video ready for comparing.
pub struct Film {
    id: i64,
    secs: f64,
    frames: Vec<Print>,
}

impl Film {
    pub fn parse(id: i64, prints: &str, secs: Option<f64>, taken: Option<&str>) -> Option<Film> {
        let frames: Vec<Print> = (0..MOMENTS.len()).map(|i| Print::parse(id, prints.get(i * ONE..(i + 1) * ONE)?, taken)).collect::<Option<_>>()?;
        Some(Film { id, secs: secs?, frames })
    }

    pub fn alike(&self, o: &Film, how: Alike) -> bool {
        if !same_length(self.secs, o.secs) {
            return false;
        }
        let pairs: Vec<_> = self.frames.iter().zip(&o.frames).filter(|(a, b)| !a.blank() && !b.blank()).collect();
        let same = pairs.iter().filter(|(a, b)| a.alike(b, how)).count();
        // One may be off, where a cut falls between two frames.
        pairs.len() >= ENOUGH && same >= ENOUGH && same + 1 >= pairs.len()
    }
}

/// Groups of two or more videos that are the same recording.
pub fn groups(mut films: Vec<Film>, how: Alike) -> Vec<Vec<i64>> {
    films.sort_by(|a, b| a.secs.total_cmp(&b.secs).then(a.id.cmp(&b.id)));
    let pairs = (0..films.len())
        .into_par_iter()
        .flat_map_iter(|i| {
            let films = &films;
            (i + 1..films.len())
                .take_while(move |&j| same_length(films[i].secs, films[j].secs))
                .filter(move |&j| films[i].alike(&films[j], how))
                .map(move |j| (i as u32, j as u32))
        })
        .collect();
    gather(&films.iter().map(|f| f.id).collect::<Vec<_>>(), pairs)
}

struct Todo {
    id: i64,
    source: i64,
    rel: String,
    quick: String,
    secs: f64,
    print: Option<String>,
}

/// Videos that were not looked at yet, and that are as long as another one. The rest can't be the
/// same recording as anything, so they needn't be read.
fn todo(db: &Db) -> Result<Vec<Todo>> {
    let mut all: Vec<Todo> = db.read(|c| {
        let mut stmt = c.prepare_cached(&format!(
            "SELECT id, source, rel, quick, duration, phash FROM files WHERE {ITEM} AND kind='video' AND quick IS NOT NULL AND duration>0 ORDER BY duration, id"
        ))?;
        let rows = stmt.query_map([], |r| {
            Ok(Todo { id: r.get(0)?, source: r.get(1)?, rel: r.get(2)?, quick: r.get(3)?, secs: r.get(4)?, print: r.get(5)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    let wanted: Vec<bool> = (0..all.len())
        .map(|i| {
            let (a, near) = (&all[i], |b: &&Todo| same_length(b.secs, all[i].secs));
            a.print.is_none()
                && (all[i + 1..].iter().take_while(near).any(|b| b.quick != a.quick)
                    || all[..i].iter().rev().take_while(near).any(|b| b.quick != a.quick))
        })
        .collect();
    let mut wanted = wanted.into_iter();
    all.retain(|_| wanted.next().unwrap_or(false));
    Ok(all)
}

/// How many videos are still to be looked at.
pub fn pending(db: &Db) -> Result<i64> {
    Ok(todo(db)?.len() as i64)
}

pub fn pass(db: &Db, ctl: &Ctl) -> Result<()> {
    let todo = todo(db)?;
    if todo.is_empty() {
        return Ok(());
    }
    ctl.total.store(todo.len() as i64, Ordering::SeqCst);
    ctl.done.store(0, Ordering::SeqCst);
    let mut known: HashMap<String, String> = db.read(|c| {
        let mut stmt = c.prepare("SELECT quick, phash FROM files WHERE kind='video' AND quick IS NOT NULL AND phash IS NOT NULL")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    let mut new = 0;
    for part in todo.chunks(2) {
        if !ctl.carry_on() {
            break;
        }
        let roots = roots(db)?;
        let prints: Vec<Option<String>> = quiet_pool().install(|| {
            part.par_iter()
                .map(|t| {
                    if let Some(print) = known.get(&t.quick) {
                        return Some(print.clone());
                    }
                    let path = roots.get(&t.source)?.join(&t.rel);
                    let print = path.is_file().then(|| fingerprint(&path, t.secs))?;
                    // A drive that was just unplugged says nothing about the video.
                    print.or_else(|| path.is_file().then(|| UNREADABLE.to_string()))
                })
                .collect()
        });
        db.tx(|c| {
            for (t, print) in part.iter().zip(&prints) {
                if let Some(print) = print {
                    new += c.execute("UPDATE files SET phash=?1 WHERE id=?2 AND quick=?3", params![print, t.id, t.quick])?;
                }
            }
            Ok(())
        })?;
        known.extend(part.iter().zip(prints).filter_map(|(t, print)| Some((t.quick.clone(), print?))));
        ctl.done.fetch_add(part.len() as i64, Ordering::SeqCst);
        if new >= OFTEN {
            new = 0;
            library::regroup_similar(db)?;
        }
    }
    if new > 0 {
        library::regroup_similar(db)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(id: i64, secs: f64, frames: [u64; 5]) -> Film {
        let prints: String = frames.iter().map(|f| format!("{f:016x}808080")).collect();
        Film::parse(id, &prints, Some(secs), None).unwrap()
    }

    const A: [u64; 5] = [0xff00ff, 0xf0f0f0f0, 0x12345678, 0xabcdef01, 0x55aa55aa];

    #[test]
    fn the_same_recording_matches_and_others_do_not() {
        let a = film(1, 20.0, A);
        let mut one_off = A;
        one_off[2] = !one_off[2];
        assert!(a.alike(&film(2, 20.3, one_off), Alike::Normal));
        one_off[4] = !one_off[4];
        assert!(!a.alike(&film(3, 20.0, one_off), Alike::Normal), "two frames differ");
        assert!(!a.alike(&film(4, 21.0, A), Alike::Normal), "another length");
        assert!(!film(5, 9.0, [0; 5]).alike(&film(6, 9.0, [0; 5]), Alike::Loose), "black videos say nothing");
        assert_eq!(groups(vec![film(9, 20.0, A), film(8, 50.0, A), film(7, 20.1, A)], Alike::Normal), vec![vec![7, 9]]);
    }
}
