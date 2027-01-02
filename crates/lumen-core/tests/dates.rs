//! Photos that don't say when they were taken, through the whole engine.

use lumen_core::engine::Engine;
use lumen_core::library::{self, file_from_row, FileRow};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Days since 1970 as a file's date, at noon in Greenwich.
fn put(path: &Path, data: &[u8], day: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
    let when = SystemTime::UNIX_EPOCH + Duration::from_secs(day * 86_400 + 43_200);
    fs::File::options().write(true).open(path).unwrap().set_modified(when).unwrap();
}

const JUL_4_2019: u64 = 18_081;
const NOV_20_2025: u64 = 20_412;

struct Fx {
    a: PathBuf,
    b: PathBuf,
    engine: Engine,
    _tmp: tempfile::TempDir,
}

impl Fx {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("A"), tmp.path().join("B"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let engine = Engine::open(tmp.path().join("home")).unwrap();
        Self { a, b, engine, _tmp: tmp }
    }

    fn add(&self, path: &Path) -> i64 {
        let id = self.engine.add_drive(path, None).unwrap()["id"].as_i64().unwrap();
        self.engine.scan_blocking(id).unwrap();
        id
    }

    fn row(&self, source: i64, rel: &str) -> FileRow {
        let sql = "SELECT * FROM files WHERE source=?1 AND rel=?2";
        self.engine.db.with(|c| Ok(c.query_row(sql, rusqlite::params![source, rel], file_from_row)?)).unwrap()
    }

    fn found(&self, filter: serde_json::Value) -> usize {
        library::grid(&self.engine.db, "library", &filter, "new").unwrap()["ids"].as_array().unwrap().len()
    }
}

fn says(r: &FileRow) -> (&str, Option<&str>) {
    (&r.taken.as_deref().unwrap()[..10], r.dated.as_deref())
}

/// The higher drive has a copy made in 2025, the lower one the file as it was in 2019.
fn two_copies() -> (Fx, i64, i64) {
    let fx = Fx::new();
    put(&fx.a.join("new/x.jpg"), &[b's'; 200], NOV_20_2025);
    put(&fx.b.join("old/x.jpg"), &[b's'; 200], JUL_4_2019);
    let (a, b) = (fx.add(&fx.a), fx.add(&fx.b));
    (fx, a, b)
}

#[test]
fn the_copy_with_the_better_date_is_kept_and_shared() {
    let (fx, a, b) = two_copies();
    let (new, old) = (fx.row(a, "new/x.jpg"), fx.row(b, "old/x.jpg"));
    assert_eq!((says(&new), says(&old)), (("2019-07-04", Some("file")), ("2019-07-04", Some("file"))));
    assert_eq!((new.is_extra, old.is_extra, new.keeper), (1, 0, Some(old.id)), "the higher drive lost the date");
    // A choice made by hand still counts for more.
    library::set_keeper(&fx.engine.db, new.id).unwrap();
    assert_eq!(fx.row(b, "old/x.jpg").is_extra, 1);
}

#[test]
fn a_date_outlives_the_copy_it_came_from() {
    let (fx, a, b) = two_copies();
    library::set_keeper(&fx.engine.db, fx.row(a, "new/x.jpg").id).unwrap();
    library::decide(&fx.engine.db, &[fx.row(b, "old/x.jpg").id], Some("delete"), false).unwrap();
    assert_eq!(fx.engine.delete_staged(1, None).unwrap()["deleted"], 1);
    assert!(!fx.b.join("old/x.jpg").exists());
    for id in [a, b] {
        fx.engine.scan_blocking(id).unwrap();
    }
    assert_eq!(says(&fx.row(a, "new/x.jpg")), ("2019-07-04", Some("file")));
}

#[test]
fn copies_with_equally_good_dates_follow_the_order_of_the_drives() {
    let fx = Fx::new();
    put(&fx.a.join("x/IMG_20190704_153012.jpg"), &[b's'; 200], NOV_20_2025);
    put(&fx.b.join("x/IMG_20190704_153012.jpg"), &[b's'; 200], JUL_4_2019);
    let (a, b) = (fx.add(&fx.a), fx.add(&fx.b));
    assert_eq!((fx.row(a, "x/IMG_20190704_153012.jpg").is_extra, fx.row(b, "x/IMG_20190704_153012.jpg").is_extra), (0, 1));
}

#[test]
fn a_photo_known_only_by_its_year_is_not_from_january() {
    let fx = Fx::new();
    put(&fx.a.join("2019/a.jpg"), b"one", NOV_20_2025);
    put(&fx.a.join("2018/07/b.jpg"), b"two", NOV_20_2025);
    let a = fx.add(&fx.a);
    assert_eq!(says(&fx.row(a, "2019/a.jpg")), ("2019-01-01", Some("folder-year")));
    assert_eq!(says(&fx.row(a, "2018/07/b.jpg")), ("2018-07-01", Some("folder-month")));
    let grid = library::grid(&fx.engine.db, "library", &json!({}), "new").unwrap();
    assert_eq!((&grid["days"][0][0], &grid["days"][1][0]), (&json!("2019"), &json!("2018-07")));
    for (filter, n) in [
        (json!({"from": "2019-01-01", "to": "2019-01-31"}), 0),
        (json!({"from": "2019-01-01", "to": "2019-12-31"}), 1),
        (json!({"from": "2018-07-01", "to": "2018-07-31"}), 1),
        (json!({"from": "2018-07-01", "to": "2018-07-01"}), 0),
        (json!({"q": "january 2019"}), 0),
        (json!({"q": "2019"}), 1),
        (json!({"q": "july 2018"}), 1),
        (json!({"day": "2026-01-01"}), 0),
    ] {
        assert_eq!(fx.found(filter.clone()), n, "{filter}");
    }
}

#[test]
fn a_date_in_the_photo_is_never_replaced_or_marked() {
    let fx = Fx::new();
    let xmp = b"\xff\xd8 <x exif:DateTimeOriginal=\"2017-03-02T10:11:12+02:00\"/>";
    put(&fx.a.join("2019/IMG_20190704_153012.jpg"), xmp, NOV_20_2025);
    let a = fx.add(&fx.a);
    let r = fx.row(a, "2019/IMG_20190704_153012.jpg");
    assert_eq!((r.taken.as_deref(), r.dated), (Some("2017-03-02T10:11:12"), None));
}

#[test]
fn an_older_index_learns_which_dates_are_guesses() {
    let fx = Fx::new();
    put(&fx.a.join("2019/a.jpg"), b"one", NOV_20_2025);
    let a = fx.add(&fx.a);
    let id = fx.row(a, "2019/a.jpg").id;
    library::decide(&fx.engine.db, &[id], Some("keep"), false).unwrap();
    fx.engine.db.with(|c| Ok(c.execute("UPDATE files SET meta=3, dated=NULL, taken='2025-11-20T12:00:00'", [])?)).unwrap();
    fx.engine.scan_blocking(a).unwrap();
    let r = fx.row(a, "2019/a.jpg");
    assert_eq!((says(&r), r.decision.as_deref()), (("2019-01-01", Some("folder-year")), Some("keep")));
}
