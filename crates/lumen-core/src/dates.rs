//! When a photo was taken, when the photo itself doesn't say.
//!
//! The date a file was last changed is a poor witness: copying between drives can move it, but only
//! ever later. So the file's name is asked first, then its folders, then the earliest date any of
//! its exact copies has. What comes out is always marked as a guess, in the column `dated`:
//!
//! | `dated` | `taken` comes from |
//! | --- | --- |
//! | NULL | the photo itself |
//! | `name` | a file name, with the time of day |
//! | `name-day` | a file name, and only the day is known |
//! | `folder-day` | a folder, and only the day is known |
//! | `folder-month`, `folder-year` | a folder. `taken` is the first moment of that month or year |
//! | `file` | the date the file was last changed |

use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime};
use regex::{Captures, Regex};
use rusqlite::params;
use std::collections::HashMap;
use std::sync::OnceLock;

use crate::db::Db;
use crate::error::Result;
use crate::exif::local_iso;
use crate::library::FileRow;

pub const FILE: &str = "file";

/// Photos whose day is known, or at least guessed.
pub const DAY_KNOWN: &str = "(dated IS NULL OR dated NOT IN ('folder-month','folder-year'))";

/// The last day a photo can be from, so one from "2019" isn't found by looking for January 2019.
pub const LAST_DAY: &str = "CASE dated WHEN 'folder-year' THEN substr(taken,1,4)||'-12-31' \
     WHEN 'folder-month' THEN date(substr(taken,1,10),'+1 month','-1 day') ELSE substr(taken,1,10) END";

/// As much of the date as is known: a day, a month or a year.
pub const KNOWN_PART: &str = "CASE dated WHEN 'folder-year' THEN substr(taken,1,4) WHEN 'folder-month' THEN substr(taken,1,7) ELSE substr(taken,1,10) END";

/// For telling whether two photos are from the same moment. A guess says little about that, so the
/// file's own date is used instead.
pub fn moment(taken: Option<String>, dated: Option<&str>, mtime: i64) -> Option<String> {
    if dated.is_some() { stamp(mtime).map(iso) } else { taken }
}

/// Whether a copy would still give the day settled on if it were the only one left.
pub fn tells_the_day(f: &FileRow, source_rel: &str) -> bool {
    f.dated.is_none() || {
        let (own, _) = guess(&[Evidence::of(source_rel, &f.rel, f.mtime)], Local::now().date_naive());
        f.taken.as_deref().is_some_and(|t| t.get(..10) == own.get(..10))
    }
}

/// What one copy of a file says about its date.
#[derive(Clone, Debug)]
pub struct Evidence {
    /// From the top of the drive, with the name at the end.
    path: String,
    mtime: i64,
}

impl Evidence {
    pub fn of(source_rel: &str, rel: &str, mtime: i64) -> Self {
        Self { path: format!("{source_rel}/{rel}"), mtime }
    }

    fn folders_and_name(&self) -> (Vec<&str>, &str) {
        let mut parts: Vec<&str> = self.path.split('/').filter(|p| !p.is_empty()).collect();
        let name = parts.pop().unwrap_or("");
        (parts, name.rsplit_once('.').map_or(name, |(stem, _)| stem))
    }
}

