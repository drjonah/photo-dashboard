//! JPEG thumbnail cache keyed by content hash so identical files share a
//! picture and unplugged drives stay browsable.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::decode::{decode_rgb, video_frame, write_jpeg};

pub struct Thumbs {
    pub dir: PathBuf,
    pub cap: u64,
    made: AtomicU64,
    slots: Slots,
}

impl Thumbs {
    pub fn new(home: &Path) -> Self {
        let dir = home.join("thumbs");
        let _ = std::fs::create_dir_all(&dir);
        let cap = std::env::var("LUMEN_THUMB_CAP")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(3_000_000_000)
            .max(10_000_000);
        Self {
            dir,
            cap,
            made: AtomicU64::new(0),
            slots: Slots::new(6),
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
        if key.is_empty() {
            return None;
        }
        // Only a few are decoded at a time so scrolling can't fill memory.
        let _slot = self.slots.take();
        if let Some(p) = self.cached(key, px) {
            return Some(p);
        }
        let out = self.path_for(key, px);
        let img = if kind == "video" { video_frame(path, px) } else { decode_rgb(path, px) };
        let Some(img) = img else { return self.cached(key, 480) };
        write_jpeg(&out, &img, if px > 1000 { 88 } else { 80 }).ok()?;
        self.count();
        if out.exists() {
            Some(out)
        } else {
            None
        }
    }

    /// Save a picture that was decoded for another reason as the 480 px thumbnail.
    pub fn keep(&self, key: &str, img: &crate::decode::RgbImage) {
        if !self.have(key, 480) && !key.is_empty() && write_jpeg(&self.path_for(key, 480), img, 80).is_ok() {
            self.count();
        }
    }

    /// Keep a JPEG that was made elsewhere. Written under another name first, like `write_jpeg`.
    pub fn put(&self, key: &str, px: u32, jpeg: &[u8]) -> Option<PathBuf> {
        let out = self.path_for(key, px);
        static N: AtomicU64 = AtomicU64::new(0);
        let tmp = out.with_extension(format!("{}-p{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        if std::fs::write(&tmp, jpeg).and_then(|_| std::fs::rename(&tmp, &out)).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return None;
        }
        self.count();
        Some(out)
    }

    fn count(&self) {
        if self.made.fetch_add(1, Ordering::Relaxed) % 200 == 0 {
            self.prune(None);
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
            let orphan = keep.is_some_and(|k| !k.contains(key));
            files.push((orphan, px > 1000, st.modified().ok(), st.len(), p));
        }
        let mut total: u64 = files.iter().map(|f| f.3).sum();
        // Orphans first, then large previews, then whatever was used longest ago.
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

fn filetime_touch(p: &Path) -> std::io::Result<()> {
    let now = std::time::SystemTime::now();
    let f = std::fs::File::open(p)?;
    f.set_modified(now)
}

/// A few at a time.
struct Slots {
    free: parking_lot::Mutex<usize>,
    freed: parking_lot::Condvar,
}

struct Slot<'a>(&'a Slots);

impl Slots {
    fn new(n: usize) -> Self {
        Self { free: parking_lot::Mutex::new(n), freed: parking_lot::Condvar::new() }
    }

    fn take(&self) -> Slot<'_> {
        let mut free = self.free.lock();
        while *free == 0 {
            self.freed.wait(&mut free);
        }
        *free -= 1;
        Slot(self)
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        *self.0.free.lock() += 1;
        self.0.freed.notify_one();
    }
}
