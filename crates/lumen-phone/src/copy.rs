//! Copies photos from the phone to a folder. Never overwrites, and checks each copy.

use crate::hash::{full_file, quick_file, quick_phone};
use crate::items::{split_name, Item};
use crate::{Error, Phone, PhoneFile, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Left free on the destination so a copy can't fill it.
const HEADROOM: u64 = 500 * 1024 * 1024;

/// Proof of one checked copy. `remove` needs it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub phone: String,
    pub file: String,
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
    /// The same file was already there.
    pub existed: bool,
}

/// Call once for a whole selection, before the first copy.
pub fn check_space(items: &[Item], dest: &Path) -> Result<()> {
    let need = items.iter().map(|i| i.size).sum::<u64>() + HEADROOM;
    let free = free_bytes(dest)?;
    if free < need {
        return Err(Error::NoSpace { need, free });
    }
    Ok(())
}

/// Copies every file of one item to `dest/<phone folder>/`. Parts of a Live
/// Photo keep a matching name. On error, parts already copied stay in place and
/// a retry reuses them.
pub fn copy_item(phone: &dyn Phone, item: &Item, dest: &Path) -> Result<Vec<Receipt>> {
    let phone_id = phone.info()?.id;
    let work = WorkDir::new(dest)?;
    let mut staged = Vec::new();
    for (i, f) in item.files.iter().enumerate() {
        let (tmp, sha) = fetch(phone, f, &work.0.join(i.to_string()))?;
        if let Some(at) = f.taken.filter(|t| *t > 0.0) {
            let when = SystemTime::UNIX_EPOCH + Duration::from_secs_f64(at);
            File::options().write(true).open(&tmp)?.set_modified(when)?;
        }
        File::open(&tmp)?.sync_all()?;
        staged.push((f, tmp, sha));
    }

    let folder = item.files.first().map(|f| f.folder.as_str()).unwrap_or("");
    let out = if folder.is_empty() { dest.to_path_buf() } else { dest.join(safe(folder)?) };
    fs::create_dir_all(&out)?;
    for n in 1..10_000 {
        let targets: Vec<PathBuf> = staged.iter().map(|(f, _, _)| out.join(numbered(&f.name, n))).collect();
        let Some(present) = fits(&staged, &targets)? else { continue };
        let mut receipts = Vec::new();
        for (((f, tmp, sha), path), existed) in staged.iter().zip(targets).zip(present) {
            if !existed {
                place(tmp, &path)?;
            }
            receipts.push(Receipt {
                phone: phone_id.clone(),
                file: f.id.clone(),
                path,
                size: f.size,
                sha256: sha.clone(),
                existed,
            });
        }
        return Ok(receipts);
    }
    Err(Error::Refused(format!("Too many files named {} in that folder.", item.files[0].name)))
}

/// Proves that copies already on a drive match the phone, without adding new
/// ones. Each part is downloaded to `scratch`, compared in full, and discarded.
/// `candidates` gives the drive files that `matching` found for a phone file.
/// `None` means a part has no identical copy, so the photo needs `copy_item`.
pub fn prove_item(
    phone: &dyn Phone,
    item: &Item,
    scratch: &Path,
    candidates: impl Fn(&PhoneFile) -> Vec<PathBuf>,
) -> Result<Option<Vec<Receipt>>> {
    // Cheap test first: no download unless every part has a file of its size.
    let mut plan = Vec::new();
    for f in &item.files {
        let same_size = |p: &PathBuf| fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && m.len() == f.size);
        let paths: Vec<PathBuf> = candidates(f).into_iter().filter(same_size).collect();
        if paths.is_empty() {
            return Ok(None);
        }
        plan.push((f, paths));
    }
    check_space(std::slice::from_ref(item), scratch)?;
    let phone_id = phone.info()?.id;
    let mut receipts = Vec::new();
    for (f, paths) in plan {
        let work = WorkDir::new(scratch)?;
        let (_, sha256) = fetch(phone, f, &work.0.join("0"))?;
        let Some(path) = paths.into_iter().find(|p| full_file(p).is_ok_and(|h| h == sha256)) else {
            return Ok(None);
        };
        receipts.push(Receipt { phone: phone_id.clone(), file: f.id.clone(), path, size: f.size, sha256, existed: true });
    }
    Ok(Some(receipts))
}

/// Downloads one file into a new folder `dir`. Returns its path and full hash.
fn fetch(phone: &dyn Phone, f: &PhoneFile, dir: &Path) -> Result<(PathBuf, String)> {
    let tmp = dir.join(safe(&f.name)?);
    fs::create_dir(dir)?;
    phone.download(&f.id, dir, &f.name)?;
    let sha = check(phone, f, &tmp)?;
    Ok((tmp, sha))
}

/// For each target: is the same file there already? `None` if another file holds a name.
fn fits(staged: &[(&PhoneFile, PathBuf, String)], targets: &[PathBuf]) -> Result<Option<Vec<bool>>> {
    let mut present = Vec::new();
    for ((f, _, sha), path) in staged.iter().zip(targets) {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => present.push(false),
            Err(e) => return Err(e.into()),
            Ok(m) if m.is_file() && m.len() == f.size && full_file(path)? == *sha => present.push(true),
            Ok(_) => return Ok(None),
        }
    }
    Ok(Some(present))
}

/// The downloaded file must match what the phone reports and what the cable reads back.
fn check(phone: &dyn Phone, f: &PhoneFile, tmp: &Path) -> Result<String> {
    let got = fs::metadata(tmp)?.len();
    if got != f.size {
        return Err(Error::Device(format!("{} arrived as {got} bytes, expected {}", f.name, f.size)));
    }
    if quick_file(tmp)? != quick_phone(phone, f)? {
        return Err(Error::Device(format!("{} changed while copying", f.name)));
    }
    full_file(tmp)
}

/// Claims the name first, so a file that appears meanwhile is never replaced.
/// Works on exFAT, which has no hard links or exclusive rename.
fn place(tmp: &Path, path: &Path) -> Result<()> {
    OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Err(e) = fs::rename(tmp, path) {
        let _ = fs::remove_file(path);
        return Err(e.into());
    }
    Ok(())
}

fn numbered(name: &str, n: u32) -> String {
    if n == 1 {
        return name.to_string();
    }
    match split_name(name) {
        (stem, ext) if ext.is_empty() => format!("{stem} ({n})"),
        (stem, ext) => format!("{stem} ({n}).{}", &name[name.len() - ext.len()..]),
    }
}

/// Names come from the phone, so they must not leave the destination.
fn safe(name: &str) -> Result<&str> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        return Err(Error::Refused(format!("The iPhone sent an unusable name: {name:?}")));
    }
    Ok(name)
}

/// On the destination drive, so the last step is a rename. Removed on drop.
struct WorkDir(PathBuf);

impl WorkDir {
    fn new(dest: &Path) -> Result<Self> {
        for n in 0..1000 {
            let p = dest.join(format!(".lumen-copy-{}-{n}", std::process::id()));
            match fs::create_dir(&p) {
                Ok(()) => return Ok(Self(p)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(Error::Refused("Could not create a working folder on the drive.".into()))
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
pub fn free_bytes(path: &Path) -> Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| Error::Refused("That folder path can't be used.".into()))?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(s.f_bavail as u64 * s.f_frsize as u64)
}

#[cfg(not(unix))]
pub fn free_bytes(_: &Path) -> Result<u64> {
    Ok(u64::MAX)
}
