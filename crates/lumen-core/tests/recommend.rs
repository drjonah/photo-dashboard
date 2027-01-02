//! Suggestions: which similar shot to keep, and which photos could go.

use lumen_core::recommend::{self, Quality};
use lumen_core::{library, Engine};
use serde_json::{json, Value};
use std::path::PathBuf;

struct Fx {
    _tmp: tempfile::TempDir,
    drive: PathBuf,
    engine: Engine,
}

impl Fx {
    /// Photos that share one look, so they form one group.
    fn new(n: usize) -> (Self, Vec<i64>) {
        let tmp = tempfile::tempdir().unwrap();
        let drive = tmp.path().join("A");
        std::fs::create_dir_all(&drive).unwrap();
        for i in 0..n {
            std::fs::write(drive.join(format!("{i}.jpg")), format!("photo {i}")).unwrap();
        }
        let engine = Engine::open(tmp.path().join("home")).unwrap();
        let id = engine.add_drive(&drive, None).unwrap()["id"].as_i64().unwrap();
        engine.scan_blocking(id).unwrap();
        let fx = Self { _tmp: tmp, drive, engine };
        let ids: Vec<i64> = (0..n)
            .map(|i| fx.sql(&format!("SELECT id FROM files WHERE rel='{i}.jpg'")))
            .collect();
        for id in &ids {
            fx.set(*id, "phash='00000000000000ff808080', width=4000, height=3000, item_size=100");
        }
        library::regroup_similar(&fx.engine.db).unwrap();
        (fx, ids)
    }

    fn sql(&self, q: &str) -> i64 {
        self.engine.db.with(|c| Ok(c.query_row(q, [], |r| r.get(0))?)).unwrap()
    }

    fn set(&self, id: i64, what: &str) {
        self.engine.db.with(|c| Ok(c.execute(&format!("UPDATE files SET {what} WHERE id={id}"), [])?)).unwrap();
    }

    fn score(&self, id: i64, q: Quality) {
        self.engine
            .db
            .with(|c| {
                let quick: String = c.query_row("SELECT quick FROM files WHERE id=?1", [id], |r| r.get(0))?;
                recommend::save(c, id, &quick, &q)
            })
            .unwrap();
    }

    fn group(&self, ids: &[i64]) -> Value {
        let g = self.sql(&format!("SELECT similar FROM files WHERE id={}", ids[0]));
        library::similar_group(&self.engine.db, g).unwrap()
    }

    fn kept(&self, ids: &[i64]) -> usize {
        let keep = self.group(ids)["items"][0]["keeper"].as_i64().unwrap();
        ids.iter().position(|i| *i == keep).unwrap()
    }

    fn reason(&self, ids: &[i64], i: usize) -> Value {
        let g = self.group(ids);
        g["items"].as_array().unwrap().iter().find(|o| o["id"] == ids[i]).unwrap()["reason"].clone()
    }

    fn pile(&self, name: &str) -> i64 {
        library::counts(&self.engine.db).unwrap()[name]["count"].as_i64().unwrap()
    }
}

fn q(score: f64, sharp: f64) -> Quality {
    Quality { score: Some(score), sharp: Some(sharp), ..Default::default() }
}

#[test]
fn the_best_shot_is_kept_and_each_photo_says_why() {
    let (fx, ids) = Fx::new(3);
    for (id, v) in ids.iter().zip([q(0.2, 4.0), q(0.3, 20.0), q(-0.4, 19.0)]) {
        fx.score(*id, v);
    }
    assert_eq!(fx.kept(&ids), 1);
    assert_eq!(fx.reason(&ids, 0), "Less sharp");
    assert_eq!(fx.reason(&ids, 2), "Lower picture quality");
    assert!(fx.reason(&ids, 1).is_string());
}

#[test]
fn clear_faces_win_when_everyone_is_in_every_shot() {
    let (fx, ids) = Fx::new(2);
    let with = |score, face, faces| Quality { face: Some(face), faces, ..q(score, 10.0) };
    fx.score(ids[0], with(0.3, 0.2, 2));
    fx.score(ids[1], with(0.25, 0.7, 2));
    assert_eq!(fx.kept(&ids), 1);
    assert_eq!((fx.reason(&ids, 0), fx.reason(&ids, 1)), (json!("Faces are less clear"), json!("Clearest faces")));
    // With someone missing from one shot, clearer faces prove nothing.
    fx.score(ids[1], with(0.2, 0.7, 1));
    assert_eq!(fx.kept(&ids), 0);
}

