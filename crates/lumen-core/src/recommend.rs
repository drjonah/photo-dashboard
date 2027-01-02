//! Suggestions about what to keep and what could go. Every suggestion rests on something that
//! was measured, and says what. Nothing here marks a photo: that is always the user's choice.

use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;

use crate::error::Result;
use crate::library::{self, FileRow};
use crate::taste;

/// What was measured in one picture.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quality {
    /// How good the picture looks, from -1 to 1. None when it couldn't be opened.
    pub score: Option<f64>,
    /// A practical picture, such as a receipt, rather than a memory.
    pub utility: bool,
    /// People seen at all, also from behind.
    pub people: i64,
    pub faces: i64,
    /// How clear the faces are, from 0 to 1. Only comparable between shots of the same people.
    pub face: Option<f64>,
    /// How much fine detail there is. Only comparable between shots of the same scene.
    pub sharp: Option<f64>,
}

/// Pictures with fewer than this share of the largest one's pixels are smaller copies of it.
const SMALL: f64 = 0.7;
/// Two shots closer than this are equally good, and the other rules decide.
const SAME: f64 = 0.05;
const FACE_WEIGHT: f64 = 0.6;
const SHARP_WEIGHT: f64 = 0.3;
/// At or below this, a picture counts as weak even when it isn't a practical one.
const WEAK: f64 = -0.5;
const PEOPLE: &[&str] = &["people", "adult", "child", "baby", "teen", "crowd"];

pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS scores(
  file INTEGER PRIMARY KEY, quick TEXT NOT NULL, score REAL, utility INTEGER NOT NULL DEFAULT 0,
  people INTEGER NOT NULL DEFAULT 0, faces INTEGER NOT NULL DEFAULT 0, face REAL, sharp REAL);
CREATE INDEX IF NOT EXISTS s_quick ON scores(quick);";

/// Photos that are weak, only practical, or like ones deleted before. People, favorites and album
/// photos are left out, because nothing measured can tell what a picture means to someone.
pub fn ideas_sql() -> String {
    // Two ways of noticing people, because either one can miss someone.
    let labels: String = PEOPLE.iter().map(|w| format!(" AND instr(', '||ifnull(labels,'')||',', ', {w},')=0")).collect();
    format!(
        "kind='photo' AND (id IN (SELECT file FROM scores WHERE utility=1 OR score<={WEAK}) OR quick IN (SELECT quick FROM taste))
         AND fav=0 AND albums=''{labels}
         AND NOT EXISTS (SELECT 1 FROM scores s WHERE s.file=files.id AND s.quick=files.quick AND (s.faces>0 OR s.people>0))
         AND (quick IN (SELECT quick FROM taste) OR EXISTS (SELECT 1 FROM scores s WHERE s.file=files.id AND s.quick=files.quick))"
    )
}

/// Why a photo is suggested, when it is.
pub fn why(c: &Connection, id: i64, quick: &str) -> Result<Option<String>> {
    let suggested = format!("SELECT EXISTS(SELECT 1 FROM files WHERE id=?1 AND {} AND {})", library::OPEN, library::pile_pred("ideas").unwrap_or_default());
    if !c.query_row(&suggested, [id], |r| r.get::<_, bool>(0))? {
        return Ok(None);
    }
    // The person's own choices say more than a score does.
    Ok(match taste::reason(c, quick)? {
        Some(learned) => Some(learned),
        None => known(c, quick)?.and_then(|q| dull_reason(&q)).map(str::to_string),
    })
}

pub fn save(c: &Connection, file: i64, quick: &str, q: &Quality) -> Result<()> {
    c.execute(
        "INSERT OR REPLACE INTO scores(file,quick,score,utility,people,faces,face,sharp) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        params![file, quick, q.score, q.utility, q.people, q.faces, q.face, q.sharp],
    )?;
    Ok(())
}

fn read(r: &rusqlite::Row) -> rusqlite::Result<Quality> {
    Ok(Quality { score: r.get(0)?, utility: r.get(1)?, people: r.get(2)?, faces: r.get(3)?, face: r.get(4)?, sharp: r.get(5)? })
}

