//! What can be set on the Settings page, and what follows from it.

use lumen_core::settings::{Settings, GB};
use lumen_core::{library, Engine};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct Fx {
    tmp: tempfile::TempDir,
    drive: PathBuf,
    id: i64,
    engine: Engine,
}

impl Fx {
    fn new(names: &[&str]) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let drive = tmp.path().join("A");
        std::fs::create_dir_all(&drive).unwrap();
        names.iter().for_each(|n| put(&drive, n));
        let engine = Engine::open(tmp.path().join("home")).unwrap();
        let id = engine.add_drive(&drive, None).unwrap()["id"].as_i64().unwrap();
        engine.scan_blocking(id).unwrap();
        Self { tmp, drive, id, engine }
    }

    fn run(&self, sql: &str) {
        self.engine.db.with(|c| Ok(c.execute(sql, [])?)).unwrap();
    }

    fn shown(&self, filter: serde_json::Value) -> usize {
        library::grid(&self.engine.db, "library", &filter, "new").unwrap()["ids"].as_array().unwrap().len()
    }

    fn similar(&self) -> i64 {
        self.engine.db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM files WHERE similar IS NOT NULL", [], |r| r.get(0))?)).unwrap()
    }

    /// Unplug the drive, add a photo to it somewhere else, and plug it in again.
    fn replug(&self, new: &str) {
        let away = self.tmp.path().join("away");
        std::fs::rename(&self.drive, &away).unwrap();
        self.engine.pulse().unwrap();
        put(&away, new);
        std::fs::rename(&away, &self.drive).unwrap();
        self.engine.pulse().unwrap();
    }

    fn becomes(&self, n: usize) -> bool {
        let begun = Instant::now();
        while self.shown(json!({})) != n {
            if begun.elapsed() > Duration::from_secs(10) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }
}

fn put(dir: &Path, name: &str) {
    std::fs::write(dir.join(name), format!("photo {name}")).unwrap();
}

#[test]
fn settings_are_kept_and_wrong_ones_are_refused() {
    let fx = Fx::new(&["1.jpg"]);
    let e = &fx.engine;
    assert_eq!(Settings::load(&e.db).unwrap(), Settings::default());
    e.change_settings(&json!({"previews": GB, "read_on_connect": true})).unwrap();
    let want = Settings { previews: GB, read_on_connect: true, ..Default::default() };
    for wrong in [json!({"previews": 5}), json!({"similar": "very"}), json!({"protect": false}), json!(3)] {
        assert!(e.change_settings(&wrong).is_err(), "{wrong}");
    }
    assert_eq!(Settings::load(&e.db).unwrap(), want);
    e.db.set_setting("preferences", "{broken").unwrap();
    assert_eq!(Settings::load(&e.db).unwrap(), Settings::default());
}

#[test]
fn closeness_regroups_similar_photos() {
    let fx = Fx::new(&["1.jpg", "2.jpg"]);
    // 8 bits apart, and from no known time.
    fx.run("UPDATE files SET taken=NULL, phash=CASE name WHEN '1.jpg' THEN '0000000000000000808080' ELSE '00000000000000ff808080' END");
    library::regroup_similar(&fx.engine.db).unwrap();
    assert_eq!(fx.similar(), 2);
    fx.engine.change_settings(&json!({"similar": "strict"})).unwrap();
    assert_eq!(fx.similar(), 0);
    fx.engine.change_settings(&json!({"similar": "loose"})).unwrap();
    assert_eq!(fx.similar(), 2);
}

#[test]
fn hidden_screenshots_can_still_be_found() {
    let fx = Fx::new(&["1.jpg", "2.jpg"]);
    fx.run("UPDATE files SET shot=(name='2.jpg')");
    fx.engine.change_settings(&json!({"library_shots": false})).unwrap();
    let state = fx.engine.state().unwrap();
    assert_eq!((state["library"].as_i64(), state["hide_shots"].as_bool()), (Some(1), Some(true)));
    assert_eq!(fx.shown(json!({"hide_shots": true})), 1);
    assert_eq!(fx.shown(json!({"hide_shots": true, "kind": "shot"})), 1);
    assert_eq!(fx.shown(json!({"hide_shots": true, "q": "2.jpg"})), 1);
    assert_eq!(fx.shown(json!({})), 2);
}

#[test]
fn a_drive_is_read_when_plugged_in_only_if_asked() {
    let fx = Fx::new(&["1.jpg"]);
    fx.replug("2.jpg");
    assert!(fx.engine.pulse().unwrap()["scan"].is_null());
    assert_eq!(fx.shown(json!({})), 1);
    fx.engine.change_settings(&json!({"read_on_connect": true})).unwrap();
    fx.replug("3.jpg");
    assert!(fx.becomes(3));
}

#[test]
fn a_paused_drive_stays_paused() {
    let fx = Fx::new(&["1.jpg"]);
    fx.engine.change_settings(&json!({"read_on_connect": true})).unwrap();
    fx.run(&format!("UPDATE sources SET scan_state='paused' WHERE id={}", fx.id));
    fx.replug("2.jpg");
    let p = fx.engine.pulse().unwrap();
    assert!(p["scan"].is_null() && p["queue"].as_array().unwrap().is_empty());
}
