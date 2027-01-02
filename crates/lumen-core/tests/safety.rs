//! Port of the Python safety tests. Files are identical only after a full-hash
//! match; last copies need separate approval; nothing is overwritten.

use lumen_core::engine::Engine;
use lumen_core::library;
use lumen_core::mover::{self, Work};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn put(path: &Path, data: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    let f = fs::File::open(path).unwrap();
    f.set_modified(t).unwrap();
}

fn files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(p: &Path, root: &Path, out: &mut Vec<String>) {
        if let Ok(rd) = fs::read_dir(p) {
            for e in rd.flatten() {
                let path = e.path();
                if path.is_dir() {
                    walk(&path, root, out);
                } else {
                    out.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    walk(root, root, &mut out);
    out.sort();
    out
}

struct Fx {
    _tmp: tempfile::TempDir,
    a: PathBuf,
    b: PathBuf,
    engine: Engine,
}

impl Fx {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("A");
        let b = tmp.path().join("B");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let engine = Engine::open(tmp.path().join("home")).unwrap();
        Self { _tmp: tmp, a, b, engine }
    }

    fn add(&self, paths: &[&Path]) -> Vec<i64> {
        let mut ids = Vec::new();
        for p in paths {
            let id = self.engine.add_drive(p, None).unwrap()["id"].as_i64().unwrap();
            self.engine.scan_blocking(id).unwrap();
            ids.push(id);
        }
        ids
    }

    fn row(&self, name: &str, source: Option<i64>) -> lumen_core::library::FileRow {
        self.engine
            .db
            .with(|c| {
                Ok(if let Some(s) = source {
                    c.query_row(
                        "SELECT * FROM files WHERE name=?1 AND source=?2",
                        rusqlite::params![name, s],
                        lumen_core::library::file_from_row,
                    )
                } else {
                    c.query_row("SELECT * FROM files WHERE name=?1", [name], lumen_core::library::file_from_row)
                }
                .unwrap())
            })
            .unwrap()
    }
}

#[test]
fn same_quick_hash_but_different_middle_is_not_a_duplicate() {
    let fx = Fx::new();
    let mut big = vec![0u8; 600_000];
    put(&fx.a.join("x.jpg"), &big);
    big[150_000] = 1;
    put(&fx.b.join("y.jpg"), &big);
    fx.add(&[&fx.a, &fx.b]);
    let x = fx.row("x.jpg", None);
    let y = fx.row("y.jpg", None);
    assert_eq!(x.quick, y.quick);
    assert_eq!((x.copies, y.copies), (1, 1));
}

#[test]
fn highest_drive_keeps_and_order_changes_it() {
    let fx = Fx::new();
    put(&fx.a.join("x.jpg"), b"same-bytes");
    put(&fx.b.join("y.jpg"), b"same-bytes");
    let ids = fx.add(&[&fx.a, &fx.b]);
    assert_eq!(fx.row("y.jpg", None).is_extra, 1);
    fx.engine.db.with(|c| {
        c.execute("UPDATE sources SET position=1 WHERE id=?1", [ids[1]]).unwrap();
        c.execute("UPDATE sources SET position=2 WHERE id=?1", [ids[0]]).unwrap();
        Ok(())
    }).unwrap();
    library::regroup(&fx.engine.db).unwrap();
    assert_eq!((fx.row("x.jpg", None).is_extra, fx.row("y.jpg", None).is_extra), (1, 0));
}

#[test]
fn overlapping_folders_are_refused() {
    let fx = Fx::new();
    put(&fx.a.join("sub/x.jpg"), b"1");
    fx.add(&[&fx.a]);
    assert!(fx.engine.add_drive(&fx.a.join("sub"), None).is_err());
    assert!(fx.engine.add_drive(&fx.a, None).is_err());
}

#[test]
fn protected_folders_cannot_be_marked() {
    let fx = Fx::new();
    put(&fx.a.join("x.jpg"), b"p");
    put(&fx.b.join("safe/y.jpg"), b"p");
    let ids = fx.add(&[&fx.a, &fx.b]);
    let y = fx.row("y.jpg", None);
    library::decide(&fx.engine.db, &[y.id], Some("delete"), false).unwrap();
    fx.engine.db.with(|c| {
        c.execute("INSERT INTO rules VALUES(?1,'safe','protect')", [ids[1]]).unwrap();
        Ok(())
    }).unwrap();
    library::apply_rules(&fx.engine.db, ids[1]).unwrap();
    assert!(fx.row("y.jpg", None).decision.is_none());
    assert_eq!(library::decide(&fx.engine.db, &[fx.row("y.jpg", None).id], Some("delete"), false).unwrap(), 0);
}

#[test]
fn undo_restores_a_whole_batch() {
    let fx = Fx::new();
    for i in 0..5 {
        put(&fx.a.join(format!("{i}.jpg")), &[i as u8; 9]);
    }
    fx.add(&[&fx.a]);
    let ids: Vec<i64> = fx.engine.db.with(|c| {
        let mut stmt = c.prepare("SELECT id FROM files").unwrap();
        Ok(stmt.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect())
    }).unwrap();
    assert_eq!(library::decide(&fx.engine.db, &ids, Some("delete"), false).unwrap(), 5);
    assert_eq!(library::undo(&fx.engine.db).unwrap(), 5);
}

#[test]
fn move_restore_empty_and_never_overwrite() {
    let fx = Fx::new();
    put(&fx.a.join("keep/x.jpg"), &[b's'; 200]);
    put(&fx.b.join("dump/x.jpg"), &[b's'; 200]);
    let ids = fx.add(&[&fx.a, &fx.b]);
    let extra = fx.row("x.jpg", Some(ids[1]));
    library::mark_extras(&fx.engine.db, &[extra.full.clone().unwrap()]).unwrap();
    mover::move_marked(&fx.engine.db, 1, false, false, &Work::default()).unwrap();
    assert_eq!(files(&fx.b), vec!["To Delete (Photo Cleanup)/dump/x.jpg"]);
    mover::restore(&fx.engine.db, None, &Work::default()).unwrap();
    assert_eq!(files(&fx.b), vec!["dump/x.jpg"]);
    library::decide(&fx.engine.db, &[fx.row("x.jpg", Some(ids[1])).id], Some("delete"), false).unwrap();
    mover::move_marked(&fx.engine.db, 1, false, false, &Work::default()).unwrap();
    mover::empty(&fx.engine.db, 1, None, &Work::default()).unwrap();
    assert_eq!(files(&fx.a), vec!["keep/x.jpg"]);
    assert!(files(&fx.b).is_empty());
}

#[test]
fn kept_copy_changed_blocks_move() {
    let fx = Fx::new();
    put(&fx.a.join("keep/x.jpg"), &[b's'; 200]);
    put(&fx.b.join("dump/x.jpg"), &[b's'; 200]);
    let ids = fx.add(&[&fx.a, &fx.b]);
    library::mark_extras(&fx.engine.db, &[fx.row("x.jpg", Some(ids[1])).full.unwrap()]).unwrap();
    put(&fx.a.join("keep/x.jpg"), &[b'r'; 200]);
    let r = mover::move_marked(&fx.engine.db, 1, false, false, &Work::default()).unwrap();
    assert_eq!(r["held_count"].as_i64().unwrap(), 1);
    assert_eq!(files(&fx.b), vec!["dump/x.jpg"]);
}

#[test]
fn last_copy_needs_separate_approval() {
    let fx = Fx::new();
    put(&fx.a.join("keep/x.jpg"), &[b's'; 200]);
    put(&fx.b.join("dump/x.jpg"), &[b's'; 200]);
    let ids = fx.add(&[&fx.a, &fx.b]);
    library::decide(
        &fx.engine.db,
        &[fx.row("x.jpg", Some(ids[0])).id],
        Some("delete"),
        true,
    )
    .unwrap();
    let s = mover::summary(&fx.engine.db).unwrap();
    assert_eq!(s["copy"]["count"], 0);
    assert_eq!(s["last"]["count"], 2);
    assert!(mover::move_marked(&fx.engine.db, 2, false, false, &Work::default()).is_err());
}

#[test]
fn nothing_is_overwritten_on_move_or_restore() {
    let fx = Fx::new();
    put(&fx.a.join("keep/x.jpg"), &[b's'; 200]);
    put(&fx.b.join("dump/x.jpg"), &[b's'; 200]);
    let ids = fx.add(&[&fx.a, &fx.b]);
    library::mark_extras(&fx.engine.db, &[fx.row("x.jpg", Some(ids[1])).full.unwrap()]).unwrap();
    put(&fx.b.join("To Delete (Photo Cleanup)/dump/x.jpg"), b"older");
    mover::move_marked(&fx.engine.db, 1, false, false, &Work::default()).unwrap();
    let got = files(&fx.b);
    assert!(got.iter().any(|p| p.ends_with("x (2).jpg")));
    put(&fx.b.join("dump/x.jpg"), b"new file");
    let r = mover::restore(&fx.engine.db, None, &Work::default()).unwrap();
    assert!(r["held"].as_array().unwrap().len() >= 1);
    assert_eq!(fs::read(fx.b.join("dump/x.jpg")).unwrap(), b"new file");
}

#[test]
fn photos_library_links_and_hidden_files_are_ignored() {
    let fx = Fx::new();
    put(&fx.a.join("My.photoslibrary/originals/x.jpg"), b"1");
    put(&fx.a.join("._y.jpg"), b"1");
    fx.add(&[&fx.a]);
    let n: i64 = fx.engine.db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?)).unwrap();
    assert_eq!(n, 0);
}
