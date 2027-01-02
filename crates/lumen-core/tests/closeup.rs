//! Faces side by side, with their places given instead of found.

use lumen_core::{closeup, library, Engine};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Fx {
    _tmp: tempfile::TempDir,
    e: Engine,
    drive: PathBuf,
    /// In order of their names.
    photos: Vec<i64>,
}

fn library_of(names: &[&str]) -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let drive = tmp.path().join("A");
    std::fs::create_dir_all(&drive).unwrap();
    for n in names {
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("data/together").join(n), drive.join(n)).unwrap();
    }
    let e = Engine::open(tmp.path().join("home")).unwrap();
    let id = e.add_drive(&drive, None).unwrap()["id"].as_i64().unwrap();
    e.scan_blocking(id).unwrap();
    let photos = e
        .db
        .tx(|c| {
            c.execute("DELETE FROM closeups", [])?;
            c.execute("DELETE FROM scores", [])?;
            let mut stmt = c.prepare("SELECT id FROM files ORDER BY rel")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<Result<Vec<i64>, _>>()?)
        })
        .unwrap();
    Fx { _tmp: tmp, e, drive, photos }
}

impl Fx {
    /// Faces given by their middle from left to right, and how far the eyes are open.
    fn faces(&self, photo: usize, faces: &[(f64, f64)]) {
        let faces: Vec<Value> = faces.iter().map(|(x, open)| json!({"place": [x - 0.1, 0.25, 0.2, 0.45], "open": [open, open]})).collect();
        self.e
            .db
            .with(|c| Ok(c.execute("INSERT INTO closeups SELECT quick, ?2 FROM files WHERE id=?1", rusqlite::params![self.photos[photo], json!(faces).to_string()])?))
            .unwrap();
    }

    fn compare(&self, ids: &[i64]) -> Value {
        closeup::compare(&self.e.db, &self.e.thumbs, ids).unwrap()
    }

    fn group(&self) -> Value {
        library::groups_filtered(&self.e.db, true, &json!({}), "new", 0, 10).unwrap()["groups"][0].clone()
    }
}

const OPEN: f64 = 0.35;
const SHUT: f64 = 0.02;

#[test]
fn each_row_is_one_person_and_closed_eyes_are_counted() {
    let fx = library_of(&["together-1.jpg", "together-2.jpg", "together-3.jpg"]);
    fx.faces(0, &[(0.24, OPEN), (0.5, OPEN), (0.77, OPEN)]);
    fx.faces(1, &[(0.77, OPEN), (0.5, SHUT), (0.24, OPEN)]);
    fx.faces(2, &[(0.24, SHUT), (0.77, SHUT)]);
    let [a, b, c] = fx.photos[..] else { panic!() };
    let want = json!([
        [{"n": 0, "closed": true}, {"n": 0, "closed": false}, {"n": 2, "closed": false}],
        [null, {"n": 1, "closed": false}, {"n": 1, "closed": true}],
        [{"n": 1, "closed": true}, {"n": 2, "closed": false}, {"n": 0, "closed": false}],
    ]);
    assert_eq!(fx.compare(&[c, a, b])["rows"], want, "in the order that was asked for");

    let g = fx.group();
    assert_eq!(g["faces"], 3);
    let closed = |id: i64| g["items"].as_array().unwrap().iter().find(|i| i["id"] == id).unwrap()["closed"].clone();
    assert_eq!([a, b, c].map(closed), [0, 1, 2]);
}

#[test]
fn a_face_is_cut_from_the_whole_photo_and_stays_when_the_drive_is_gone() {
    let fx = library_of(&["together-1.jpg", "together-2.jpg"]);
    fx.faces(0, &[(0.24, OPEN), (0.5, OPEN)]);
    fx.faces(1, &[(0.24, OPEN)]);
    let id = fx.photos[0];
    fx.compare(&fx.photos);
    let face = |n| closeup::path(&fx.e.db, &fx.e.thumbs, id, n).unwrap();
    let (w, h) = image::image_dimensions(face(1).unwrap()).unwrap();
    assert!(w == h && w > 400, "{w} x {h}");
    assert!(face(5).is_none(), "there is no such face");
    std::fs::rename(&fx.drive, fx.drive.with_file_name("gone")).unwrap();
    assert!(face(1).is_some());
    // Without it, the small picture that was kept is better than nothing.
    fx.e.clear_previews();
    assert!(image::image_dimensions(face(1).unwrap()).unwrap().0 < 400);
}

#[test]
fn nothing_is_claimed_about_photos_that_were_not_looked_at() {
    let fx = library_of(&["together-1.jpg", "together-2.jpg"]);
    fx.faces(0, &[(0.24, SHUT)]);
    let g = fx.group();
    assert_eq!(g["items"].as_array().unwrap().len(), 2);
    if !lumen_core::vision::FINDS_FACES {
        assert_eq!((&g["faces"], &g["items"][0]["closed"]), (&Value::Null, &json!(0)));
        assert_eq!(fx.compare(&fx.photos), json!({"rows": [], "unread": true}));
    }
}
