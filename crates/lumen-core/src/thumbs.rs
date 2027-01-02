//! JPEG thumbnail cache keyed by content hash so identical files share a
//! picture and unplugged drives stay browsable.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::decode::{decode_rgb, write_jpeg};
use crate::media::{ffmpeg_bin, kind_of};

pub struct Thumbs {
    pub dir: PathBuf,
    pub cap: u64,
    made: AtomicU64,
}

impl Thumbs {
    pub fn new(home: &Path) -> Self {
        let dir = home.join("thumbs");
        let _ = std::fs::create_dir_all(&dir);
        let cap = std::env::var("LUMEN_THUMB_CAP")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1_000_000_000)
            .max(10_000_000);
        Self {
            dir,
            cap,
            made: AtomicU64::new(0),
        }
    }

    pub fn path_for(&self, key: &str, px: u32) -> PathBuf {
        let k = if key.len() >= 40 { &key[..40] } else { key };
        self.dir.join(format!("{k}-{px}.jpg"))
    }

    pub fn cached(&self, key: &str, px: u32) -> Option<PathBuf> {
        if key.is_empty() {
            return None;
        }
        let p = self.path_for(key, px);
        if p.exists() {
            let _ = filetime_touch(&p);
            Some(p)
        } else {
            None
        }
    }

    pub fn have(&self, key: &str, px: u32) -> bool {
        !key.is_empty() && self.path_for(key, px).exists()
    }

    pub fn get(&self, key: &str, px: u32, path: &Path, kind: &str) -> Option<PathBuf> {
        if let Some(p) = self.cached(key, px) {
            return Some(p);
        }
        let out = self.path_for(key, px);
        if kind == "video" {
            video_thumb(path, &out, px)?;
        } else if let Some(img) = decode_rgb(path, px) {
            write_jpeg(&out, &img, 75).ok()?;
        } else {
            return self.cached(key, 480);
        }
        let n = self.made.fetch_add(1, Ordering::Relaxed);
        if n % 200 == 0 {
            self.prune(None);
        }
        if out.exists() {
            Some(out)
        } else {
            None
        }
    }

    pub fn prune(&self, keep: Option<&std::collections::HashSet<String>>) {
        let mut files = Vec::new();
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("jpg") {
                continue;
            }
            let Ok(st) = p.metadata() else { continue };
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let (key, px) = stem.rsplit_once('-').unwrap_or((stem, "480"));
            let px: u32 = px.parse().unwrap_or(480);
            let orphan = keep.map(|k| !k.contains(key)).unwrap_or(false);
            files.push((orphan, px >= 2048, st.modified().ok(), st.len(), p));
        }
        let mut total: u64 = files.iter().map(|f| f.3).sum();
        files.sort_by(|a, b| (!a.0, !a.1, a.2).cmp(&(!b.0, !b.1, b.2)));
        // orphans first, then previews, then LRU — invert because we sorted with false first
        files.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
        for (_, _, _, size, p) in files {
            if total <= self.cap {
                break;
            }
            let _ = std::fs::remove_file(&p);
            total = total.saturating_sub(size);
        }
    }
}

fn video_thumb(path: &Path, out: &Path, px: u32) -> Option<()> {
    let tmp = out.with_extension("tmp.jpg");
    for t in ["0.5", "0"] {
        let _ = std::process::Command::new(ffmpeg_bin())
            .args(["-v", "error", "-y", "-ss", t, "-i"])
            .arg(path)
            .args([
                "-frames:v", "1",
                "-vf",
                &format!("scale='min({px},iw)':'min({px},ih)':force_original_aspect_ratio=decrease"),
                "-q:v", "4",
            ])
            .arg(&tmp)
            .output();
        if tmp.exists() && tmp.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            let _ = std::fs::rename(&tmp, out);
            return Some(());
        }
    }
    let _ = std::fs::remove_file(&tmp);
    None
}

fn filetime_touch(p: &Path) -> std::io::Result<()> {
    let now = std::time::SystemTime::now();
    let f = std::fs::File::open(p)?;
    f.set_modified(now)
}

pub fn placeholder_of(path: &Path, ext: &str) -> Option<String> {
    let _ = ext;
    crate::phash::mean_color(path)
}

#[allow(dead_code)]
fn _kind(ext: &str) -> &'static str {
    kind_of(ext)
}
