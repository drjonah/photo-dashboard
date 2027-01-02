//! Who is in the photos, with made-up numbers in place of the model.

use lumen_core::{browse, decode::write_jpeg, decode::RgbImage, library, people, Engine};
use serde_json::{json, Value};

const DIM: usize = 128;

struct Fx {
    _tmp: tempfile::TempDir,
    e: Engine,
    /// Photo IDs, in order of their names.
    photos: Vec<i64>,
}

/// Photos that were read already, with the faces given: `(photo, who, how far off)`. Two numbers
/// far from each other are two people, and `off` turns a face away from how they usually look.
fn library(photos: usize, faces: &[(usize, usize, f32)]) -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let drive = tmp.path().join("A");
    std::fs::create_dir_all(&drive).unwrap();
    for i in 0..photos {
        std::fs::write(drive.join(format!("{i:03}.jpg")), format!("photo {i}")).unwrap();
    }
    let e = Engine::open(tmp.path().join("home")).unwrap();
    let id = e.add_drive(&drive, None).unwrap()["id"].as_i64().unwrap();
    e.scan_blocking(id).unwrap();
    let photos = e
        .db
        .tx(|c| {
            c.execute("UPDATE files SET similar=NULL, shot=0", [])?;
            let mut stmt = c.prepare("SELECT id FROM files ORDER BY rel")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<Result<Vec<i64>, _>>()?)
        })
        .unwrap();
    let fx = Fx { _tmp: tmp, e, photos };
    for f in faces {
        fx.face(*f);
    }
    people::group(&fx.e.db).unwrap();
    fx
}

impl Fx {
    /// Each face is off in a direction of its own, so two that are off by 45 degrees are half alike.
    fn face(&self, (photo, who, off): (usize, usize, f32)) -> i64 {
        self.e
            .db
            .tx(|c| {
                let n: i64 = c.query_row("SELECT COUNT(*) FROM faces", [], |r| r.get(0))?;
                let mut v = [0u8; DIM];
                v[who] = (off.to_radians().cos() * 127.0) as u8;
                v[20 + n as usize] = (off.to_radians().sin() * 127.0) as u8;
                c.execute(
                    "INSERT INTO faces(quick,x,y,w,h,clear,v) SELECT quick, ?2, 0.2, 0.2, 0.3, 0.5, ?3 FROM files WHERE id=?1",
                    rusqlite::params![self.photos[photo], who as f64 / 10.0, v],
                )?;
                Ok(c.last_insert_rowid())
            })
            .unwrap()
    }

    /// Name, photos and who it could be, for everyone in the list.
    fn list(&self) -> Vec<(Option<String>, i64, Option<String>)> {
        let text = |v: &Value| v.as_str().map(str::to_string);
        people::list(&self.e.db).unwrap().iter().map(|p| (text(&p["name"]), p["count"].as_i64().unwrap(), text(&p["maybe"]))).collect()
    }

    fn id(&self, at: usize) -> i64 {
        people::list(&self.e.db).unwrap()[at]["id"].as_i64().unwrap()
    }

    fn grid(&self, filter: Value) -> Vec<usize> {
        let g = library::grid(&self.e.db, "library", &filter, "old").unwrap();
        let mut out: Vec<usize> = g["ids"].as_array().unwrap().iter().map(|i| self.photos.iter().position(|p| *p == i.as_i64().unwrap()).unwrap()).collect();
        out.sort();
        out
    }

    fn faces(&self, photo: usize) -> Vec<Value> {
        browse::item(&self.e.db, self.photos[photo]).unwrap()["people"].as_array().unwrap().clone()
    }
}

fn named(name: &str, n: i64) -> (Option<String>, i64, Option<String>) {
    (Some(name.into()), n, None)
}

#[test]
fn faces_are_put_together_and_strangers_left_out() {
    // One person in four photos, another in three, and one who is only in two.
    let fx = library(8, &[(0, 0, 20.0), (1, 0, 25.0), (2, 0, 30.0), (3, 0, 10.0), (3, 1, 20.0), (4, 1, 20.0), (5, 1, 30.0), (6, 2, 10.0), (7, 2, 10.0)]);
    assert_eq!(fx.list(), [(None, 4, None), (None, 3, None)]);
    assert_eq!(fx.e.state().unwrap()["people"], 2);
    assert_eq!(fx.grid(json!({"person": fx.id(0)})), [0, 1, 2, 3]);
    let both = fx.faces(3);
    assert_eq!((both.len(), &both[0]["person"], &both[1]["person"]), (2, &json!(fx.id(0)), &json!(fx.id(1))));
}

