//! Search by meaning, with made-up numbers in place of the model.
//!
//! The real model is checked too when `LUMEN_MODEL` names a folder that holds it.

use lumen_core::clip::{Pictures, Words};
use lumen_core::{decode, library, Engine};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Fx {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    drive: PathBuf,
}

impl Fx {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let (home, drive) = (tmp.path().join("home"), tmp.path().join("A"));
        std::fs::create_dir_all(&drive).unwrap();
        Self { home, drive, _tmp: tmp }
    }

    /// A model in place and turned on, so nothing is downloaded.
    fn with_model(from: &Path) -> Self {
        let fx = Self::new();
        std::fs::create_dir_all(fx.home.join("model")).unwrap();
        for f in ["model.safetensors", "merges.txt"] {
            std::os::unix::fs::symlink(from.join(f), fx.home.join("model").join(f)).unwrap();
        }
        fx.open().db.set_setting("meaning", "1").unwrap();
        fx
    }

    fn open(&self) -> Engine {
        Engine::open(&self.home).unwrap()
    }
}

fn ids(v: &Value) -> Vec<i64> {
    v["ids"].as_array().unwrap().iter().map(|i| i.as_i64().unwrap()).collect()
}

fn names(e: &Engine, v: &Value) -> Vec<String> {
    let name = |id: i64| e.db.with(|c| Ok(c.query_row("SELECT name FROM files WHERE id=?1", [id], |r| r.get::<_, String>(0))?)).unwrap();
    ids(v).into_iter().map(|id| name(id).trim_end_matches(".jpg").to_string()).collect()
}

#[test]
fn off_means_no_model_no_download_and_no_results() {
    let fx = Fx::new();
    std::fs::write(fx.drive.join("x.jpg"), "photo").unwrap();
    let e = fx.open();
    let id = e.add_drive(&fx.drive, None).unwrap()["id"].as_i64().unwrap();
    e.scan_blocking(id).unwrap();
    let st = e.pulse().unwrap()["meaning"].clone();
    assert_eq!((&st["on"], &st["ready"], &st["working"]), (&json!(false), &json!(false), &json!(false)));
    assert!(!fx.home.join("model").exists());
    assert!(ids(&e.looks_like("library", &json!({"q": "dog"})).unwrap()).is_empty());
}

#[test]
fn a_chosen_grid_keeps_its_order() {
    let fx = Fx::new();
    for i in 0..12 {
        std::fs::write(fx.drive.join(format!("{i}.jpg")), format!("photo {i}")).unwrap();
    }
    let e = fx.open();
    let id = e.add_drive(&fx.drive, None).unwrap()["id"].as_i64().unwrap();
    e.scan_blocking(id).unwrap();
    let want = [11, 1, 12, 2, 10];
    assert_eq!(ids(&library::grid_of(&e.db, &want).unwrap()), want);
    assert!(ids(&library::grid_of(&e.db, &[]).unwrap()).is_empty());
}

