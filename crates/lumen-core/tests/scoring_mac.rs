//! Runs Apple's scoring for real, on the sample photos in the repository.
#![cfg(target_os = "macos")]

use lumen_core::decode::{decode_rgb, write_jpeg, RgbImage};
use lumen_core::{indexer, library, vision, Engine};
use std::path::{Path, PathBuf};

fn media() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../photocleanup/sample_media")
}

/// The picture with every point averaged with its neighbours.
fn blurred(img: &RgbImage, by: usize) -> RgbImage {
    let (w, h) = (img.width as usize, img.height as usize);
    let mut out = img.pixels.clone();
    for (dx, dy) in [(1usize, 0usize), (0, 1)] {
        let from = out.clone();
        for y in 0..h {
            for x in 0..w {
                for c in 0..3 {
                    let (mut sum, mut n) = (0u32, 0u32);
                    for k in 0..=2 * by {
                        let (xx, yy) = (x + dx * k, y + dy * k);
                        let (Some(xx), Some(yy)) = (xx.checked_sub(dx * by), yy.checked_sub(dy * by)) else { continue };
                        if xx < w && yy < h {
                            sum += from[(yy * w + xx) * 3 + c] as u32;
                            n += 1;
                        }
                    }
                    out[(y * w + x) * 3 + c] = (sum / n) as u8;
                }
            }
        }
    }
    RgbImage { width: img.width, height: img.height, pixels: out }
}

#[test]
fn the_sharp_shot_is_kept_over_a_blurred_one() {
    if !vision::can_score() {
        eprintln!("This macOS can't score pictures.");
        return;
    }
    for name in ["red_apple.jpg", "beach_sunset_child.jpg", "golden_dog.jpg", "boarding_pass.jpg"] {
        let at = std::time::Instant::now();
        println!("{name}: {:?} in {:?}", vision::score(&media().join(name)).unwrap(), at.elapsed());
    }
    let child = vision::analyze(&media().join("beach_sunset_child.jpg"), "photo").unwrap();
    println!("child labels: {}", child.labels);
    let noticed = child.quality.unwrap().people > 0 || vision::labels_text(&child.labels).split(", ").any(|l| l == "people" || l == "child");
    assert!(noticed, "a child seen from behind wasn't noticed");
    let tmp = tempfile::tempdir().unwrap();
    let drive = tmp.path().join("A");
    std::fs::create_dir_all(&drive).unwrap();
    let img = decode_rgb(&media().join("golden_dog.jpg"), 2048).unwrap();
    // The blurred one comes first by name, so only its score can rule it out.
    write_jpeg(&drive.join("a.jpg"), &blurred(&img, 4), 95).unwrap();
    write_jpeg(&drive.join("b.jpg"), &img, 95).unwrap();
    let engine = Engine::open(tmp.path().join("home")).unwrap();
    let id = engine.add_drive(&drive, None).unwrap()["id"].as_i64().unwrap();
    engine.scan_blocking(id).unwrap();
    assert_eq!(indexer::pending(&engine.db).unwrap(), 0);
    let group: i64 = engine.db.with(|c| Ok(c.query_row("SELECT similar FROM files WHERE rel='a.jpg'", [], |r| r.get(0))?)).unwrap();
    // Without this the larger file would win, whatever the scores say.
    engine.db.with(|c| Ok(c.execute("UPDATE files SET item_size=100", [])?)).unwrap();
    let g = library::similar_group(&engine.db, group).unwrap();
    println!("{g:#}");
    assert_eq!(g["items"][0]["name"], "b.jpg");
    assert!(g["items"][1]["reason"].is_string());

    // Photos looked at before there were scores get one without being read for text again.
    engine.db.with(|c| Ok(c.execute_batch("DELETE FROM scores; UPDATE vision SET ocr='kept'")?)).unwrap();
    assert_eq!(indexer::pending(&engine.db).unwrap(), 2);
    engine.scan_blocking(id).unwrap();
    assert_eq!(indexer::pending(&engine.db).unwrap(), 0);
    let kept: i64 = engine.db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM vision v JOIN scores s ON s.file=v.file WHERE v.ocr='kept' AND s.score IS NOT NULL", [], |r| r.get(0))?)).unwrap();
    assert_eq!(kept, 2);
}
