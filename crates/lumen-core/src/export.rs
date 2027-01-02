//! Copy a photo out or reveal it. Never moves or overwrites.

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

use crate::browse;
use crate::db::Db;
use crate::error::Result;

pub fn desktop() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join("Desktop")
}

pub fn unique_path(folder: &Path, name: &str) -> PathBuf {
    let dest = folder.join(name);
    if !dest.exists() {
        return dest;
    }
    let path = Path::new(name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut n = 2;
    loop {
        let dest = folder.join(format!("{stem} ({n}){ext}"));
        if !dest.exists() {
            return dest;
        }
        n += 1;
    }
}

pub fn copy_file(src: &Path, dest: &Path) -> Result<PathBuf> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut inf = fs::File::open(src)?;
    let mut out = fs::OpenOptions::new().write(true).create_new(true).open(dest)?;
    std::io::copy(&mut inf, &mut out)?;
    Ok(dest.to_path_buf())
}

pub fn copy_unique(src: &Path, folder: &Path, name: &str) -> Result<PathBuf> {
    fs::create_dir_all(folder)?;
    for _ in 0..1000 {
        let dest = unique_path(folder, name);
        match copy_file(src, &dest) {
            Ok(p) => return Ok(p),
            Err(_) if dest.exists() => continue,
            Err(e) => return Err(e),
        }
    }
    Err(crate::error::Error::msg("Could not find a free name to copy to."))
}

pub fn copy_out(db: &Db, fid: i64, dest_dir: Option<&Path>) -> Result<Value> {
    let dest_dir = dest_dir.map(Path::to_path_buf).unwrap_or_else(desktop);
    let (r, path) = browse::original_path(db, fid)?;
    let mut written = vec![copy_unique(Path::new(&path), &dest_dir, &r.name)?];
    let drive_root = Path::new(&path)
        .ancestors()
        .find(|p| path.ends_with(&r.rel) && p.join(&r.rel) == Path::new(&path))
        .map(|p| p.to_path_buf());
    let _ = drive_root;
    let kids: Vec<(String, String)> = db.with(|c| {
        let mut stmt = c.prepare("SELECT name, rel FROM files WHERE parent=?1 AND state='ok'")?;
        let v = stmt.query_map([fid], |k| Ok((k.get(0)?, k.get(1)?)))?.filter_map(|x| x.ok()).collect();
        Ok(v)
    })?;
    let root = Path::new(&path).parent().map(|p| {
        // reconstruct root from original path and rel
        let rel = Path::new(&r.rel);
        let mut cur = Path::new(&path).to_path_buf();
        for _ in rel.components() {
            cur = cur.parent().unwrap_or(Path::new("/")).to_path_buf();
        }
        cur
    });
    if let Some(root) = root {
        for (name, rel) in kids {
            let kid_path = root.join(rel);
            if kid_path.is_file() {
                written.push(copy_unique(&kid_path, &dest_dir, &name)?);
            }
        }
    }
    Ok(json!({"copied": written.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(), "name": written[0].file_name().unwrap().to_string_lossy()}))
}

pub fn reveal(path: &str) -> Result<Value> {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").args(["-R", path]).status();
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").args(["/select,", path]).status();
    }
    Ok(json!({"ok": true, "path": path}))
}
