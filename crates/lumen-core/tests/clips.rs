//! Removing the clip of a live photo while the photo stays.

use lumen_core::engine::Engine;
use lumen_core::library::{self, file_from_row, FileRow};
use lumen_core::mover;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn put(path: &Path, data: &[u8], secs: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
    fs::File::options().write(true).open(path).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)).unwrap();
}

const T: u64 = 1_600_000_000;

struct Fx {
    _tmp: tempfile::TempDir,
    a: PathBuf,
    b: PathBuf,
    engine: Engine,
}

impl Fx {
    /// A live photo on each of `drives` drives, its clip `later` seconds after it.
    fn new(drives: usize, later: u64) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("A"), tmp.path().join("B"));
        let fx = Self { engine: Engine::open(tmp.path().join("home")).unwrap(), _tmp: tmp, a, b };
        for dir in [&fx.a, &fx.b].into_iter().take(drives) {
            put(&dir.join("IMG_1.JPG"), &[b'p'; 300], T);
            put(&dir.join("IMG_1.MOV"), &[b'v'; 400], T + later);
            let id = fx.engine.add_drive(dir, None).unwrap()["id"].as_i64().unwrap();
            fx.engine.scan_blocking(id).unwrap();
            // As long as the clip of a real one, and with the date a camera writes.
            fx.sql(|c| c.execute("UPDATE files SET duration=2 WHERE kind='video'", []).unwrap());
            fx.sql(|c| c.execute("UPDATE files SET dated=NULL", []).unwrap());
            library::bundle(&fx.engine.db, id, "").unwrap();
        }
        library::regroup(&fx.engine.db).unwrap();
        fx
    }

    fn sql<T>(&self, f: impl FnOnce(&rusqlite::Connection) -> T) -> T {
        self.engine.db.with(|c| Ok(f(c))).unwrap()
    }

    fn row(&self, drive: i64, name: &str) -> FileRow {
        self.sql(|c| c.query_row("SELECT * FROM files WHERE source=?1 AND name=?2", rusqlite::params![drive, name], file_from_row).unwrap())
    }

    fn mark(&self, id: i64) -> i64 {
        library::decide(&self.engine.db, &[id], Some("delete"), false).unwrap()
    }

    fn pile(&self, pile: &str) -> Vec<i64> {
        let g = library::grid(&self.engine.db, pile, &json!({}), "big").unwrap();
        g["ids"].as_array().unwrap().iter().map(|i| i.as_i64().unwrap()).collect()
    }

    /// Copies, last ones, and how many of those are clips.
    fn totals(&self) -> (i64, i64, i64) {
        let s = mover::staging(&self.engine.db).unwrap();
        let n = |v: &Value| v.as_i64().unwrap();
        (n(&s["copies"]["count"]), n(&s["last"]["count"]), n(&s["last"]["clips"]))
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).filter(|n| !n.starts_with("To Delete")).collect();
    v.sort();
    v
}

#[test]
fn only_the_clip_goes_and_the_photo_keeps_its_choice() {
    let fx = Fx::new(1, 2);
    let (photo, clip) = (fx.row(1, "IMG_1.JPG"), fx.row(1, "IMG_1.MOV"));
    library::decide(&fx.engine.db, &[photo.id], Some("keep"), false).unwrap();
    assert_eq!(fx.pile("live"), [clip.id], "a photo that is kept can still lose its clip");
    assert_eq!(library::counts(&fx.engine.db).unwrap()["live"], json!({"count": 1, "bytes": 400}));
    assert_eq!(fx.mark(clip.id), 1);
    assert!(fx.pile("live").is_empty());
    assert_eq!(fx.pile("staged"), [clip.id]);
    assert_eq!(library::counts(&fx.engine.db).unwrap()["marked"], json!({"count": 1, "bytes": 400}));
    assert_eq!(fx.totals(), (0, 1, 1));
    assert_eq!(names(&fx.a).len(), 2, "staging touches nothing");

    assert!(fx.engine.delete_staged(0, None).is_err(), "it exists nowhere else, so that has to be approved");
    assert_eq!(fx.engine.delete_staged(0, Some(1)).unwrap()["deleted"], 1);
    assert_eq!(names(&fx.a), ["IMG_1.JPG"]);
    let after = fx.row(1, "IMG_1.JPG");
    assert_eq!((after.live, after.item_size, after.decision.as_deref()), (0, 300, Some("keep")));
    fx.engine.scan_blocking(1).unwrap();
    assert_eq!(fx.row(1, "IMG_1.JPG").decision.as_deref(), Some("keep"), "also after the next scan");
}

#[test]
fn staging_a_clip_survives_a_scan_and_can_be_undone() {
    let fx = Fx::new(1, 0);
    let clip = fx.row(1, "IMG_1.MOV").id;
    fx.mark(clip);
    fx.engine.scan_blocking(1).unwrap();
    assert_eq!(fx.totals(), (0, 1, 1));
    library::undo(&fx.engine.db).unwrap();
    assert_eq!((fx.totals(), fx.pile("live")), ((0, 0, 0), vec![clip]));
    fx.mark(clip);
    library::decide(&fx.engine.db, &[clip], None, false).unwrap();
    assert_eq!(fx.pile("live"), [clip]);
    assert_eq!(library::decide(&fx.engine.db, &[clip], Some("later"), false).unwrap(), 0, "it would be in no list");
    library::decide(&fx.engine.db, &[clip], Some("keep"), false).unwrap();
    assert!(fx.pile("live").is_empty() && fx.totals() == (0, 0, 0), "a clip that is kept isn't offered again");
}