/// Needs the model and sample photos: LUMEN_MODEL=<model folder> LUMEN_PICS=<folder of jpg>,
/// and LUMEN_SEARCH=<searches split by |>, where the first one finds something.
#[test]
fn the_real_model_finds_what_is_described() {
    let (Ok(model), Ok(pics)) = (std::env::var("LUMEN_MODEL"), std::env::var("LUMEN_PICS")) else {
        eprintln!("skipped: no model");
        return;
    };
    let fx = Fx::with_model(Path::new(&model));
    for f in std::fs::read_dir(&pics).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "jpg")) {
        std::fs::copy(&f, fx.drive.join(f.file_name().unwrap())).unwrap();
    }
    // The same photo again, somewhere else.
    let one = std::fs::read_dir(&fx.drive).unwrap().next().unwrap().unwrap().path();
    std::fs::create_dir(fx.drive.join("again")).unwrap();
    std::fs::copy(&one, fx.drive.join("again").join(one.file_name().unwrap())).unwrap();

    let e = fx.open();
    let id = e.add_drive(&fx.drive, None).unwrap()["id"].as_i64().unwrap();
    let t = std::time::Instant::now();
    e.scan_blocking(id).unwrap();
    println!("scan and index {:?}", t.elapsed());
    let count = |sql: &str| -> i64 { e.db.with(|c| Ok(c.query_row(sql, [], |r| r.get(0))?)).unwrap() };
    assert_eq!(count("SELECT COUNT(*) FROM meaning"), count("SELECT COUNT(DISTINCT quick) FROM files"));
    let searches = std::env::var("LUMEN_SEARCH").unwrap_or_else(|_| "a person".into());
    for q in searches.split('|') {
        let t = std::time::Instant::now();
        let got = e.looks_like("library", &json!({"q": q})).unwrap();
        println!("{q:40} {:6.1?} {:?}", t.elapsed(), names(&e, &got));
    }
    // What the normal search finds isn't shown twice, and limits in the words count.
    let all = ids(&library::grid(&e.db, "library", &json!({}), "new").unwrap());
    let found = ids(&e.looks_like("library", &json!({"q": searches.split('|').next().unwrap()})).unwrap());
    assert!(!found.is_empty() && found.iter().all(|i| all.contains(i)));
    let first = searches.split('|').next().unwrap();
    assert!(ids(&e.looks_like("library", &json!({"q": format!("{first} 1950")})).unwrap()).is_empty());
    assert!(ids(&e.looks_like("library", &json!({"q": format!("{first} favorites")})).unwrap()).is_empty());
    e.db.with(|c| Ok(c.execute("UPDATE files SET name=?1||name WHERE id=?2", (format!("{first} "), found[0]))?)).unwrap();
    assert!(!ids(&e.looks_like("library", &json!({"q": first})).unwrap()).contains(&found[0]));

    e.use_meaning(false).unwrap();
    assert!(!fx.home.join("model").exists() && Path::new(&model).join("model.safetensors").exists());
    assert!(ids(&e.looks_like("library", &json!({"q": first})).unwrap()).is_empty());

    speed(Path::new(&model), &fx.drive);
}

fn speed(model: &Path, pics: &Path) {
    let p = Pictures::load(&model.join("model.safetensors")).unwrap();
    let files: Vec<PathBuf> = std::fs::read_dir(pics).unwrap().map(|f| f.unwrap().path()).filter(|p| p.is_file()).collect();
    let images: Vec<_> = (0..16).map(|i| decode::decode_rgb(&files[i % files.len()], 480).unwrap()).collect();
    p.read(&images[..1]);
    let t = std::time::Instant::now();
    images.chunks(8).for_each(|c| drop(p.read(c)));
    println!("{:?} a picture", t.elapsed() / 16);
    let mut w = Words::load(&model.join("model.safetensors"), &model.join("merges.txt")).unwrap();
    let t = std::time::Instant::now();
    for _ in 0..10 {
        w.read("a dog on the beach").unwrap();
    }
    println!("{:?} a phrase", t.elapsed() / 10);
}

mod taste {
    use super::*;
    use lumen_core::taste;

