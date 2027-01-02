//! Videos saved again, made here with ffmpeg. Without it there is nothing to test.

use lumen_core::engine::Engine;
use lumen_core::library;
use lumen_core::media::ffmpeg_bin;
use serde_json::json;
use std::path::Path;
use std::process::Command;

fn ff(args: &[&str], to: &Path) -> bool {
    Command::new(ffmpeg_bin()).args(["-v", "error", "-y"]).args(args).arg(to).status().is_ok_and(|s| s.success())
}

#[test]
fn a_video_sent_through_a_chat_app_is_found() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("A");
    std::fs::create_dir_all(&dir).unwrap();
    let first = dir.join("IMG_1.MOV");
    let scene = |x: &str| format!("mandelbrot=size=480x360:rate=15:maxiter=400:start_x={x}:end_scale=0.05:end_pts=150");
    let camera = ["-c:v", "h264", "-pix_fmt", "yuv420p", "-movflags", "use_metadata_tags", "-metadata", "com.apple.quicktime.model=iPhone 15 Pro"];
    if !ff(&[&["-f", "lavfi", "-i", &scene("-0.743"), "-t", "8"], &camera[..]].concat(), &first) {
        return;
    }
    let from = first.to_str().unwrap();
    // Smaller, another frame rate, other key frames.
    assert!(ff(&["-i", from, "-vf", "scale=240:-2", "-r", "12", "-g", "250", "-b:v", "60k", "-map_metadata", "-1"], &dir.join("VID-WA0001.mp4")));
    // Just as large, but without the camera.
    assert!(ff(&["-i", from, "-c:v", "h264", "-crf", "12", "-map_metadata", "-1"], &dir.join("export.mp4")));
    // As long as the others, but of something else, and a part of the same video.
    assert!(ff(&[&["-f", "lavfi", "-i", &scene("0.3"), "-t", "8"], &camera[..]].concat(), &dir.join("IMG_2.MOV")));
    assert!(ff(&["-i", from, "-t", "6.5"], &dir.join("part.mp4")));
    // Nothing else is as long as this, so it is never read.
    assert!(ff(&["-i", from, "-t", "3"], &dir.join("short.mp4")));
    std::fs::copy(&first, dir.join("same.MOV")).unwrap();

    // What was sent or exported carries the day that was done.
    for (n, name) in ["VID-WA0001.mp4", "export.mp4"].iter().enumerate() {
        let day = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000 + 86_400 * n as u64);
        std::fs::File::options().write(true).open(dir.join(name)).unwrap().set_modified(day).unwrap();
    }

    let e = Engine::open(tmp.path().join("home")).unwrap();
    let id = e.add_drive(&dir, None).unwrap()["id"].as_i64().unwrap();
    e.scan_blocking(id).unwrap();
    assert_eq!(lumen_core::films::pending(&e.db).unwrap(), 0);

    let got = library::groups_filtered(&e.db, true, &json!({}), "big", 0, 10).unwrap();
    assert_eq!(got["total"], 1, "{got}");
    let items = got["groups"][0]["items"].as_array().unwrap();
    let mut names: Vec<&str> = items.iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert!(["IMG_1.MOV", "same.MOV"].contains(&names[0]), "the recording itself is kept: {names:?}");
    names[1..].sort();
    assert_eq!(names[1..], ["VID-WA0001.mp4", "export.mp4"]);
    let why = |n: &str| items.iter().find(|i| i["name"] == n).unwrap()["reason"].clone();
    assert_eq!((why("VID-WA0001.mp4"), why("export.mp4")), (json!("Smaller copy"), json!("Lost its camera details")));
    assert_eq!(library::mark_similar_others(&e.db, got["groups"][0]["key"].as_str().unwrap()).unwrap(), 2);

    let read: i64 = e.db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM files WHERE name='short.mp4' AND phash IS NULL", [], |r| r.get(0))?)).unwrap();
    assert_eq!(read, 1);
}