#[test]
fn a_name_is_found_and_goes_to_new_photos() {
    let fx = library(6, &[(0, 0, 20.0), (1, 0, 25.0), (2, 0, 30.0), (3, 1, 0.0)]);
    let anna = fx.id(0);
    assert_eq!(people::name(&fx.e.db, anna, "  Anna Maria ").unwrap(), anna);
    assert!(people::name(&fx.e.db, anna, " ").is_err());
    assert_eq!(fx.list(), [named("Anna Maria", 3)]);
    for q in ["anna", "maria", "Anna Maria"] {
        assert_eq!(fx.grid(json!({"q": q})), [0, 1, 2], "{q}");
    }
    assert!(fx.grid(json!({"q": "ann"})).is_empty());
    // A search by description keeps the name, and looks for the rest.
    assert_eq!(fx.grid(json!({"q": "anna on the beach", "limits": true})), [0, 1, 2]);
    assert_eq!(fx.grid(json!({"q": "beach", "limits": true})).len(), 6);

    fx.face((4, 0, 35.0));
    people::group(&fx.e.db).unwrap();
    assert_eq!((fx.id(0), fx.list()), (anna, vec![named("Anna Maria", 4)]));
}

#[test]
fn one_name_makes_one_person() {
    // The same person at two ages: each alike in itself, and only somewhat like the other.
    let fx = library(8, &[(0, 0, 0.0), (1, 0, 0.0), (2, 0, 0.0), (3, 1, 0.0), (4, 1, 0.0), (5, 1, 0.0)]);
    let (a, b) = (fx.id(0), fx.id(1));
    people::name(&fx.e.db, a, "Émile").unwrap();
    assert_eq!(people::name(&fx.e.db, b, "émile").unwrap(), a);
    assert_eq!(fx.list(), [named("Émile", 6)]);
    // New photos from either age are still recognized.
    fx.face((6, 0, 30.0));
    fx.face((7, 1, 30.0));
    people::group(&fx.e.db).unwrap();
    assert_eq!(fx.list(), [named("Émile", 8)]);
}

#[test]
fn people_with_names_are_never_joined_but_may_be_asked_about() {
    let fx = library(9, &[(0, 0, 0.0), (1, 0, 0.0), (2, 0, 0.0), (3, 1, 0.0), (4, 1, 0.0), (5, 1, 0.0)]);
    let (a, b) = (fx.id(0), fx.id(1));
    people::name(&fx.e.db, a, "Anna").unwrap();
    people::name(&fx.e.db, b, "Ben").unwrap();
    // Everything between them goes to one or the other.
    fx.e.db
        .tx(|c| {
            let mut v = [0u8; DIM];
            (v[0], v[1]) = (91, 89);
            for p in &fx.photos[6..9] {
                c.execute("INSERT INTO faces(quick,x,y,w,h,clear,v) SELECT quick, 0, 0, 0.1, 0.1, 0.5, ?2 FROM files WHERE id=?1", rusqlite::params![p, v])?;
            }
            Ok(())
        })
        .unwrap();
    people::group(&fx.e.db).unwrap();
    assert_eq!(fx.list(), [named("Anna", 6), named("Ben", 3)]);

    // Off by 65 degrees is 0.42 alike: not enough to join, enough to ask.
    let fx = library(6, &[(0, 0, 0.0), (1, 0, 0.0), (2, 0, 0.0)]);
    people::name(&fx.e.db, fx.id(0), "Anna").unwrap();
    fx.e.db
        .tx(|c| {
            let mut v = [0u8; DIM];
            (v[0], v[9]) = (54, 115);
            for p in &fx.photos[3..6] {
                c.execute("INSERT INTO faces(quick,x,y,w,h,clear,v) SELECT quick, 0, 0, 0.1, 0.1, 0.5, ?2 FROM files WHERE id=?1", rusqlite::params![p, v])?;
            }
            Ok(())
        })
        .unwrap();
    people::group(&fx.e.db).unwrap();
    assert_eq!(fx.list(), [named("Anna", 3), (None, 3, Some("Anna".into()))]);
}

#[test]
fn a_photo_of_someone_else_is_taken_out_for_good() {
    let fx = library(5, &[(0, 0, 20.0), (1, 0, 25.0), (2, 0, 30.0), (3, 0, 20.0), (4, 0, 20.0)]);
    let anna = fx.id(0);
    people::name(&fx.e.db, anna, "Anna").unwrap();
    people::not(&fx.e.db, anna, &fx.photos[3..4]).unwrap();
    for _ in 0..2 {
        people::group(&fx.e.db).unwrap();
        assert_eq!(fx.grid(json!({"person": anna})), [0, 1, 2, 4]);
    }
    // And back, because that was a mistake.
    let face = fx.faces(3)[0]["face"].as_i64().unwrap();
    assert_eq!(people::name_face(&fx.e.db, face, "anna").unwrap(), anna);
    assert_eq!(fx.grid(json!({"person": anna})), [0, 1, 2, 3, 4]);
}