#[test]
fn every_copy_of_the_photo_loses_its_clip() {
    let fx = Fx::new(2, 0);
    assert_eq!(fx.pile("live").len(), 1, "shown once");
    assert_eq!(fx.mark(fx.row(1, "IMG_1.MOV").id), 2);
    assert_eq!(fx.totals(), (0, 2, 2), "neither is a copy that stays");
    assert_eq!(fx.engine.delete_staged(0, Some(2)).unwrap()["deleted"], 2);
    assert_eq!((names(&fx.a), names(&fx.b)), (vec!["IMG_1.JPG".to_string()], vec!["IMG_1.JPG".to_string()]));
    let extra = fx.row(2, "IMG_1.JPG");
    assert_eq!((extra.is_extra, extra.safe_extra), (1, 1), "the photos are still copies of each other");
}

#[test]
fn an_extra_copy_and_the_clip_of_the_kept_one_go_together() {
    let fx = Fx::new(2, 0);
    fx.mark(fx.row(2, "IMG_1.JPG").id);
    assert_eq!(fx.mark(fx.row(1, "IMG_1.MOV").id), 1, "the clip of a staged photo is part of it");
    assert_eq!(fx.totals(), (1, 1, 1));
    // Without the last copies, the clip stays and the extra copy can go.
    assert_eq!(fx.engine.delete_staged(1, None).unwrap()["deleted"], 1);
    assert_eq!((names(&fx.a).len(), names(&fx.b).len()), (2, 0));
    assert_eq!(fx.engine.delete_staged(0, Some(1)).unwrap()["deleted"], 1);
    assert_eq!(names(&fx.a), ["IMG_1.JPG"]);
}

#[test]
fn both_can_go_in_one_step() {
    let fx = Fx::new(2, 0);
    fx.mark(fx.row(2, "IMG_1.JPG").id);
    fx.mark(fx.row(1, "IMG_1.MOV").id);
    let r = fx.engine.delete_staged(1, Some(1)).unwrap();
    assert_eq!((r["deleted"].as_i64(), r["held_count"].as_i64()), (Some(2), Some(0)), "{r}");
    assert_eq!((names(&fx.a), names(&fx.b).len()), (vec!["IMG_1.JPG".to_string()], 0));
}

#[test]
fn the_clip_stays_when_its_photo_is_gone_or_changed() {
    for gone in [true, false] {
        let fx = Fx::new(1, 0);
        fx.mark(fx.row(1, "IMG_1.MOV").id);
        if gone {
            fs::remove_file(fx.a.join("IMG_1.JPG")).unwrap();
        } else {
            put(&fx.a.join("IMG_1.JPG"), b"cut short", T);
        }
        let r = fx.engine.delete_staged(0, Some(1)).unwrap();
        assert_eq!(r["deleted"], 0, "{r}");
        assert!(r["held"][0]["why"].as_str().unwrap().starts_with("Its photo has to stay"), "{r}");
        assert!(fx.a.join("IMG_1.MOV").exists());
    }
}

#[test]
fn a_video_from_another_moment_is_not_a_clip() {
    let fx = Fx::new(1, 3600);
    let video = fx.row(1, "IMG_1.MOV");
    assert!(video.parent.is_some());
    assert!(fx.pile("live").is_empty());
    assert_eq!(fx.mark(video.id), 0);
}

#[test]
fn a_guessed_date_is_not_enough() {
    let fx = Fx::new(1, 0);
    let clip = fx.row(1, "IMG_1.MOV").id;
    for name in ["IMG_1.JPG", "IMG_1.MOV"] {
        fx.sql(|c| c.execute("UPDATE files SET dated=CASE WHEN name=?1 THEN 'folder-day' END", [name]).unwrap());
        assert!(fx.pile("live").is_empty());
        assert_eq!(fx.mark(clip), 0);
    }
}

#[test]
fn clips_in_protected_folders_stay() {
    let fx = Fx::new(1, 0);
    let clip = fx.row(1, "IMG_1.MOV").id;
    fx.mark(clip);
    fx.engine.set_rule(1, "", Some("protect")).unwrap();
    assert_eq!((fx.totals(), fx.pile("live"), fx.mark(clip)), ((0, 0, 0), vec![], 0));
}

#[test]
fn a_clip_left_in_to_delete_can_be_put_back() {
    let fx = Fx::new(1, 0);
    let clip = fx.row(1, "IMG_1.MOV").id;
    fx.mark(clip);
    mover::move_marked(&fx.engine.db, 1, true, &Default::default()).unwrap();
    assert_eq!((names(&fx.a), fx.row(1, "IMG_1.JPG").live), (vec!["IMG_1.JPG".to_string()], 0));
    assert_eq!((fx.totals(), fx.pile("staged")), ((0, 1, 1), vec![clip]));
    fx.engine.scan_blocking(1).unwrap();
    assert_eq!(fx.engine.restore(None).unwrap()["restored"], 1);
    let photo = fx.row(1, "IMG_1.JPG");
    assert_eq!((names(&fx.a).len(), photo.live, photo.item_size), (2, 1, 700));
    assert_eq!(fx.pile("live"), [clip]);
}
