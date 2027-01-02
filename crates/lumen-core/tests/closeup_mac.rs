//! Finds closed eyes for real, with Apple's face detection.
#![cfg(target_os = "macos")]

use lumen_core::{closeup, vision, Engine};
use std::path::Path;

#[test]
fn whoever_blinks_is_found() {
    let tmp = tempfile::tempdir().unwrap();
    let drive = tmp.path().join("A");
    std::fs::create_dir_all(&drive).unwrap();
    for n in 1..=3 {
        let name = format!("together-{n}.jpg");
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("data/together").join(&name), drive.join(&name)).unwrap();
    }
    let e = Engine::open(tmp.path().join("home")).unwrap();
    let id = e.add_drive(&drive, None).unwrap()["id"].as_i64().unwrap();
    e.scan_blocking(id).unwrap();
    assert_eq!(closeup::pending(&e.db).unwrap(), 0, "looked at ahead of time");
    let ids: Vec<i64> = e
        .db
        .with(|c| Ok(c.prepare("SELECT id FROM files ORDER BY rel")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?))
        .unwrap();
    let got = closeup::compare(&e.db, &e.thumbs, &ids).unwrap();
    let closed: Vec<Vec<Option<bool>>> = got["rows"].as_array().unwrap().iter().map(|r| r.as_array().unwrap().iter().map(|f| f["closed"].as_bool()).collect()).collect();
    let (o, x) = (Some(false), Some(true));
    assert_eq!(closed, [[o, o, x], [o, x, o], [o, o, x]]);
}

/// Prints how far the eyes are open in every picture of a folder, to choose the limit by:
/// LUMEN_EYES=<folder>
#[test]
fn how_far_eyes_are_open() {
    let Ok(folder) = std::env::var("LUMEN_EYES") else { return };
    let mut files: Vec<_> = std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "jpg")).collect();
    files.sort();
    for f in files {
        for face in vision::find(&f).unwrap() {
            println!("eyes\t{}\t{:.3}\t{:.3}\t{:.2}\t{:.2}", f.file_stem().unwrap().to_string_lossy(), face.open[0], face.open[1], face.clear, face.place[3]);
        }
    }
}