    /// 260 photos of two kinds. The even ones look alike, and so do the odd ones.
    fn library() -> (Fx, Engine, Vec<i64>) {
        let fx = Fx::new();
        for i in 0..260 {
            std::fs::write(fx.drive.join(format!("{i:03}.jpg")), format!("photo {i}")).unwrap();
        }
        let e = fx.open();
        let id = e.add_drive(&fx.drive, None).unwrap()["id"].as_i64().unwrap();
        e.scan_blocking(id).unwrap();
        let ids = e
            .db
            .tx(|c| {
                c.execute("UPDATE files SET similar=NULL, shot=0", [])?;
                let mut stmt = c.prepare("SELECT id, quick FROM files ORDER BY rel")?;
                let rows: Vec<(i64, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
                for (i, (_, quick)) in rows.iter().enumerate() {
                    let v: Vec<u8> = (0..512).map(|d| if d % 2 == i % 2 { 100 + (i * 7 + d) as u8 % 20 } else { 3 }).collect();
                    c.execute("INSERT INTO meaning VALUES(?1,?2)", (quick, v))?;
                }
                Ok(rows.into_iter().map(|r| r.0).collect::<Vec<_>>())
            })
            .unwrap();
        (fx, e, ids)
    }

    fn mark(e: &Engine, ids: impl Iterator<Item = i64>, what: &str) {
        library::decide(&e.db, &ids.collect::<Vec<_>>(), Some(what), false).unwrap();
    }

    fn pile(e: &Engine) -> Vec<i64> {
        taste::learn(&e.db).unwrap();
        let mut out = ids(&library::grid(&e.db, "ideas", &json!({}), "old").unwrap());
        out.sort();
        out
    }

    #[test]
    fn photos_like_deleted_ones_are_suggested_and_say_why() {
        let (_fx, e, all) = library();
        mark(&e, all[..160].iter().step_by(2).copied(), "delete");
        mark(&e, all[..160].iter().skip(1).step_by(2).copied(), "keep");
        assert!(pile(&e).is_empty(), "too few choices");
        mark(&e, all[160..240].iter().step_by(2).copied(), "delete");
        mark(&e, all[160..240].iter().skip(1).step_by(2).copied(), "keep");
        let mut want: Vec<i64> = all[240..].iter().step_by(2).copied().collect();
        want.sort();
        assert_eq!(pile(&e), want);
        assert_eq!(e.state().unwrap()["piles"]["ideas"]["count"], 10);
        let why = |id: i64| lumen_core::browse::item(&e.db, id).unwrap()["why"].clone();
        assert_eq!((why(want[0]), why(all[241])), (json!("You deleted 10 of the 10 photos most like this"), Value::Null));

        // People, favorites and albums stay out, whatever was deleted before.
        let set = |id: i64, what: &str| e.db.with(|c| Ok(c.execute(&format!("UPDATE files SET {what} WHERE id={id}"), [])?)).unwrap();
        set(want[0], "fav=1");
        set(want[1], "albums='Trip'");
        set(want[2], "labels='beach, child'");
        assert_eq!(pile(&e), want[3..]);

        // What was learned stays after the photos are gone, and a change of mind counts.
        e.db.with(|c| Ok(c.execute("DELETE FROM files WHERE decision='delete'", [])?)).unwrap();
        assert_eq!(pile(&e), want[3..]);
        let count = |sql: &str| -> i64 { e.db.with(|c| Ok(c.query_row(sql, [], |r| r.get(0))?)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM choices"), 240);
        library::undo(&e.db).unwrap();
        assert!(pile(&e).contains(&want[3]));
        assert_eq!(count("SELECT COUNT(*) FROM choices"), 200);
    }

    #[test]
    fn choices_without_a_pattern_suggest_nothing() {
        let (_fx, e, all) = library();
        // Two in three of both kinds.
        mark(&e, (0..240).filter(|i| i % 3 != 0).map(|i| all[i]), "delete");
        mark(&e, (0..240).filter(|i| i % 3 == 0).map(|i| all[i]), "keep");
        assert!(pile(&e).is_empty());
    }

    #[test]
    fn extra_copies_and_similar_shots_teach_nothing() {
        let (_fx, e, all) = library();
        e.db.with(|c| Ok(c.execute("UPDATE files SET copies=2 WHERE id<=?1", [all[99]])? + c.execute("UPDATE files SET similar=1 WHERE id>?1", [all[99]])?)).unwrap();
        mark(&e, all[..240].iter().step_by(2).copied(), "delete");
        taste::remember(&e.db).unwrap();
        let n: i64 = e.db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM choices", [], |r| r.get(0))?)).unwrap();
        assert_eq!(n, 0);
    }
}
