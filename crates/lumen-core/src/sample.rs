//! Sample drives for trying Lumen without touching real photos.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::db::Db;
use crate::engine::Engine;
use crate::error::Result;
use crate::media::ffmpeg_bin;

pub fn build(root: &Path, home: &Path) -> Result<(PathBuf, PathBuf)> {
    let main = root.join("Main library");
    let old = root.join("Old Seagate");
    if root.join("ready").exists() {
        return Ok((main, old));
    }
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(home);
    std::fs::create_dir_all(main.join("Photos/2022/July"))?;
    std::fs::create_dir_all(main.join("Photos/Screenshots"))?;
    std::fs::create_dir_all(old.join("iPhone Backup 2022/DCIM"))?;
    let colors = ["e76f51", "f4a261", "2a9d8f", "264653", "e9c46a"];
    for i in 0..12 {
        let jpg = main.join(format!("Photos/2022/July/IMG_{}.JPG", 3300 + i));
        ff(&[
            "-f", "lavfi", "-i",
            &format!("color=0x{}:s=800x600", colors[i % colors.len()]),
            "-frames:v", "1",
            jpg.to_str().unwrap(),
        ])?;
        if i < 8 {
            let _ = std::fs::copy(&jpg, old.join(format!("iPhone Backup 2022/DCIM/IMG_{}.JPG", 3300 + i)));
        }
    }
    for i in 0..4 {
        let p = main.join(format!("Photos/Screenshots/IMG_{}.PNG", 4100 + i));
        ff(&[
            "-f", "lavfi", "-i", "color=0x3a86ff:s=1170x2532",
            "-frames:v", "1",
            p.to_str().unwrap(),
        ])?;
    }
    std::fs::write(root.join("ready"), b"1")?;
    let _ = home;
    Ok((main, old))
}

fn ff(args: &[&str]) -> Result<()> {
    let st = Command::new(ffmpeg_bin()).args(["-v", "error", "-y"]).args(args).status()?;
    if !st.success() {
        return Err(crate::error::Error::msg("ffmpeg failed while making sample photos"));
    }
    Ok(())
}

pub fn open_sample(repo: &Path) -> Result<Engine> {
    let root = repo.join("lumen-sample");
    let home = repo.join("lumen-sample-data");
    let (main, old) = build(&root, &home)?;
    let engine = Engine::open_with(&home, true)?;
    if engine.sources()?.is_empty() {
        engine.add_drive(&main, Some("Main library"))?;
        engine.add_drive(&old, Some("Old Seagate"))?;
        for s in engine.sources()? {
            engine.scan_blocking(s["id"].as_i64().unwrap())?;
        }
    }
    Ok(engine)
}

#[allow(dead_code)]
fn _db() {
    let _ = std::any::type_name::<Db>();
}