/// The best guess from all copies of a file together, and where it is from.
pub fn guess(copies: &[Evidence], today: NaiveDate) -> (String, &'static str) {
    let latest = today + Duration::days(1);
    let stamps: Vec<NaiveDateTime> = copies.iter().filter_map(|e| stamp(e.mtime)).collect();
    // Drives and archives without a clock write 1970 or 1980.
    let changed = stamps.iter().filter(|t| t.year() >= 1990 && t.date() <= latest).min().copied();

    let named = copies.iter().filter_map(|e| from_name(e.folders_and_name().1)).filter(|(day, _)| *day <= latest);
    if let Some((day, clock)) = named.min_by_key(|(day, clock)| (*day, clock.is_none(), *clock)) {
        let clock = clock.or_else(|| stamps.iter().filter(|t| t.date() == day).min().map(|t| t.time()));
        return match clock {
            Some(clock) => (iso(day.and_time(clock)), "name"),
            None => (noon(day), "name-day"),
        };
    }
    let filed = copies.iter().filter_map(|e| from_folders(&e.folders_and_name().0)).filter(|s| s.from <= today);
    if let Some(s) = filed.min_by_key(|s| (s.to - s.from, s.from)) {
        // A file can't be older than its photo. So one last changed before or during that time
        // is a closer witness than the folder. (A day of room, for other time zones.)
        if changed.is_none_or(|t| t.date() > s.to + Duration::days(1)) {
            return match s.kind {
                "folder-day" => (noon(s.from), s.kind),
                kind => (iso(s.from.and_time(NaiveTime::MIN)), kind),
            };
        }
    }
    let when = changed.or_else(|| stamps.iter().min().copied()).unwrap_or_default();
    (iso(when), FILE)
}

fn stamp(mtime: i64) -> Option<NaiveDateTime> {
    crate::events::parse_taken(&local_iso(mtime.div_euclid(1_000_000_000))?)
}

fn iso(t: NaiveDateTime) -> String {
    t.format("%Y-%m-%dT%H:%M:%S").to_string()
}

fn noon(day: NaiveDate) -> String {
    format!("{day}T12:00:00")
}

macro_rules! pattern {
    ($re:expr) => {{
        static R: OnceLock<Regex> = OnceLock::new();
        R.get_or_init(|| Regex::new($re).unwrap())
    }};
}

fn int(c: &Captures, i: usize) -> Option<u32> {
    c.get(i)?.as_str().parse().ok()
}

fn ymd(c: &Captures) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(int(c, 1)? as i32, int(c, 2)?, int(c, 3)?)
}

/// The day, and the time if it is there, that phones and apps write into file names.
fn from_name(stem: &str) -> Option<(NaiveDate, Option<NaiveTime>)> {
    // Seconds or milliseconds since 1970: iPhone screen recordings, and pictures saved by Facebook.
    if let Some(c) = pattern!(r"^(?:RPReplay_Final(\d{10})|FB_IMG_(\d{10})\d{3}|(\d{10})\d{3})(?:\D|$)").captures(stem) {
        let secs: i64 = c.iter().skip(1).flatten().next()?.as_str().parse().ok()?;
        let t = crate::events::parse_taken(&local_iso(secs)?)?;
        return (t.year() >= 2005).then(|| (t.date(), Some(t.time())));
    }
    // 20190704153012
    if let Some(c) = pattern!(r"(?:^|\D)((?:199|20\d)\d)(\d\d)(\d\d)(\d\d)(\d\d)(\d\d)(?:\d{3})?(?:[^0-9A-Za-z]|$)").captures(stem) {
        if let (Some(day), Some(clock)) = (ymd(&c), NaiveTime::from_hms_opt(int(&c, 4)?, int(&c, 5)?, int(&c, 6)?)) {
            return Some((day, Some(clock)));
        }
    }
    // 20190704, 2019-07-04, 2019_07_04 or 2019.07.04
    let c = pattern!(r"(?:^|\D)((?:199|20\d)\d)(\d\d)(\d\d)(?:T|[^0-9A-Za-z]|$)")
        .captures(stem)
        .filter(|c| ymd(c).is_some())
        .or_else(|| pattern!(r"(?:^|\D)((?:19|20)\d\d)[-_.](\d\d)[-_.](\d\d)(?:T|[^0-9A-Za-z]|$)").captures(stem))?;
    let day = ymd(&c)?;
    let clock = clock_after(&stem[c.get(3)?.end()..]);
    // Pixel phones write the time in Greenwich.
    if let (true, Some(clock)) = (stem.starts_with("PXL_"), clock) {
        let t = crate::events::parse_taken(&local_iso(day.and_time(clock).and_utc().timestamp())?)?;
        return Some((t.date(), Some(t.time())));
    }
    Some((day, clock))
}

