//! One test for each way the first version could lose, mix up or hide photos.

use lumen_core::engine::Engine;
use lumen_core::library::{self, file_from_row, FileRow};
use lumen_core::mover::{self, Work};
use lumen_core::{albums, browse, events, import, indexer, Db};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn put(path: &Path, data: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
    fs::File::options().write(true).open(path).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000)).unwrap();
}

fn files(root: &Path) -> Vec<String> {
    fn walk(p: &Path, root: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(p).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                walk(&e.path(), root, out);
            } else {
                out.push(e.path().strip_prefix(root).unwrap().to_string_lossy().into());
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

struct Fx {
    tmp: tempfile::TempDir,
    a: PathBuf,
    b: PathBuf,
    engine: Engine,
}

impl Fx {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("A"), tmp.path().join("B"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let engine = Engine::open(tmp.path().join("home")).unwrap();
        Self { tmp, a, b, engine }
    }

    fn add(&self, path: &Path) -> i64 {
        let id = self.engine.add_drive(path, None).unwrap()["id"].as_i64().unwrap();
        self.engine.scan_blocking(id).unwrap();
        id
    }

    /// Two drives with the same photo. Returns the drives and the extra copy.
    fn pair(&self) -> (i64, i64, FileRow) {
        put(&self.a.join("keep/x.jpg"), &[b's'; 200]);
        put(&self.b.join("dump/x.jpg"), &[b's'; 200]);
        let (a, b) = (self.add(&self.a), self.add(&self.b));
        (a, b, self.row(b, "dump/x.jpg"))
    }

    fn row(&self, source: i64, rel: &str) -> FileRow {
        self.find(source, rel).unwrap_or_else(|| panic!("{rel} isn't in the library"))
    }

    fn find(&self, source: i64, rel: &str) -> Option<FileRow> {
        self.sql(|c| c.query_row("SELECT * FROM files WHERE source=?1 AND rel=?2", rusqlite::params![source, rel], file_from_row).ok())
    }

    fn sql<T>(&self, f: impl FnOnce(&rusqlite::Connection) -> T) -> T {
        self.engine.db.with(|c| Ok(f(c))).unwrap()
    }

    fn mark(&self, ids: &[i64]) {
        library::decide(&self.engine.db, ids, Some("delete"), false).unwrap();
    }

    fn set(&self, id: i64, sql: &str) {
        self.sql(|c| c.execute(&format!("UPDATE files SET {sql} WHERE id={id}"), []).unwrap());
    }
}

// ---- deleting for good ----

#[test]
fn a_copy_is_not_deleted_when_the_kept_one_was_silently_damaged() {
    let fx = Fx::new();
    let (_, _, extra) = fx.pair();
    fx.mark(&[extra.id]);
    mover::move_marked(&fx.engine.db, 1, false, &Work::default()).unwrap();
    // Same size and same time, other content: only reading it in full can tell.
    put(&fx.a.join("keep/x.jpg"), &[b'r'; 200]);
    for last in [None, Some(0)] {
        let r = fx.engine.delete_staged(1, last).unwrap();
        assert_eq!((r["deleted"].as_i64(), r["held_count"].as_i64()), (Some(0), Some(1)), "{r}");
    }
    assert_eq!(files(&fx.b), ["To Delete (Photo Cleanup)/dump/x.jpg"]);
}

#[test]
fn a_replaced_file_in_to_delete_is_not_deleted() {
    let fx = Fx::new();
    let (_, _, extra) = fx.pair();
    fx.mark(&[extra.id]);
    mover::move_marked(&fx.engine.db, 1, false, &Work::default()).unwrap();
    fs::write(fx.b.join("To Delete (Photo Cleanup)/dump/x.jpg"), [b'z'; 200]).unwrap();
    assert_eq!(fx.engine.delete_staged(1, None).unwrap()["deleted"], 0);
    assert_eq!(files(&fx.b).len(), 1);
}

#[test]
fn last_copies_are_only_deleted_with_their_own_total() {
    let fx = Fx::new();
    put(&fx.a.join("one.jpg"), b"only one of these");
    let (_, _, extra) = fx.pair();
    let only = fx.sql(|c| c.query_row("SELECT id FROM files WHERE rel='one.jpg'", [], |r| r.get::<_, i64>(0)).unwrap());
    fx.mark(&[extra.id, only]);
    mover::move_marked(&fx.engine.db, 2, true, &Work::default()).unwrap();
    let t = mover::staging(&fx.engine.db).unwrap();
    assert_eq!((t["copies"]["count"].as_i64(), t["last"]["count"].as_i64()), (Some(1), Some(1)), "{t}");
    assert_eq!(t["last"]["ids"], json!([only]));
    assert!(fx.engine.delete_staged(2, None).is_err(), "a total that includes the last copy must be refused");
    assert!(fx.engine.delete_staged(1, Some(0)).is_err());
    assert_eq!(fx.engine.delete_staged(1, None).unwrap()["deleted"], 1);
    assert_eq!(files(&fx.a), ["To Delete (Photo Cleanup)/one.jpg", "keep/x.jpg"]);
    assert_eq!(fx.engine.delete_staged(0, Some(1)).unwrap()["deleted"], 1);
    assert_eq!(files(&fx.a), ["keep/x.jpg"]);
    let log = fx.engine.log(10).unwrap();
    assert_eq!(log[0]["detail"], "No other copy, approved");
}

#[test]
fn staging_is_deleted_in_one_step() {
    let fx = Fx::new();
    put(&fx.a.join("one.jpg"), b"only one of these");
    let (a, _, extra) = fx.pair();
    let only = fx.row(a, "one.jpg").id;
    fx.mark(&[extra.id, only]);
    assert_eq!(files(&fx.b), ["dump/x.jpg"], "staging changes nothing on the drive");
    let t = mover::staging(&fx.engine.db).unwrap();
    assert_eq!((t["copies"]["count"].as_i64(), t["last"]["ids"].clone()), (Some(1), json!([only])), "{t}");
    for (copies, last) in [(2, None), (1, Some(0)), (0, Some(2))] {
        assert!(fx.engine.delete_staged(copies, last).is_err(), "other totals than the real ones must be refused");
    }
    // Without the last copies, only the extra goes and the other stays staged.
    assert_eq!(fx.engine.delete_staged(1, None).unwrap()["deleted"], 1);
    assert_eq!((files(&fx.a), files(&fx.b)), (vec!["keep/x.jpg".into(), "one.jpg".into()], vec![]));
    assert_eq!(mover::staging(&fx.engine.db).unwrap()["last"]["count"], 1);
    assert_eq!(fx.engine.delete_staged(0, Some(1)).unwrap()["deleted"], 1);
    assert_eq!(files(&fx.a), ["keep/x.jpg"]);
}

#[test]
fn nothing_staged_is_deleted_when_the_kept_copy_changed_or_is_gone() {
    for gone in [false, true] {
        let fx = Fx::new();
        let (_, _, extra) = fx.pair();
        fx.mark(&[extra.id]);
        let kept = fx.a.join("keep/x.jpg");
        if gone { fs::remove_file(&kept).unwrap() } else { put(&kept, &[b'r'; 200]) }
        let r = fx.engine.delete_staged(1, None).unwrap();
        assert_eq!((r["deleted"].as_i64(), r["held_count"].as_i64()), (Some(0), Some(1)), "{r}");
        assert_eq!(files(&fx.b), ["dump/x.jpg"], "it stays where it was");
    }
}

#[test]
fn all_copies_staged_together_count_as_the_last_ones() {
    let fx = Fx::new();
    let (a, _, extra) = fx.pair();
    fx.mark(&[extra.id, fx.row(a, "keep/x.jpg").id]);
    assert_eq!(mover::staging(&fx.engine.db).unwrap()["last"]["count"], 2);
    assert!(fx.engine.delete_staged(2, None).is_err());
    assert!(fx.engine.delete_staged(0, None).is_err());
    assert_eq!((files(&fx.a).len(), files(&fx.b).len()), (1, 1));
    // One of them was left in To Delete by a deletion that was cut off.
    library::decide(&fx.engine.db, &[fx.row(a, "keep/x.jpg").id], None, false).unwrap();
    mover::move_marked(&fx.engine.db, 1, false, &Work::default()).unwrap();
    fx.mark(&[fx.row(a, "keep/x.jpg").id]);
    let t = mover::staging(&fx.engine.db).unwrap();
    assert_eq!((t["copies"]["count"].as_i64(), t["last"]["count"].as_i64()), (Some(1), Some(1)), "{t}");
    assert_eq!(fx.engine.delete_staged(1, None).unwrap()["deleted"], 1);
    assert_eq!((files(&fx.a).len(), files(&fx.b).len()), (1, 0), "the last one is still there");
}

#[test]
fn a_live_photo_is_deleted_with_its_video_or_not_at_all() {
    let fx = Fx::new();
    let (_, photo) = live_pair(&fx);
    fx.mark(&[photo.id]);
    let lock = |on: &str| assert!(std::process::Command::new("chflags").arg(on).arg(fx.b.join("d/IMG_1.MOV")).status().unwrap().success());
    lock("uchg");
    assert_eq!(fx.engine.delete_staged(1, None).unwrap()["deleted"], 0);
    assert_eq!(files(&fx.b), ["d/IMG_1.JPG", "d/IMG_1.MOV"]);
    lock("nouchg");
    assert_eq!(fx.engine.delete_staged(1, None).unwrap()["deleted"], 1);
    assert_eq!((files(&fx.a).len(), files(&fx.b).len()), (2, 0));
}

// ---- moving ----

fn live(dir: &Path) {
    put(&dir.join("IMG_1.JPG"), &[b'p'; 300]);
    put(&dir.join("IMG_1.MOV"), &[b'v'; 400]);
}

/// A photo and its video on two drives, with the video's length filled in as a real one has.
fn live_pair(fx: &Fx) -> (i64, FileRow) {
    live(&fx.a.join("d"));
    live(&fx.b.join("d"));
    let (a, b) = (fx.add(&fx.a), fx.add(&fx.b));
    fx.sql(|c| c.execute("UPDATE files SET duration=2 WHERE kind='video'", []).unwrap());
    for s in [a, b] {
        library::bundle(&fx.engine.db, s, "d").unwrap();
    }
    library::regroup(&fx.engine.db).unwrap();
    let photo = fx.row(b, "d/IMG_1.JPG");
    assert_eq!(photo.live, 1);
    (b, photo)
}

#[test]
fn when_part_of_an_item_cannot_move_the_rest_goes_back() {
    let fx = Fx::new();
    let (b, photo) = live_pair(&fx);
    fx.mark(&[photo.id]);
    // The video is locked, so it can't be renamed.
    let lock = |on: &str| assert!(std::process::Command::new("chflags").arg(on).arg(fx.b.join("d/IMG_1.MOV")).status().unwrap().success());
    lock("uchg");
    let r = mover::move_marked(&fx.engine.db, 1, false, &Work::default()).unwrap();
    lock("nouchg");
    assert_eq!(r["moved"], 0, "{r}");
    assert_eq!(files(&fx.b), ["d/IMG_1.JPG", "d/IMG_1.MOV"]);
    assert_eq!(fx.row(b, "d/IMG_1.JPG").state, "ok");
    assert_eq!(fx.sql(|c| c.query_row("SELECT COUNT(*) FROM trash WHERE status IN ('moved','moving')", [], |r| r.get::<_, i64>(0)).unwrap()), 0);
    let why = r["held"][0]["why"].as_str().unwrap();
    assert!(why.contains("locked"), "{why}");
}

#[test]
fn a_live_photo_moves_and_returns_with_its_video() {
    let fx = Fx::new();
    let (_, photo) = live_pair(&fx);
    fx.mark(&[photo.id]);
    mover::move_marked(&fx.engine.db, 1, false, &Work::default()).unwrap();
    assert_eq!(files(&fx.b).len(), 2);
    assert!(files(&fx.b).iter().all(|f| f.starts_with("To Delete")));
    let t = mover::staging(&fx.engine.db).unwrap();
    assert_eq!(t["copies"]["count"], 1, "a live photo counts once");
    assert_eq!(fx.engine.restore(Some(&[photo.id])).unwrap()["restored"], 1);
    assert_eq!(files(&fx.b), ["d/IMG_1.JPG", "d/IMG_1.MOV"]);
}

#[test]
fn files_cut_off_in_the_middle_of_a_move_are_found_again() {
    let fx = Fx::new();
    let (_, _, extra) = fx.pair();
    // As if the app had been killed right after the rename.
    let trash = "To Delete (Photo Cleanup)/dump/x.jpg";
    fx.sql(|c| {
        c.execute(
            "INSERT INTO trash(file,item,source,rel,trash_rel,size,full,reason,status,at) VALUES(?1,?1,?2,'dump/x.jpg',?3,200,?4,'copy','moving','')",
            rusqlite::params![extra.id, extra.source, trash, extra.full],
        )
        .unwrap()
    });
    fs::create_dir_all(fx.b.join("To Delete (Photo Cleanup)/dump")).unwrap();
    fs::rename(fx.b.join("dump/x.jpg"), fx.b.join(trash)).unwrap();
    mover::recover(&fx.engine.db).unwrap();
    assert_eq!(mover::staging(&fx.engine.db).unwrap()["copies"]["count"], 1);
    fx.engine.restore(None).unwrap();
    assert_eq!(files(&fx.b), ["dump/x.jpg"]);
}

#[test]
fn a_linked_to_delete_folder_is_refused() {
    let fx = Fx::new();
    let (_, _, extra) = fx.pair();
    let elsewhere = fx.tmp.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, fx.b.join("To Delete (Photo Cleanup)")).unwrap();
    fx.mark(&[extra.id]);
    assert_eq!(mover::move_marked(&fx.engine.db, 1, false, &Work::default()).unwrap()["moved"], 0);
    assert!(files(&elsewhere).is_empty() && fx.b.join("dump/x.jpg").exists());
}

#[test]
fn two_names_for_one_file_are_not_two_copies() {
    let fx = Fx::new();
    put(&fx.a.join("x.jpg"), &[b's'; 200]);
    fs::hard_link(fx.a.join("x.jpg"), fx.a.join("y.jpg")).unwrap();
    let a = fx.add(&fx.a);
    let extra = [fx.row(a, "x.jpg"), fx.row(a, "y.jpg")].into_iter().find(|r| r.is_extra == 1).unwrap();
    fx.mark(&[extra.id]);
    let r = mover::move_marked(&fx.engine.db, 1, false, &Work::default()).unwrap();
    assert_eq!((r["moved"].as_i64(), r["held_count"].as_i64()), (Some(0), Some(1)));
}

#[test]
fn nothing_else_runs_during_a_scan_or_a_move() {
    let fx = Fx::new();
    for i in 0..400 {
        put(&fx.a.join(format!("{i}.jpg")), format!("photo {i}").as_bytes());
    }
    let id = fx.engine.add_drive(&fx.a, None).unwrap()["id"].as_i64().unwrap();
    fx.engine.scan(id).unwrap();
    assert!(fx.engine.restore(None).unwrap_err().to_string().contains("still being read"));
    assert!(fx.engine.remove_drive(id).is_err());
    for _ in 0..400 {
        let p = fx.engine.pulse().unwrap();
        if p["scan"].is_null() && p["queue"] == json!([]) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(fx.engine.state().unwrap()["library"], 400);
    fx.engine.remove_drive(id).unwrap();
    assert_eq!(files(&fx.a).len(), 400, "forgetting a drive leaves its files alone");
}

// ---- scanning ----

#[test]
fn photos_in_a_folder_that_cannot_be_read_are_not_forgotten() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fx::new();
    put(&fx.a.join("locked/x.jpg"), b"still here");
    put(&fx.a.join("gone/y.jpg"), b"really gone");
    let a = fx.add(&fx.a);
    library::decide(&fx.engine.db, &[fx.row(a, "locked/x.jpg").id], Some("keep"), false).unwrap();
    fs::set_permissions(fx.a.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
    fs::remove_dir_all(fx.a.join("gone")).unwrap();
    fx.engine.scan_blocking(a).unwrap();
    fs::set_permissions(fx.a.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(fx.row(a, "locked/x.jpg").decision.as_deref(), Some("keep"));
    assert!(fx.find(a, "gone/y.jpg").is_none());
    assert_eq!(fx.engine.drive_list().unwrap()[0]["unreadable"], 1);
}

#[test]
fn a_changed_file_loses_its_old_choice() {
    let fx = Fx::new();
    put(&fx.a.join("x.jpg"), b"first");
    let a = fx.add(&fx.a);
    fx.mark(&[fx.row(a, "x.jpg").id]);
    put(&fx.a.join("x.jpg"), b"a different photo");
    fx.engine.scan_blocking(a).unwrap();
    assert_eq!(fx.row(a, "x.jpg").decision, None);
}

#[test]
fn what_could_not_be_analyzed_is_tried_again() {
    let fx = Fx::new();
    put(&fx.a.join("x.jpg"), b"not really a picture");
    let id = fx.engine.add_drive(&fx.a, None).unwrap()["id"].as_i64().unwrap();
    let ctl = lumen_core::scanner::ScanCtl { stop: false.into() };
    lumen_core::scanner::scan_source(&fx.engine.db, &fx.engine.thumbs, id, &ctl, |_| {}).unwrap();
    let run = || indexer::run(&fx.engine.db, &fx.engine.thumbs, &indexer::Ctl::default()).unwrap();
    fs::rename(fx.a.join("x.jpg"), fx.a.join("x.away")).unwrap();
    run();
    assert_eq!(indexer::pending(&fx.engine.db).unwrap(), 1, "a file that wasn't there isn't done");
    fs::rename(fx.a.join("x.away"), fx.a.join("x.jpg")).unwrap();
    run();
    assert_eq!(indexer::pending(&fx.engine.db).unwrap(), 0);
}

// ---- similar photos ----

/// Six photos that have nothing to do with each other on disk, then given fingerprints by hand.
fn lookalikes(fx: &Fx, prints: &[u64]) -> Vec<i64> {
    for i in 0..prints.len() {
        put(&fx.a.join(format!("{i}.jpg")), format!("photo {i}").as_bytes());
    }
    let a = fx.add(&fx.a);
    let ids: Vec<i64> = (0..prints.len()).map(|i| fx.row(a, &format!("{i}.jpg")).id).collect();
    for (id, p) in ids.iter().zip(prints) {
        fx.set(*id, &format!("phash='{p:016x}808080', width=4000, height=3000"));
    }
    library::regroup_similar(&fx.engine.db).unwrap();
    ids
}

#[test]
fn marking_the_others_never_marks_a_photo_unlike_the_kept_one() {
    let fx = Fx::new();
    // 0 and 2 are each close to 1, but not to each other.
    let ids = lookalikes(&fx, &[0, 0xff, 0xffff]);
    fx.set(ids[0], "fav=1");
    let group = fx.sql(|c| c.query_row(&format!("SELECT similar FROM files WHERE id={}", ids[0]), [], |r| r.get::<_, i64>(0)).unwrap());
    let shown = library::similar_group(&fx.engine.db, group).unwrap();
    assert_eq!(shown["items"][0]["id"], ids[0], "the favorite is the one to keep");
    library::mark_similar_others(&fx.engine.db, &format!("s:{group}")).unwrap();
    let decision = |i: usize| fx.sql(|c| c.query_row(&format!("SELECT decision FROM files WHERE id={}", ids[i]), [], |r| r.get::<_, Option<String>>(0)).unwrap());
    assert_eq!(decision(0), None);
    assert_eq!(decision(1).as_deref(), Some("delete"));
    assert_eq!(decision(2), None, "it doesn't look like the kept photo");
}

// ---- samples and the older app ----

#[test]
fn a_plain_or_sample_library_never_imports_the_real_one() {
    let tmp = tempfile::tempdir().unwrap();
    let old = Fx::new();
    old.pair();
    std::env::set_var("PHOTO_CLEANUP_HOME", old.tmp.path().join("home"));
    for sample in [true, false] {
        let e = Engine::open_with(tmp.path().join(format!("{sample}")), sample).unwrap();
        assert!(e.drive_list().unwrap().is_empty());
    }
}

#[test]
fn the_older_index_is_imported_whole_even_with_other_columns() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("old");
    fs::create_dir_all(old.join("thumbs")).unwrap();
    fs::write(old.join("thumbs/abc-480.jpg"), b"picture").unwrap();
    let c = rusqlite::Connection::open(old.join("library.db")).unwrap();
    // Fewer columns than now, in another order.
    c.execute_batch(
        "CREATE TABLE sources(id INTEGER PRIMARY KEY, name TEXT, volume TEXT, rel TEXT, position INTEGER);
         CREATE TABLE files(id INTEGER PRIMARY KEY, name TEXT, dir TEXT, rel TEXT, source INTEGER, ext TEXT, size INTEGER, mtime INTEGER,
           kind TEXT, decision TEXT, quick TEXT, full TEXT, taken TEXT);
         CREATE TABLE favorites(hash TEXT PRIMARY KEY, quick TEXT, full TEXT, at TEXT);
         INSERT INTO sources VALUES(3,'Seagate','SOME-ID','',1);
         INSERT INTO files VALUES(9,'x.jpg','d','d/x.jpg',3,'.jpg',10,1600000000000000000,'photo','keep','q','f','2020-01-02T03:04:05');
         INSERT INTO favorites VALUES('f:f','q','f','');",
    )
    .unwrap();
    drop(c);
    let db = Db::open(tmp.path().join("new")).unwrap();
    assert!(import::import_python_index(&db, Some(&old)).unwrap());
    albums::sync(&db).unwrap();
    let r = db.with(|c| Ok(c.query_row("SELECT * FROM files", [], file_from_row)?)).unwrap();
    assert_eq!((r.id, r.source, r.rel.as_str(), r.decision.as_deref(), r.fav), (9, 3, "d/x.jpg", Some("keep"), 1));
    assert!(db.home.join("thumbs/abc-480.jpg").exists());
    assert!(!import::import_python_index(&db, Some(&old)).unwrap(), "only once");
}

#[test]
fn a_failed_import_leaves_nothing_half_done() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("old");
    fs::create_dir_all(&old).unwrap();
    let c = rusqlite::Connection::open(old.join("library.db")).unwrap();
    c.execute_batch(
        "CREATE TABLE sources(id INTEGER PRIMARY KEY, name TEXT, volume TEXT, rel TEXT, position INTEGER);
         CREATE TABLE files(id INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO sources VALUES(1,'A','V','',1); INSERT INTO files VALUES(1,'x.jpg');",
    )
    .unwrap();
    drop(c);
    let db = Db::open(tmp.path().join("new")).unwrap();
    assert!(import::import_python_index(&db, Some(&old)).is_err());
    assert_eq!(db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM sources", [], |r| r.get::<_, i64>(0))?)).unwrap(), 0);
}

#[test]
fn one_library_cannot_be_open_twice() {
    let fx = Fx::new();
    assert!(Engine::open(fx.tmp.path().join("home")).is_err());
}

// ---- albums, search, trips ----

fn ids_of(v: &Value) -> Vec<i64> {
    v["ids"].as_array().unwrap().iter().map(|i| i.as_i64().unwrap()).collect()
}

#[test]
fn albums_with_overlapping_names_stay_apart() {
    let fx = Fx::new();
    put(&fx.a.join("x.jpg"), b"one");
    put(&fx.a.join("y.jpg"), b"two");
    let a = fx.add(&fx.a);
    let (x, y) = (fx.row(a, "x.jpg").id, fx.row(a, "y.jpg").id);
    let db = &fx.engine.db;
    let make = |name: &str| albums::create_album(db, name).unwrap()["id"].as_i64().unwrap();
    let (beach, beach_house) = (make("Beach"), make("Beach House"));
    albums::add_to_album(db, beach, &[x]).unwrap();
    albums::add_to_album(db, beach_house, &[y]).unwrap();
    let show = |id: i64| ids_of(&library::grid(db, "library", &json!({"album": id}), "new").unwrap());
    assert_eq!((show(beach), show(beach_house)), (vec![x], vec![y]));
    assert!(albums::create_album(db, "beach").is_err());
    albums::remove_from_album(db, beach, &[x]).unwrap();
    assert!(show(beach).is_empty());
}

#[test]
fn search_by_content_matches_whole_words() {
    let fx = Fx::new();
    put(&fx.a.join("x.jpg"), b"one");
    put(&fx.a.join("y.jpg"), b"two");
    let a = fx.add(&fx.a);
    let (x, y) = (fx.row(a, "x.jpg").id, fx.row(a, "y.jpg").id);
    fx.sql(|c| {
        c.execute("DELETE FROM smart_fts", []).unwrap();
        for (id, labels) in [(x, "beach, car"), (y, "card game")] {
            c.execute("INSERT INTO smart_fts(rowid,name,camera,taken,place,labels,ocr) VALUES(?1,'','','','',?2,'')", rusqlite::params![id, labels]).unwrap();
        }
    });
    let find = |q: &str| ids_of(&library::grid(&fx.engine.db, "library", &json!({"q": q}), "new").unwrap());
    assert_eq!(find("car"), [x]);
    assert_eq!(find("beaches"), [x]);
    assert_eq!(find("\"card game\""), [y]);
    for odd in ["\"", "a\"b", "*", "may 300000", "feb 99999999999", "labels:x", "("] {
        find(odd); // must not fail
    }
}

#[test]
fn a_trip_survives_screenshots_and_keeps_its_id() {
    let fx = Fx::new();
    let mut when = Vec::new();
    for i in 0..20 {
        put(&fx.a.join(format!("{i:02}.jpg")), format!("photo {i}").as_bytes());
        when.push(i);
    }
    let a = fx.add(&fx.a);
    let id = |i: i32| fx.row(a, &format!("{i:02}.jpg")).id;
    for i in 0..20 {
        // Twelve at home in January, then a trip in March with a screenshot in the middle.
        let sql = match i {
            0..=11 => format!("taken='2024-01-{:02}T12:00:00', lat=45.52, lon=-122.67, city='Portland'", i + 1),
            15 => "taken='2024-03-02T09:00:00', lat=NULL, lon=NULL, city=NULL".into(),
            _ => format!("taken='2024-03-{:02}T12:00:00', lat=-33.87, lon=151.2, city='Sydney'", 1 + (i - 12) / 3),
        };
        fx.set(id(i), &sql);
    }
    let db = &fx.engine.db;
    events::recompute(db, true).unwrap();
    let trips = || events::listing(db).unwrap().into_iter().filter(|t| t["kind"] == "trip").collect::<Vec<_>>();
    let before = trips();
    assert_eq!(before.len(), 1, "{before:?}");
    assert_eq!((before[0]["place"].as_str(), before[0]["count"].as_i64()), (Some("Sydney"), Some(8)));
    fx.set(id(0), "taken='2023-06-01T12:00:00'");
    events::recompute(db, false).unwrap();
    assert_eq!(trips()[0]["id"], before[0]["id"]);

    // A picture of a ticket is a poor cover, and a favorite is the best one.
    for i in 12..15 {
        fx.set(id(i), "ocr='BOARDING PASS SAN DIEGO TO SYDNEY GATE B12'");
    }
    let cover = trips()[0]["cover"].as_i64().unwrap();
    assert!((12..15).all(|i| id(i) != cover), "{cover}");
    fx.set(id(16), "fav=1");
    assert_eq!(trips()[0]["cover"], id(16));
}

#[test]
fn a_photo_in_to_delete_can_still_be_opened() {
    let fx = Fx::new();
    let (_, _, extra) = fx.pair();
    fx.mark(&[extra.id]);
    mover::move_marked(&fx.engine.db, 1, false, &Work::default()).unwrap();
    let (_, path) = browse::original_path(&fx.engine.db, extra.id).unwrap();
    assert!(path.ends_with("To Delete (Photo Cleanup)/dump/x.jpg"));
    let item = browse::item(&fx.engine.db, extra.id).unwrap();
    assert_eq!((item["state"].as_str(), item["copies_list"].as_array().unwrap().len()), (Some("trashed"), 1));
    assert_eq!(ids_of(&library::grid(&fx.engine.db, "staged", &json!({}), "new").unwrap()), [extra.id]);
}

#[test]
fn stopping_a_move_keeps_what_is_done_and_leaves_the_rest() {
    let fx = Fx::new();
    let (_, _, extra) = fx.pair();
    fx.mark(&[extra.id]);
    let work = Work::default();
    work.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let r = mover::move_marked(&fx.engine.db, 1, false, &work).unwrap();
    assert_eq!((r["moved"].as_i64(), r["stopped"].as_bool()), (Some(0), Some(true)));
    assert_eq!(files(&fx.b), ["dump/x.jpg"]);
}

#[test]
fn the_library_shows_one_of_each_photo() {
    let fx = Fx::new();
    let (a, b, extra) = fx.pair();
    let show = |f: Value| ids_of(&library::grid(&fx.engine.db, "library", &f, "new").unwrap());
    let kept = fx.row(a, "keep/x.jpg").id;
    assert_eq!(show(json!({})), [kept]);
    assert_eq!(show(json!({"sources": [b]})), [extra.id], "but a drive shows all it has");
    assert_eq!(fx.engine.state().unwrap()["library"], 1);
}
