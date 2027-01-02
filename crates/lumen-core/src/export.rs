//! Copy a photo out or show it in Finder. Never moves or overwrites.

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

use crate::browse;
use crate::db::Db;
use crate::error::{Error, Result};

fn desktop() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join("Desktop")
}

/// Copy to a free name in `folder`. A copy that fails half way is removed again.
fn copy_unique(src: &Path, folder: &Path, name: &str) -> Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    let mut from = fs::File::open(src)?;
    for n in 1..1000 {
        let dest = folder.join(if n == 1 { name.to_string() } else { format!("{stem} ({n}){ext}") });
        let mut to = match fs::OpenOptions::new().write(true).create_new(true).open(&dest) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        };
        let copied = std::io::copy(&mut from, &mut to).and_then(|_| to.sync_all());
        if let Err(e) = copied {
            drop(to);
            let _ = fs::remove_file(&dest); // ours: it didn't exist before
            return Err(e.into());
        }
        if let Ok(t) = from.metadata().and_then(|m| m.modified()) {
            let _ = to.set_modified(t);
        }
        return Ok(dest);
    }
    Err(Error::msg("There is no free name left to copy to."))
}

/// Copy photos, and the video of a live photo, to a folder.
pub fn copy_out(db: &Db, ids: &[i64], dest: Option<&Path>) -> Result<Value> {
    let dest = dest.map(Path::to_path_buf).unwrap_or_else(desktop);
    let mut copied = Vec::new();
    for fid in ids {
        let parts: Vec<i64> = db.read(|c| {
            let mut stmt = c.prepare("SELECT id FROM files WHERE parent=?1 AND state='ok' AND kind!='sidecar'")?;
            let rows = stmt.query_map([fid], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        for id in std::iter::once(*fid).chain(parts) {
            let (r, path) = browse::original_path(db, id)?;
            copied.push(copy_unique(&path, &dest, &r.name)?);
        }
    }
    let folder = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(json!({"copied": copied.len(), "folder": folder}))
}

pub fn reveal(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    if !std::process::Command::new("open").arg("-R").arg(path).status()?.success() {
        return Err(Error::msg("Finder couldn't show it"));
    }
    #[cfg(windows)]
    std::process::Command::new("explorer").arg("/select,").arg(path).status()?;
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_never_replace_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.jpg");
        fs::write(&src, b"new").unwrap();
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        fs::write(out.join("a.jpg"), b"old").unwrap();
        let got = copy_unique(&src, &out, "a.jpg").unwrap();
        assert_eq!(got.file_name().unwrap(), "a (2).jpg");
        assert_eq!(fs::read(out.join("a.jpg")).unwrap(), b"old");
        assert_eq!(fs::read(got).unwrap(), b"new");
    }
}
