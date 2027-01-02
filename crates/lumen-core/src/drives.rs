//! Finding drives. A drive is remembered by volume ID, not name or mount path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::error::{Error, Result};

pub const INTERNAL: &str = "internal";
pub const TRASH: &str = "To Delete (Photo Cleanup)";

static MOUNTS: Mutex<Option<(Instant, HashMap<String, PathBuf>)>> = Mutex::new(None);

pub fn mounts(fresh: bool) -> HashMap<String, PathBuf> {
    let mut guard = MOUNTS.lock().unwrap();
    if !fresh {
        if let Some((at, map)) = guard.as_ref() {
            if at.elapsed() < Duration::from_secs(2) {
                return map.clone();
            }
        }
    }
    let mut found = HashMap::new();
    #[cfg(target_os = "macos")]
    {
        if let Ok(names) = std::fs::read_dir("/Volumes") {
            let mut list: Vec<_> = names.filter_map(|e| e.ok()).collect();
            list.sort_by_key(|e| e.file_name());
            for e in list {
                let p = e.path();
                if p.is_symlink() {
                    continue;
                }
                if is_mount(&p) {
                    found.entry(volume_id(&p)).or_insert(p);
                }
            }
        }
    }
    #[cfg(windows)]
    {
        for letter in b'A'..=b'Z' {
            let p = PathBuf::from(format!("{}:\\", letter as char));
            if p.exists() {
                found.entry(volume_id(&p)).or_insert(p);
            }
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for root in ["/media", "/mnt", "/run/media"] {
            if let Ok(rd) = std::fs::read_dir(root) {
                for e in rd.flatten() {
                    let p = e.path();
                    if is_mount(&p) {
                        found.entry(volume_id(&p)).or_insert(p);
                    }
                }
            }
        }
    }
    *guard = Some((Instant::now(), found.clone()));
    found
}

fn is_mount(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = std::fs::metadata(path) else { return false };
        let Some(parent) = path.parent() else { return false };
        let Ok(pmeta) = std::fs::metadata(parent) else { return false };
        meta.dev() != pmeta.dev() || path == Path::new("/")
    }
    #[cfg(not(unix))]
    {
        path.exists()
    }
}

/// The drive's own ID. Asking the system starts a program, so the answer is kept for as long as
/// the same file system stays mounted there.
fn volume_id(mount: &Path) -> String {
    static KNOWN: Mutex<Option<HashMap<(PathBuf, String), String>>> = Mutex::new(None);
    let Some(stamp) = mount_stamp(mount) else { return read_volume_id(mount).0 };
    let key = (mount.to_path_buf(), stamp);
    if let Some(id) = KNOWN.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        return id.clone();
    }
    let (id, sure) = read_volume_id(mount);
    if sure {
        KNOWN.lock().unwrap().get_or_insert_with(HashMap::new).insert(key, id.clone());
    }
    id
}

/// Changes whenever a different file system is mounted at the same place.
fn mount_stamp(mount: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(mount).ok()?;
        let made = m.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        Some(format!("{}:{}:{:?}:{:?}", m.dev(), m.ino(), made, usage(mount).map(|u| u.0)))
    }
    #[cfg(not(unix))]
    {
        let _ = mount;
        None
    }
}

/// The ID, and whether it is the real one rather than a stand-in.
fn read_volume_id(mount: &Path) -> (String, bool) {
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("diskutil")
            .args(["info", "-plist"])
            .arg(mount)
            .output()
        {
            if let Some(uuid) = plist_uuid(&out.stdout) {
                return (uuid, true);
            }
        }
    }
    let name = mount
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| mount.display().to_string());
    let blocks = usage(mount).map(|(t, _)| t).unwrap_or(0);
    (format!("name:{name}:{blocks}"), false)
}

fn plist_uuid(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let key = "<key>VolumeUUID</key>";
    let i = text.find(key)?;
    let rest = &text[i + key.len()..];
    let start = rest.find("<string>")? + 8;
    let end = rest[start..].find("</string>")?;
    Some(rest[start..start + end].to_string())
}

pub fn locate(path: &Path) -> Result<(String, String)> {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut path = path;
    if let Some(s) = path.to_str() {
        if let Some(stripped) = s.strip_prefix("/System/Volumes/Data/") {
            path = PathBuf::from("/").join(stripped);
        }
    }
    if !path.is_dir() {
        return Err(Error::msg("That folder doesn't exist."));
    }
    let mut top = path.clone();
    while !is_mount(&top) {
        match top.parent() {
            Some(p) if p != top => top = p.to_path_buf(),
            _ => break,
        }
    }
    #[cfg(target_os = "macos")]
    {
        if top.starts_with("/Volumes/") {
            let rel = path.strip_prefix(&top).unwrap_or(Path::new(""));
            let rel = if rel.as_os_str().is_empty() {
                String::new()
            } else {
                rel.to_string_lossy().replace('\\', "/")
            };
            return Ok((volume_id(&top), rel));
        }
        if path == Path::new("/") {
            return Err(Error::msg("Choose a folder, not the whole Mac."));
        }
        let rel = path
            .strip_prefix("/")
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        return Ok((INTERNAL.into(), rel));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let rel = path
            .strip_prefix(&top)
            .unwrap_or(Path::new(""))
            .to_string_lossy()
            .replace('\\', "/");
        Ok((volume_id(&top), rel))
    }
}

pub fn present(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        if !path.starts_with("/Volumes/") {
            return true;
        }
        let mut top = path.to_path_buf();
        while top.parent().map(|p| p != Path::new("/Volumes") && p != top).unwrap_or(false) {
            top = top.parent().unwrap().to_path_buf();
        }
        return is_mount(&top);
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

pub fn root(volume: &str, rel: &str, fresh: bool) -> Option<PathBuf> {
    let base = if volume == INTERNAL {
        PathBuf::from("/")
    } else {
        mounts(fresh).get(volume)?.clone()
    };
    let p = if rel.is_empty() { base } else { base.join(rel) };
    if present(&p) {
        Some(p)
    } else {
        None
    }
}

pub fn writable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        unsafe {
            libc::access(
                std::ffi::CString::new(path.to_string_lossy().as_bytes())
                    .unwrap()
                    .as_ptr(),
                libc::W_OK,
            ) == 0
        }
    }
    #[cfg(not(unix))]
    {
        path.metadata().map(|m| !m.permissions().readonly()).unwrap_or(false)
    }
}

pub fn usage(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        let c = std::ffi::CString::new(path.to_string_lossy().as_bytes()).ok()?;
        unsafe {
            let mut s: libc::statvfs = std::mem::zeroed();
            if libc::statvfs(c.as_ptr(), &mut s) != 0 {
                return None;
            }
            let total = s.f_blocks as u64 * s.f_frsize as u64;
            let used = total.saturating_sub(s.f_bavail as u64 * s.f_frsize as u64);
            Some((total, used))
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

pub fn inside(rel: &str, folder: &str) -> bool {
    folder.is_empty() || rel == folder || rel.starts_with(&format!("{folder}/"))
}

pub fn overlaps(av: &str, ar: &str, bv: &str, br: &str) -> bool {
    if av != bv {
        return false;
    }
    let x = ar.to_lowercase();
    let y = br.to_lowercase();
    inside(&x, &y) || inside(&y, &x)
}