/// What is known about these exact contents, from any drive.
pub fn known(c: &Connection, quick: &str) -> Result<Option<Quality>> {
    Ok(c.query_row("SELECT score, utility, people, faces, face, sharp FROM scores WHERE quick=?1 LIMIT 1", [quick], read).optional()?)
}

pub fn for_rows(c: &Connection, rows: &[FileRow]) -> Result<HashMap<i64, Quality>> {
    let mut out = HashMap::new();
    let mut stmt = c.prepare_cached("SELECT score, utility, people, faces, face, sharp FROM scores WHERE file=?1 AND quick=?2")?;
    for r in rows {
        if let Some(q) = stmt.query_row(params![r.id, r.quick], read).optional()? {
            out.insert(r.id, q);
        }
    }
    Ok(out)
}

/// Why a photo is in the dull pile.
fn dull_reason(q: &Quality) -> Option<&'static str> {
    if q.faces > 0 || q.people > 0 {
        None
    } else if q.utility {
        Some("Looks practical, not like a memory")
    } else if q.score.is_some_and(|s| s <= WEAK) {
        Some("Low picture quality")
    } else {
        None
    }
}

/// How the shots in a group of similar photos compare.
pub struct Shots {
    points: HashMap<i64, f64>,
    best: f64,
    faces: bool,
    sharpest: f64,
}

fn pixels(r: &FileRow) -> i64 {
    r.width.unwrap_or(0) * r.height.unwrap_or(0)
}

/// Smaller copies of a larger picture in the same group, such as one sent through a chat app.
pub fn small(rows: &[FileRow]) -> Vec<i64> {
    let most = rows.iter().map(pixels).max().unwrap_or(0) as f64;
    rows.iter().filter(|r| (pixels(r) as f64) < most * SMALL).map(|r| r.id).collect()
}

impl Shots {
    /// None unless every photo in question was measured. Half the facts would favour whichever
    /// photo happened to be looked at first.
    pub fn compare(rows: &[FileRow], quality: &HashMap<i64, Quality>) -> Option<Shots> {
        let small = small(rows);
        let full: Vec<(i64, Quality)> = rows
            .iter()
            .filter(|r| !small.contains(&r.id))
            .map(|r| Some((r.id, *quality.get(&r.id).filter(|q| q.score.is_some())?)))
            .collect::<Option<_>>()?;
        if full.len() < 2 {
            return None;
        }
        // Faces count only when every shot shows as many.
        let faces = full[0].1.faces > 0 && full.iter().all(|(_, q)| q.faces == full[0].1.faces && q.face.is_some());
        let sharpest = if full.iter().all(|(_, q)| q.sharp.is_some()) {
            full.iter().filter_map(|(_, q)| q.sharp).fold(0.0, f64::max)
        } else {
            0.0
        };
        let points: HashMap<i64, f64> = full
            .iter()
            .map(|(id, q)| {
                let mut p = q.score.unwrap_or(0.0);
                if faces {
                    p += FACE_WEIGHT * q.face.unwrap_or(0.0);
                }
                if sharpest > 0.0 {
                    p += SHARP_WEIGHT * q.sharp.unwrap_or(0.0) / sharpest;
                }
                (*id, p)
            })
            .collect();
        let best = points.values().copied().fold(f64::MIN, f64::max);
        Some(Shots { points, best, faces, sharpest })
    }

    /// Whether this is the best shot, or as good as it.
    pub fn good(&self, id: i64) -> bool {
        self.points.get(&id).is_some_and(|p| *p >= self.best - SAME)
    }

    /// What `a` does better than `b`, biggest difference first.
    fn better(&self, a: &Quality, b: &Quality) -> Option<Difference> {
        let mut by = vec![(a.score? - b.score?, Difference::Score)];
        if self.faces {
            by.push((FACE_WEIGHT * (a.face? - b.face?), Difference::Faces));
        }
        if self.sharpest > 0.0 {
            by.push((SHARP_WEIGHT * (a.sharp? - b.sharp?) / self.sharpest, Difference::Sharp));
        }
        by.into_iter().filter(|(d, _)| *d >= SAME / 2.0).max_by(|x, y| x.0.total_cmp(&y.0)).map(|(_, d)| d)
    }
}