/// "_153012", " 15.30.12", "-15-30-12" or " at 3.30.12 PM", right after the day.
fn clock_after(rest: &str) -> Option<NaiveTime> {
    let c = pattern!(
        r"^[\sT_.,-]+(?:at\s+)?(?:(\d\d)(\d\d)(\d\d)(?:\d{3})?|(\d{1,2})[-_.:h](\d\d)[-_.:m](\d\d))(?:\s*([AaPp])\.?[Mm]\b)?(?:[^0-9A-Za-z]|$)"
    )
    .captures(rest)?;
    let at = if c.get(1).is_some() { 1 } else { 4 };
    let mut hour = int(&c, at)?;
    if let Some(half) = c.get(7) {
        hour = hour % 12 + if half.as_str().eq_ignore_ascii_case("p") { 12 } else { 0 };
    }
    NaiveTime::from_hms_opt(hour, int(&c, at + 1)?, int(&c, at + 2)?)
}

/// The days a folder stands for, both included.
#[derive(Debug, PartialEq)]
struct Span {
    from: NaiveDate,
    to: NaiveDate,
    kind: &'static str,
}

fn a_day(day: NaiveDate) -> Option<Span> {
    Some(Span { from: day, to: day, kind: "folder-day" })
}

fn a_month(year: u32, month: u32) -> Option<Span> {
    let from = NaiveDate::from_ymd_opt(year as i32, month, 1)?;
    Some(Span { from, to: from + chrono::Months::new(1) - Duration::days(1), kind: "folder-month" })
}

fn a_year(year: u32) -> Option<Span> {
    let day = |m, d| NaiveDate::from_ymd_opt(year as i32, m, d);
    Some(Span { from: day(1, 1)?, to: day(12, 31)?, kind: "folder-year" })
}

/// "jul" or "july", and only those: "Maria 2019" is not from March.
fn month_named(word: &str) -> Option<u32> {
    const NAMES: [&str; 12] =
        ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    let word = word.to_lowercase();
    NAMES.iter().position(|n| word == *n || word == n[..3] || (word == "sept" && *n == "september")).map(|i| i as u32 + 1)
}

/// The nearest folder that names a date.
fn from_folders(folders: &[&str]) -> Option<Span> {
    for depth in (1..=folders.len()).rev() {
        let plain = |up: usize| depth.checked_sub(up).map(|i| folders[i]);
        // 2019/07/04 and 2019/07-July
        let year = |s: Option<&str>| s.filter(|s| pattern!(r"^(?:19|20)\d\d$").is_match(s))?.parse::<u32>().ok();
        let two = |s: Option<&str>| s.filter(|s| pattern!(r"^\d{1,2}$").is_match(s))?.parse::<u32>().ok();
        if let (Some(y), Some(m), Some(d)) = (year(plain(3)), two(plain(2)), two(plain(1))) {
            if let Some(day) = NaiveDate::from_ymd_opt(y as i32, m, d) {
                return a_day(day);
            }
        }
        let folder = plain(1)?;
        if let Some(y) = year(plain(2)) {
            let words = folder.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>();
            let m = match words[..] {
                [m] => two(Some(m)).or_else(|| month_named(m)),
                [n, m] => month_named(m).filter(|m| two(Some(n)) == Some(*m)),
                _ => None,
            };
            if let Some(span) = m.and_then(|m| a_month(y, m)) {
                return Some(span);
            }
        }
        // The date of a backup is when it was made, not when its photos were. The same goes for
        // the folders above it.
        if pattern!(r"(?i)back.?up|\b(?:ex|im)port(?:s|ed)?\b|takeout|\bcop(?:y|ies|ied)\b|transfer|download|restore|archive|\bscan(?:s|ned)?\b|recover|\bsync").is_match(folder) {
            return None;
        }
        if let Some(span) = one_folder(folder) {
            return Some(span);
        }
    }
    None
}