#[test]
fn a_favorite_or_a_chosen_photo_beats_any_score() {
    let (fx, ids) = Fx::new(3);
    for (id, v) in ids.iter().zip([q(0.9, 20.0), q(0.1, 9.0), q(0.0, 8.0)]) {
        fx.score(*id, v);
    }
    fx.set(ids[1], "fav=1");
    assert_eq!((fx.kept(&ids), fx.reason(&ids, 1)), (1, json!("A favorite")));
    library::set_similar_keep(&fx.engine.db, ids[2]).unwrap();
    assert_eq!((fx.kept(&ids), fx.reason(&ids, 2)), (2, json!("You chose this one")));
    // Marking the others leaves the favorite alone.
    let g = fx.group(&ids)["key"].as_str().unwrap().to_string();
    assert_eq!(library::mark_similar_others(&fx.engine.db, &g).unwrap(), 1);
    assert_eq!(fx.sql("SELECT COUNT(*) FROM files WHERE fav=1 AND decision IS NULL"), 1);
}

#[test]
fn a_shrunken_copy_never_beats_the_original() {
    let (fx, ids) = Fx::new(3);
    for (id, v) in ids.iter().zip([q(0.9, 30.0), q(0.1, 10.0), q(0.0, 10.0)]) {
        fx.score(*id, v);
    }
    fx.set(ids[0], "width=1600, height=1200");
    assert_eq!((fx.kept(&ids), fx.reason(&ids, 0)), (1, json!("Smaller copy")));
}

#[test]
fn without_every_score_the_old_rule_decides() {
    let (fx, ids) = Fx::new(2);
    fx.set(ids[1], "item_size=200");
    fx.score(ids[0], q(0.9, 20.0));
    assert_eq!((fx.kept(&ids), fx.reason(&ids, 0)), (1, Value::Null));
    // A score for what the file used to hold doesn't count either.
    fx.score(ids[1], q(-0.9, 1.0));
    assert_eq!(fx.kept(&ids), 0);
    fx.set(ids[1], "quick='changed'");
    assert_eq!(fx.kept(&ids), 1);
}

#[test]
fn nearly_equal_shots_are_left_to_the_other_rules() {
    let (fx, ids) = Fx::new(2);
    fx.score(ids[0], q(0.31, 10.0));
    fx.score(ids[1], q(0.30, 10.0));
    fx.set(ids[1], "live=1");
    assert_eq!(fx.kept(&ids), 1, "the Live Photo has more in it");
    assert_eq!(fx.reason(&ids, 0), Value::Null);
}

#[test]
fn the_dull_pile_leaves_out_people_favorites_and_albums() {
    let (fx, ids) = Fx::new(8);
    for (i, id) in ids.iter().enumerate() {
        fx.set(*id, &format!("phash='{:016x}808080'", 0xfffu64 << (i * 7)));
    }
    library::regroup_similar(&fx.engine.db).unwrap();
    assert_eq!((fx.pile("sim"), fx.pile("rest")), (0, 8));
    let dull = Quality { utility: true, ..q(0.1, 9.0) };
    fx.score(ids[0], dull);
    fx.score(ids[1], q(-0.8, 9.0));
    fx.score(ids[2], Quality { faces: 1, face: Some(0.1), ..q(-0.9, 1.0) });
    fx.score(ids[3], dull);
    fx.set(ids[3], "fav=1");
    fx.score(ids[4], dull);
    fx.set(ids[4], "albums='Trip'");
    fx.score(ids[5], q(0.2, 9.0));
    // Someone seen from behind has no face to find.
    fx.score(ids[6], Quality { people: 1, ..q(-0.9, 1.0) });
    fx.score(ids[7], q(-0.9, 1.0));
    fx.set(ids[7], "labels='beach, child, sky'");
    assert_eq!((fx.pile("ideas"), fx.pile("rest")), (2, 8));
    let got = library::grid(&fx.engine.db, "ideas", &json!({}), "old").unwrap();
    let mut got: Vec<i64> = got["ids"].as_array().unwrap().iter().map(|i| i.as_i64().unwrap()).collect();
    got.sort();
    let mut want = vec![ids[0], ids[1]];
    want.sort();
    assert_eq!(got, want);
    let some = library::peek(&fx.engine.db, "rest", &json!({}), 3).unwrap();
    assert_eq!(some["ids"].as_array().unwrap().len(), 3, "a look into a pile is only a look");
    let why = |id: i64| lumen_core::browse::item(&fx.engine.db, id).unwrap()["why"].clone();
    assert_eq!((why(ids[0]), why(ids[1]), why(ids[2])), (json!("Looks practical, not like a memory"), json!("Low picture quality"), Value::Null));
    assert!(fx.drive.join("0.jpg").exists());
    assert_eq!(fx.pile("marked"), 0, "nothing is marked by itself");
}