#[derive(Clone, Copy)]
enum Difference {
    Score,
    Faces,
    Sharp,
}

/// One short reason per photo: why this one is suggested, and why each other one isn't.
pub fn reasons(rows: &[FileRow], keep: &FileRow, chosen: Option<i64>, quality: &HashMap<i64, Quality>, shots: Option<&Shots>) -> HashMap<i64, &'static str> {
    let small = small(rows);
    let mut out = HashMap::new();
    let mut tally = [0usize; 3];
    for r in rows.iter().filter(|r| r.id != keep.id) {
        let text = if small.contains(&r.id) && !small.contains(&keep.id) {
            "Smaller copy"
        } else if r.kind == "video" && r.camera.is_none() && keep.camera.is_some() {
            "Lost its camera details"
        } else {
            let diff = shots.and_then(|s| s.better(quality.get(&keep.id)?, quality.get(&r.id)?));
            match diff {
                Some(d) => {
                    tally[d as usize] += 1;
                    match d {
                        Difference::Score => "Lower picture quality",
                        Difference::Faces => "Faces are less clear",
                        Difference::Sharp => "Less sharp",
                    }
                }
                None => continue,
            }
        };
        out.insert(r.id, text);
    }
    let why = if chosen == Some(keep.id) {
        Some("You chose this one")
    } else if keep.fav != 0 {
        Some("A favorite")
    } else if shots.is_some_and(|s| s.good(keep.id)) && tally.iter().any(|n| *n > 0) {
        let top = (0..3).max_by_key(|i| (tally[*i], 3 - i)).unwrap_or(0);
        Some(["Best picture quality", "Clearest faces", "Sharpest"][top])
    } else if !small.is_empty() && !small.contains(&keep.id) {
        Some("Full size")
    } else {
        None
    };
    if let Some(why) = why {
        out.insert(keep.id, why);
    }
    out
}

/// How much fine detail a picture has: how strongly each point differs from its neighbours.
pub fn sharpness(img: &crate::decode::RgbImage) -> Option<f64> {
    let (w, h) = (img.width as usize, img.height as usize);
    if w < 3 || h < 3 || img.pixels.len() < w * h * 3 {
        return None;
    }
    let gray: Vec<f64> = img.pixels.chunks_exact(3).map(|p| 0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64).collect();
    let (mut sum, mut squares) = (0.0, 0.0);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let d = 4.0 * gray[i] - gray[i - 1] - gray[i + 1] - gray[i - w] - gray[i + w];
            sum += d;
            squares += d * d;
        }
    }
    let n = ((w - 2) * (h - 2)) as f64;
    // The spread, not its square, so twice the detail counts as twice as sharp.
    Some((squares / n - (sum / n).powi(2)).max(0.0).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::RgbImage;

    fn picture(soft: usize) -> RgbImage {
        let (w, h) = (64usize, 64usize);
        let at = |x: usize, y: usize| if (x / 4 + y / 4) % 2 == 0 { 220.0 } else { 30.0 };
        let mut pixels = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let (mut s, mut n) = (0.0, 0.0);
                for yy in y.saturating_sub(soft)..=(y + soft).min(h - 1) {
                    for xx in x.saturating_sub(soft)..=(x + soft).min(w - 1) {
                        s += at(xx, yy);
                        n += 1.0;
                    }
                }
                pixels.extend([(s / n) as u8; 3]);
            }
        }
        RgbImage { width: w as u32, height: h as u32, pixels }
    }

    #[test]
    fn blur_lowers_sharpness() {
        let s: Vec<f64> = [0, 1, 3].map(|b| sharpness(&picture(b)).unwrap()).to_vec();
        assert!(s[0] > s[1] * 1.3 && s[1] > s[2] * 1.3, "{s:?}");
        let flat = RgbImage { width: 8, height: 8, pixels: vec![90; 192] };
        assert_eq!(sharpness(&flat), Some(0.0));
    }
}