fn one_folder(folder: &str) -> Option<Span> {
    // How iPhones name folders: 202107__ and 202107_a.
    if let Some(c) = pattern!(r"^(20\d\d)(\d\d)_[_a-z]$").captures(folder) {
        return a_month(int(&c, 1)?, int(&c, 2)?);
    }
    let text = folder.replace('_', " ");
    let day = pattern!(r"(?:^|[^0-9A-Za-z])((?:19|20)\d\d)[-. ]?(\d\d)[-. ]?(\d\d)(?:[^0-9A-Za-z]|$)");
    if let Some(day) = day.captures(&text).and_then(|c| ymd(&c)) {
        return a_day(day);
    }
    let years: Vec<u32> = pattern!(r"\b(?:19[5-9]\d|20\d\d)\b").find_iter(&text).filter_map(|m| m.as_str().parse().ok()).collect();
    let year = *years.first()?;
    if years.iter().any(|y| *y != year) {
        return None; // "2018 to 2020"
    }
    // "San Diego, July 4, 2019", as Photos exports it, and "4 July 2019"
    for (re, month, day) in [
        (pattern!(r"(?i)\b([a-z]{3,9})\.? (\d{1,2}),? (?:19|20)\d\d\b"), 1, 2),
        (pattern!(r"(?i)\b(\d{1,2})\.? ([a-z]{3,9})\.?,? (?:19|20)\d\d\b"), 2, 1),
    ] {
        if let Some(c) = re.captures(&text) {
            if let Some(m) = month_named(&c[month]) {
                if let Some(day) = NaiveDate::from_ymd_opt(year as i32, m, int(&c, day)?) {
                    return a_day(day);
                }
            }
        }
    }
    let month = pattern!(r"\b(?:19|20)\d\d[-. ](0[1-9]|1[0-2])\b").captures(&text).and_then(|c| int(&c, 1));
    // The month has to stand right beside the year: "May 2019", not "May and Tom 2019".
    let named = || {
        let c = pattern!(r"(?i)\b([a-z]{3,9})\.?,?[- ](?:19|20)\d\d\b|\b(?:19|20)\d\d[- ]([a-z]{3,9})\b").captures(&text)?;
        month_named(c.get(1).or(c.get(2))?.as_str())
    };
    match month.or_else(named) {
        Some(m) => a_month(year, m),
        None => a_year(year),
    }
}