#[test]
fn naming_one_face_names_who_it_was_put_with_or_moves_it() {
    let fx = library(6, &[(0, 0, 20.0), (1, 0, 20.0), (2, 0, 20.0), (3, 0, 20.0), (4, 5, 0.0)]);
    let face = |p: usize| fx.faces(p)[0]["face"].as_i64().unwrap();
    let anna = people::name_face(&fx.e.db, face(1), "Anna").unwrap();
    assert_eq!(fx.list(), [named("Anna", 4)]);
    // She has a name now, so this is about one photo only.
    let twin = people::name_face(&fx.e.db, face(3), "Twin").unwrap();
    assert_ne!(twin, anna);
    people::group(&fx.e.db).unwrap();
    assert_eq!(fx.list(), [named("Anna", 3), named("Twin", 1)]);
    // Someone seen once can have a name too.
    people::name_face(&fx.e.db, face(4), "Carl").unwrap();
    assert_eq!(fx.grid(json!({"q": "carl"})), [4]);
    assert!(people::name_face(&fx.e.db, 999, "Nobody").is_err());
    assert_eq!(fx.list().len(), 3);
}

#[test]
fn hidden_people_stay_hidden() {
    let fx = library(5, &[(0, 0, 20.0), (1, 0, 20.0), (2, 0, 20.0)]);
    let id = fx.id(0);
    people::hide(&fx.e.db, id, true).unwrap();
    fx.face((3, 0, 20.0));
    people::group(&fx.e.db).unwrap();
    let all = people::list(&fx.e.db).unwrap();
    assert_eq!((all.len(), &all[0]["hidden"], &all[0]["count"], &all[0]["id"]), (1, &json!(true), &json!(4), &json!(id)));
    assert_eq!(fx.e.state().unwrap()["people"], 0);
    people::hide(&fx.e.db, id, false).unwrap();
    assert_eq!(fx.e.state().unwrap()["people"], 1);
}

#[test]
fn a_face_is_cut_out_and_everything_is_forgotten_when_turned_off() {
    let fx = library(3, &[(0, 0, 0.0), (1, 0, 0.0), (2, 0, 0.0)]);
    let quick: String = fx.e.db.with(|c| Ok(c.query_row("SELECT quick FROM files WHERE id=?1", [fx.photos[0]], |r| r.get(0))?)).unwrap();
    // Red where the face is, and blue around it.
    let pixels = (0..400 * 300).flat_map(|i| if (i % 400) < 120 && (60..150).contains(&(i / 400)) { [200, 0, 0] } else { [0, 0, 200] }).collect();
    write_jpeg(&fx.e.thumbs.path_for(&quick, 2048), &RgbImage { width: 400, height: 300, pixels }, 90).unwrap();
    let face = fx.faces(0)[0]["face"].as_i64().unwrap();
    let path = fx.e.face_path(face).unwrap().unwrap();
    let img = image::open(&path).unwrap().to_rgb8();
    assert_eq!(img.dimensions(), (240, 240));
    assert!(img.get_pixel(60, 120)[0] > 150 && img.get_pixel(230, 230)[2] > 150);
    assert!(fx.e.face_path(999).unwrap().is_none());

    people::name(&fx.e.db, fx.id(0), "Anna").unwrap();
    fx.e.use_people(false).unwrap();
    assert!(fx.list().is_empty() && !path.exists() && fx.faces(0).is_empty());
    for t in ["looked", "faces", "bunches", "people", "apart"] {
        let n: i64 = fx.e.db.with(|c| Ok(c.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))?)).unwrap();
        assert_eq!(n, 0, "{t}");
    }
}

