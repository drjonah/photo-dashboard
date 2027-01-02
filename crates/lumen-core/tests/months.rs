//! Going through "Everything else" by month, and putting photos aside to decide later.

use lumen_core::engine::Engine;
use lumen_core::library::{self, decide};
use lumen_core::{mover, taste};
use serde_json::{json, Value};

/// Photos called after their number, each in the month given.
fn with(months: &[&str]) -> (tempfile::TempDir, Engine) {
    let tmp = tempfile::tempdir().unwrap();
    let engine = Engine::open(tmp.path().join("home")).unwrap();
    engine
        .db
        .tx(|c| {
            for (i, m) in months.iter().enumerate() {
                let taken = (!m.is_empty()).then(|| format!("{m}-10T12:00:00"));
                c.execute(
                    "INSERT INTO files(source,rel,dir,name,ext,size,item_size,mtime,quick,kind,taken) VALUES(1,?1,'',?1,'.jpg',10,10,1,?1,'photo',?2)",
                    (format!("{}", i + 1), taken),
                )?;
            }
            Ok(())
        })
        .unwrap();
    (tmp, engine)
}

fn months(e: &Engine) -> Vec<(String, i64, i64, i64)> {
    library::months(&e.db, &json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["month"].as_str().unwrap().into(), m["total"].as_i64().unwrap(), m["left"].as_i64().unwrap(), m["later"].as_i64().unwrap()))
        .collect()
}

fn ids(e: &Engine, pile: &str, filter: Value) -> Vec<i64> {
    library::grid(&e.db, pile, &filter, "old").unwrap()["ids"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect()
}

#[test]
fn each_month_says_how_much_is_left_and_opens_to_just_that() {
    let (_tmp, e) = with(&["2024-07", "2024-07", "2024-07", "2023-12", ""]);
    decide(&e.db, &[1], Some("keep"), false).unwrap();
    decide(&e.db, &[2, 4], Some("delete"), false).unwrap();
    assert_eq!(months(&e), [("2024-07".into(), 3, 1, 0), ("2023-12".into(), 1, 0, 0), (String::new(), 1, 1, 0)]);
    assert_eq!(ids(&e, "rest", json!({"month": "2024-07"})), [3]);
    assert_eq!(ids(&e, "rest", json!({"month": ""})), [5]);
    let left: i64 = months(&e).iter().map(|m| m.2).sum();
    assert_eq!(json!(left), library::counts(&e.db).unwrap()["rest"]["count"]);
}

#[test]
fn a_photo_known_only_by_its_year_is_not_put_in_january() {
    let (_tmp, e) = with(&["2024-01", "2024-01"]);
    e.db.with(|c| Ok(c.execute("UPDATE files SET taken='2024-01-01T00:00:00', dated='folder-year' WHERE id=2", [])?)).unwrap();
    assert_eq!(months(&e), [("2024-01".into(), 1, 1, 0), ("2024".into(), 1, 1, 0)]);
    assert_eq!(ids(&e, "rest", json!({"month": "2024-01"})), [1]);
    assert_eq!(ids(&e, "rest", json!({"month": "2024"})), [2]);
}

#[test]
fn a_protected_photo_is_not_something_to_go_through() {
    let (_tmp, e) = with(&["2024-07", "2024-07"]);
    decide(&e.db, &[1], Some("later"), false).unwrap();
    e.db.with(|c| Ok(c.execute("UPDATE files SET protected=1 WHERE id=1", [])?)).unwrap();
    assert_eq!(months(&e), [("2024-07".into(), 1, 1, 0)]);
    assert!(ids(&e, "later", json!({})).is_empty());
}

#[test]
fn what_is_put_aside_waits_in_one_place_until_it_is_decided() {
    let (_tmp, e) = with(&["2024-07", "2024-07"]);
    decide(&e.db, &[1], Some("later"), false).unwrap();
    assert_eq!(ids(&e, "rest", json!({})), [2]);
    assert_eq!(ids(&e, "later", json!({})), [1]);
    assert_eq!(months(&e), [("2024-07".into(), 2, 1, 1)]);
    assert_eq!(mover::staging(&e.db).unwrap()["last"]["count"], 0, "it is not staged");

    library::undo(&e.db).unwrap();
    assert_eq!(ids(&e, "rest", json!({})), [1, 2]);

    decide(&e.db, &[1], Some("later"), false).unwrap();
    decide(&e.db, &[1], Some("delete"), false).unwrap();
    assert!(ids(&e, "later", json!({})).is_empty());
    library::undo(&e.db).unwrap();
    assert_eq!(ids(&e, "later", json!({})), [1], "undo puts it back where it was");
}

#[test]
fn putting_aside_teaches_nothing() {
    let (_tmp, e) = with(&["2024-07", "2024-07"]);
    let learned = || -> i64 {
        taste::remember(&e.db).unwrap();
        e.db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM choices", [], |r| r.get(0))?)).unwrap()
    };
    decide(&e.db, &[1], Some("later"), false).unwrap();
    assert_eq!(learned(), 0);
    decide(&e.db, &[1], Some("keep"), false).unwrap();
    assert_eq!(learned(), 1);
    decide(&e.db, &[1], Some("later"), false).unwrap();
    assert_eq!(learned(), 0, "a choice taken back is forgotten");
}
