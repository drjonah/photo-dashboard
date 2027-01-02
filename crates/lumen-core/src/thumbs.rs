//! JPEG thumbnail cache keyed by content hash so identical files share a
//! picture and unplugged drives stay browsable.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::decode::{decode_rgb, video_frame, write_jpeg};

/// A picture in the cache.
struct Kept {
    large: bool,
    used: Option<std::time::SystemTime>,
    size: u64,
    path: PathBuf,
}

pub struct Thumbs {
    pub dir: PathBuf,
    /// The most space the pictures may take.
    cap: AtomicU64,
    made: AtomicU64,
    slots: Slots,
}

impl Thumbs {
    pub fn new(home: &Path, cap: u64) -> Self {
        let dir = home.join("thumbs");
        let _ = std::fs::create_dir_all(&dir);
        Self {
            dir,
            cap: AtomicU64::new(cap),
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
            self.prune();
        }
    }

    pub fn set_cap(&self, cap: u64) {
        self.cap.store(cap, Ordering::Relaxed);
        self.prune();
    }

    fn files(&self) -> Vec<Kept> {
        let rd = std::fs::read_dir(&self.dir).into_iter().flatten().flatten();
        rd.filter_map(|e| {
            let path = e.path();
            if path.extension()? != "jpg" {
                return None;
            }
            let (_, px) = path.file_stem()?.to_str()?.rsplit_once('-')?;
            let large = px.parse::<u32>().ok()? > 1000;
            let meta = e.metadata().ok()?;
            Some(Kept { large, used: meta.modified().ok(), size: meta.len(), path })
        })
        .collect()
    }

    /// How much space the small pictures and the large ones take.
    pub fn sizes(&self) -> (u64, u64) {
        self.files().iter().fold((0, 0), |(small, large), f| if f.large { (small, large + f.size) } else { (small + f.size, large) })
    }

    /// Stay within the space allowed. Large pictures go first, then whatever was used longest ago.
    fn prune(&self) {
        let cap = self.cap.load(Ordering::Relaxed);
        let mut files = self.files();
        let mut total: u64 = files.iter().map(|f| f.size).sum();
        files.sort_by_key(|f| (!f.large, f.used));
        for f in files {
            if total <= cap {
                break;
            }
            let _ = std::fs::remove_file(&f.path);
            total -= f.size;
        }
    }

    /// Large pictures are made again when a photo is opened. The small ones are all there is to see
    /// of an unplugged drive, so they stay.
    pub fn clear_large(&self) {
        for f in self.files().into_iter().filter(|f| f.large) {
            let _ = std::fs::remove_file(&f.path);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_pictures_make_room_first() {
        let home = tempfile::tempdir().unwrap();
        let t = Thumbs::new(home.path(), 1000);
        for (name, size) in [("a-480", 100), ("b-480", 100), ("a-2048", 400), ("b-4096", 400)] {
            std::fs::write(t.dir.join(format!("{name}.jpg")), vec![0; size]).unwrap();
        }
        assert_eq!(t.sizes(), (200, 800));
        t.set_cap(600);
        assert_eq!(t.sizes(), (200, 400));
        t.clear_large();
        assert_eq!(t.sizes(), (200, 0));
        t.set_cap(150);
        assert_eq!(t.sizes(), (100, 0));
    }
}