/// cargo test --release --test people large -- --ignored --nocapture
#[test]
#[ignore]
fn a_large_library_is_put_together_quickly() {
    let fx = library(1, &[]);
    fx.e.db
        .tx(|c| {
            let mut x = 7u32;
            let mut rand = || {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 8) as f32 / (1 << 24) as f32 - 0.5
            };
            let who: Vec<Vec<f32>> = (0..300).map(|_| (0..DIM).map(|_| rand()).collect()).collect();
            for i in 0..20_000 {
                // Every other face is of someone seen only once.
                let v: Vec<u8> = (0..DIM).map(|d| ((if i % 2 == 0 { who[i / 2 % 300][d] } else { 0.0 } + rand() * 0.8) * 130.0) as i8 as u8).collect();
                c.execute("INSERT INTO faces(quick,x,y,w,h,clear,v) VALUES(?1,0,0,0.1,0.1,0.5,?2)", rusqlite::params![format!("{i}"), v])?;
            }
            Ok(())
        })
        .unwrap();
    for _ in 0..2 {
        let t = std::time::Instant::now();
        people::group(&fx.e.db).unwrap();
        let n: i64 = fx.e.db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM people", [], |r| r.get(0))?)).unwrap();
        println!("{n} people in {:?}", t.elapsed());
    }
    let known = fx.e.db.with(|c| Ok(c.query_row("SELECT MIN(id) FROM people", [], |r| r.get(0))?)).unwrap();
    people::name(&fx.e.db, known, "Anna").unwrap();
    let t = std::time::Instant::now();
    people::possible(&fx.e.db, known).unwrap();
    println!("guesses in {:?}", t.elapsed());
}

/// The photos of each guess, with how alike they are.
fn guesses(fx: &Fx, person: i64) -> Vec<(usize, i64, f64)> {
    let at = |g: &Value| fx.photos.iter().position(|p| g["photo"] == *p).unwrap();
    people::possible(&fx.e.db, person).unwrap().iter().map(|g| (at(g), g["count"].as_i64().unwrap(), (g["alike"].as_f64().unwrap() * 10.0).round() / 10.0)).collect()
}

#[test]
fn faces_that_could_be_someone_are_offered_until_answered() {
    // Three clear ones, then one each at 0.4, 0.3 and 0.2 alike, and one at 0.4 in a photo she is in.
    let fx = library(8, &[(0, 0, 0.0), (1, 0, 0.0), (2, 0, 0.0), (3, 0, 66.4), (4, 0, 72.5), (5, 0, 78.5), (2, 0, 66.4)]);
    let anna = fx.id(0);
    assert!(guesses(&fx, anna).is_empty(), "nobody knows who this is yet");
    people::name(&fx.e.db, anna, "Anna").unwrap();
    assert_eq!(guesses(&fx, anna), [(3, 1, 0.4), (4, 1, 0.3)]);
    let face = |p: usize| fx.faces(p)[0]["face"].as_i64().unwrap();

    people::no(&fx.e.db, anna, &[face(4)]).unwrap();
    assert_eq!(guesses(&fx, anna), [(3, 1, 0.4)]);
    people::yes(&fx.e.db, anna, face(3)).unwrap();
    assert!(guesses(&fx, anna).is_empty());
    assert_eq!((fx.list(), fx.grid(json!({"person": anna}))), (vec![named("Anna", 4)], vec![0, 1, 2, 3]));

    // Nobody can be taken from someone with a name, nor given to someone who is gone.
    people::name_face(&fx.e.db, face(5), "Ben").unwrap();
    assert!(people::yes(&fx.e.db, anna, face(5)).is_err());
    assert!(people::yes(&fx.e.db, 999, face(4)).is_err());
}

#[test]
fn faces_that_were_put_together_are_one_guess() {
    // Three photos of someone who is 0.42 alike, as in the same person years later.
    let later = |fx: &Fx| {
        fx.e.db
            .tx(|c| {
                let mut v = [0u8; DIM];
                (v[0], v[9]) = (54, 115);
                for p in &fx.photos[3..6] {
                    c.execute("INSERT INTO faces(quick,x,y,w,h,clear,v) SELECT quick, 0, 0, 0.1, 0.1, 0.5, ?2 FROM files WHERE id=?1", rusqlite::params![p, v])?;
                }
                Ok(())
            })
            .unwrap();
        people::group(&fx.e.db).unwrap();
        people::name(&fx.e.db, fx.id(0), "Anna").unwrap();
        (fx.id(0), fx.faces(4)[0]["face"].as_i64().unwrap())
    };
    let fx = library(6, &[(0, 0, 0.0), (1, 0, 0.0), (2, 0, 0.0)]);
    let (anna, face) = later(&fx);
    assert_eq!(guesses(&fx, anna).iter().map(|g| g.1).collect::<Vec<_>>(), [3]);
    people::yes(&fx.e.db, anna, face).unwrap();
    assert_eq!(fx.list(), [named("Anna", 6)]);

    let fx = library(6, &[(0, 0, 0.0), (1, 0, 0.0), (2, 0, 0.0)]);
    let (anna, face) = later(&fx);
    people::no(&fx.e.db, anna, &[face]).unwrap();
    people::group(&fx.e.db).unwrap();
    assert!(guesses(&fx, anna).is_empty());
    assert_eq!(fx.list().len(), 2, "they stay a person of their own");
}