/// Give every photo without a date of its own the best guess there is, from all its exact copies,
/// also ones Lumen deleted. Run it when it is known which files are copies.
pub fn settle(db: &Db) -> Result<()> {
    let today = Local::now().date_naive();
    db.tx(|c| {
        let mut top: HashMap<i64, String> = HashMap::new();
        let mut stmt = c.prepare("SELECT id, rel FROM sources")?;
        for r in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (id, rel) = r?;
            top.insert(id, rel);
        }
        let under = |source: i64| top.get(&source).map_or("", String::as_str);

        struct Undated {
            id: i64,
            full: Option<String>,
            own: Evidence,
            taken: Option<String>,
            dated: String,
        }
        let mut stmt = c.prepare("SELECT id, full, source, rel, mtime, taken, dated FROM files WHERE state='ok' AND dated IS NOT NULL")?;
        let files: Vec<Undated> = stmt
            .query_map([], |r| {
                let own = Evidence::of(under(r.get(2)?), &r.get::<_, String>(3)?, r.get(4)?);
                Ok(Undated { id: r.get(0)?, full: r.get(1)?, own, taken: r.get(5)?, dated: r.get(6)? })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut copies: HashMap<&str, Vec<Evidence>> = HashMap::new();
        for f in &files {
            if let Some(full) = &f.full {
                copies.entry(full).or_default().push(f.own.clone());
            }
        }
        let mut stmt = c.prepare("SELECT full, source, rel, mtime FROM trash WHERE status IN ('moved','emptied') AND full IS NOT NULL AND mtime IS NOT NULL")?;
        let mut gone = stmt.query([])?;
        while let Some(r) = gone.next()? {
            if let Some(all) = copies.get_mut(r.get_ref(0)?.as_str().unwrap_or("")) {
                all.push(Evidence::of(under(r.get(1)?), &r.get::<_, String>(2)?, r.get(3)?));
            }
        }
        let mut set = c.prepare("UPDATE files SET taken=?1, dated=?2 WHERE id=?3")?;
        let mut find = c.prepare("UPDATE smart_fts SET taken=?1 WHERE rowid=?2")?;
        for f in &files {
            let all = f.full.as_deref().and_then(|full| copies.get(full));
            let (taken, dated) = guess(all.map_or(std::slice::from_ref(&f.own), |v| v), today);
            if f.taken.as_ref() != Some(&taken) || f.dated != dated {
                set.execute(params![taken, dated, f.id])?;
                find.execute(params![taken, f.id])?;
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    /// Local time as a file's date.
    fn at(s: &str) -> i64 {
        let t = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        t.and_local_timezone(Local).earliest().unwrap().timestamp() * 1_000_000_000
    }

    fn of(copies: &[(&str, &str)]) -> (String, &'static str) {
        let all: Vec<_> = copies.iter().map(|(path, changed)| Evidence::of("", path, at(changed))).collect();
        guess(&all, day("2026-06-01"))
    }

    #[test]
    fn names_from_phones_and_apps_are_understood() {
        for (stem, want) in [
            ("IMG_20190704_153012", "2019-07-04 15:30:12"),
            ("IMG20190704153012", "2019-07-04 15:30:12"),
            ("20190704_153012_HDR", "2019-07-04 15:30:12"),
            ("Screenshot_20190704-153012_Chrome", "2019-07-04 15:30:12"),
            ("Screenshot 2019-07-04 at 3.30.12\u{202f}PM", "2019-07-04 15:30:12"),
            ("Screen Shot 2019-07-04 at 12.05.09 AM", "2019-07-04 00:05:09"),
            ("Screen Shot 2019-07-04 at 15.30.12 (2)", "2019-07-04 15:30:12"),
            ("2019-07-04 15.30.12-1", "2019-07-04 15:30:12"),
            ("WhatsApp Image 2019-07-04 at 15.30.12", "2019-07-04 15:30:12"),
            ("signal-2019-07-04-153012", "2019-07-04 15:30:12"),
            ("photo_2019-07-04_15-30-12", "2019-07-04 15:30:12"),
            ("2019-07-04T15:30:12", "2019-07-04 15:30:12"),
            ("IMG-20190704-WA0012", "2019-07-04"),
            ("2019-07-04", "2019-07-04"),
            ("IMG_20190704_1234", "2019-07-04"),
            ("2019-07-04 99.30.12", "2019-07-04"),
        ] {
            let (d, t) = from_name(stem).unwrap_or_else(|| panic!("{stem}"));
            assert_eq!(t.map_or(d.to_string(), |t| d.and_time(t).to_string()), want, "{stem}");
        }
    }

    #[test]
    fn numbers_that_are_not_dates_are_left_alone() {
        for stem in [
            "IMG_1234", "DSC_20191350", "IMG_2019", "100_2019", "received_10156201907041234", "20190230_101010", "99120190704",
            "a20190704f", "1562254212", "5f2019-07-041", "04-07-2019", "scan 1920x1080", "",
        ] {
            assert_eq!(from_name(stem), None, "{stem}");
        }
    }

    #[test]
    fn times_counted_from_1970_are_local() {
        for stem in ["RPReplay_Final1562254212", "FB_IMG_1562254212345", "1562254212345"] {
            let (d, t) = from_name(stem).unwrap();
            assert_eq!(iso(d.and_time(t.unwrap())), local_iso(1_562_254_212).unwrap(), "{stem}");
        }
        let (d, t) = from_name("PXL_20210704_153012345.MP").unwrap();
        let utc = day("2021-07-04").and_hms_opt(15, 30, 12).unwrap().and_utc().timestamp();
        assert_eq!(iso(d.and_time(t.unwrap())), local_iso(utc).unwrap());
    }

    #[test]
    fn folders_name_a_day_a_month_or_a_year() {
        for (path, from, kind) in [
            ("2019", "2019-01-01", "folder-year"),
            ("Photos/2019/San Diego", "2019-01-01", "folder-year"),
            ("Japan 2024", "2024-01-01", "folder-year"),
            ("Photos from 2019", "2019-01-01", "folder-year"),
            ("Maria 2019", "2019-01-01", "folder-year"),
            ("2019/07", "2019-07-01", "folder-month"),
            ("2019/07-July/Beach", "2019-07-01", "folder-month"),
            ("2019/July", "2019-07-01", "folder-month"),
            ("2019-07 Italy", "2019-07-01", "folder-month"),
            ("Italy July 2019", "2019-07-01", "folder-month"),
            ("DCIM/201907__", "2019-07-01", "folder-month"),
            ("2019/07/04", "2019-07-04", "folder-day"),
            ("2019_07_04 Party", "2019-07-04", "folder-day"),
            ("20190704", "2019-07-04", "folder-day"),
            ("San Diego, July 4, 2019", "2019-07-04", "folder-day"),
            ("4 July 2019", "2019-07-04", "folder-day"),
            ("iPhone Backup 2022/2019/07", "2019-07-01", "folder-month"),
        ] {
            let got = from_folders(&path.split('/').collect::<Vec<_>>()).unwrap_or_else(|| panic!("{path}"));
            assert_eq!((got.from, got.kind), (day(from), kind), "{path}");
        }
        for path in ["DCIM/100APPLE", "iPhone Backup 2022/DCIM", "2022/Backup/DCIM", "Takeout 2023", "2018-2020", "2018 to 2020", "Scans 2019", "", "07"] {
            assert_eq!(from_folders(&path.split('/').collect::<Vec<_>>()), None, "{path}");
        }
    }

    #[test]
    fn a_copied_file_is_not_dated_by_the_day_it_was_copied() {
        let copied = "2025-11-20 18:00";
        assert_eq!(of(&[("x/IMG_20190704_153012.jpg", copied)]), ("2019-07-04T15:30:12".into(), "name"));
        assert_eq!(of(&[("x/IMG-20190704-WA0001.jpg", copied)]), ("2019-07-04T12:00:00".into(), "name-day"));
        assert_eq!(of(&[("2019/07/a.png", copied)]), ("2019-07-01T00:00:00".into(), "folder-month"));
        assert_eq!(of(&[("2019/a.png", copied)]), ("2019-01-01T00:00:00".into(), "folder-year"));
        assert_eq!(of(&[("x/a.png", copied)]), ("2025-11-20T18:00:00".into(), "file"));
    }

    #[test]
    fn the_file_s_own_date_is_used_when_nothing_speaks_against_it() {
        assert_eq!(of(&[("x/IMG-20190704-WA0001.jpg", "2019-07-04 09:15")]), ("2019-07-04T09:15:00".into(), "name"));
        assert_eq!(of(&[("2019/a.png", "2019-03-02 09:15")]), ("2019-03-02T09:15:00".into(), "file"));
        // Filed under 2022, but it existed before that.
        assert_eq!(of(&[("2022/a.png", "2019-03-02 09:15")]), ("2019-03-02T09:15:00".into(), "file"));
        // A drive without a clock.
        assert_eq!(of(&[("2022/a.png", "1980-01-01 00:00")]).1, "folder-year");
    }

    #[test]
    fn copies_help_each_other() {
        let (now, then) = ("2025-11-20 18:00", "2019-07-04 09:15");
        assert_eq!(of(&[("x/a.png", now), ("y/a.png", then)]), ("2019-07-04T09:15:00".into(), "file"));
        assert_eq!(of(&[("x/a.png", now), ("2018/a.png", now)]), ("2018-01-01T00:00:00".into(), "folder-year"));
        assert_eq!(of(&[("2019/a.png", now), ("y/a.png", then)]), ("2019-07-04T09:15:00".into(), "file"));
        assert_eq!(of(&[("x/a.png", then), ("y/IMG_20190301_101112.png", now)]), ("2019-03-01T10:11:12".into(), "name"));
    }
}
