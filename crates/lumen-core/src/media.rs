//! Known extensions, ffmpeg lookup, and photo/video classification.

use std::path::{Path, PathBuf};

pub const PHOTO: &[&str] = &[
    ".heic", ".heif", ".jpg", ".jpeg", ".png", ".gif", ".webp", ".dng",
    ".cr2", ".cr3", ".nef", ".arw", ".raf", ".orf", ".rw2",
];
pub const VIDEO: &[&str] = &[".mov", ".mp4", ".m4v"];
pub const SIDECAR: &[&str] = &[".aae"];

pub fn known(ext: &str) -> bool {
    PHOTO.contains(&ext) || VIDEO.contains(&ext) || SIDECAR.contains(&ext)
}

pub fn kind_of(ext: &str) -> &'static str {
    if PHOTO.contains(&ext) {
        "photo"
    } else if VIDEO.contains(&ext) {
        "video"
    } else {
        "sidecar"
    }
}

pub fn ffmpeg_bin() -> PathBuf {
    sidecar("ffmpeg")
}

fn sidecar(name: &str) -> PathBuf {
    if let Ok(p) = std::env::var(format!("LUMEN_{}", name.to_uppercase())) {
        return PathBuf::from(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let cand = dir.join(name);
            if cand.exists() {
                return cand;
            }
            #[cfg(windows)]
            {
                let cand = dir.join(format!("{name}.exe"));
                if cand.exists() {
                    return cand;
                }
            }
            // macOS bundle: Contents/MacOS/ffmpeg next to the app binary
            let res = dir.join("../Resources").join(name);
            if res.exists() {
                return res;
            }
        }
    }
    // An app opened from Finder doesn't get the shell's PATH.
    for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
        let cand = Path::new(dir).join(name);
        if cand.exists() {
            return cand;
        }
    }
    PathBuf::from(name)
}

pub fn ext_of(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{}", s.to_lowercase()))
        .unwrap_or_default()
}
