use lumen_phone::copy::{check_space, copy_item};
use lumen_phone::folder::FolderPhone;
use lumen_phone::hash::quick_file;
use lumen_phone::items::{group, Item};
use lumen_phone::matching::{DriveFile, DriveIndex, Match};
use lumen_phone::remove::remove_copied;
use lumen_phone::{Error, Phone, PhoneFile, PhoneInfo, Result};
use std::fs;
use std::path::Path;
use tempfile::{tempdir, TempDir};

fn phone(files: &[(&str, &[u8])]) -> (TempDir, FolderPhone) {
    let dir = tempdir().unwrap();
    for (rel, data) in files {
        let p = dir.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }
    let phone = FolderPhone::new(dir.path());
    (dir, phone)
}

fn items(p: &dyn Phone) -> Vec<Item> {
    group(&p.files().unwrap())
}

const LIVE: &[(&str, &[u8])] = &[("100APPLE/IMG_0001.HEIC", b"still"), ("100APPLE/IMG_0001.MOV", b"clip")];

#[test]
fn live_photo_and_edit_are_one_item() {
    let (_d, p) = phone(&[
        ("100APPLE/IMG_0001.HEIC", b"a"),
        ("100APPLE/IMG_0001.MOV", b"b"),
        ("100APPLE/IMG_E0001.JPG", b"c"),
        ("100APPLE/IMG_0001.AAE", b"d"),
        ("100APPLE/IMG_0002.MOV", b"e"),
        ("101APPLE/IMG_0001.HEIC", b"f"),
    ]);
    let mut got = items(&p);
    got.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(got.len(), 3);
    assert_eq!(got[0].id, "100APPLE/IMG_0001.HEIC");
    assert_eq!(got[0].files.len(), 4);
    assert!(got[0].live && got[0].edited);
    assert!(!got[1].live);
}

#[test]
fn copy_keeps_contents_and_date_and_reuses_on_retry() {
    let (_d, p) = phone(LIVE);
    let dest = tempdir().unwrap();
    let item = &items(&p)[0];
    let first = copy_item(&p, item, dest.path()).unwrap();
    assert_eq!(fs::read(dest.path().join("100APPLE/IMG_0001.HEIC")).unwrap(), b"still");
    let taken = first[0].path.metadata().unwrap().modified().unwrap();
    assert_eq!(taken.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64(), item.taken.unwrap());
    let again = copy_item(&p, item, dest.path()).unwrap();
    assert!(again.iter().all(|r| r.existed));
    assert_eq!(fs::read_dir(dest.path().join("100APPLE")).unwrap().count(), 2);
    // No working folder left behind.
    assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 1);
}

#[test]
fn copy_never_overwrites_and_keeps_live_names_together() {
    let (_d, p) = phone(LIVE);
    let dest = tempdir().unwrap();
    fs::create_dir(dest.path().join("100APPLE")).unwrap();
    fs::write(dest.path().join("100APPLE/IMG_0001.MOV"), b"someone else").unwrap();
    let got = copy_item(&p, &items(&p)[0], dest.path()).unwrap();
    assert_eq!(fs::read(dest.path().join("100APPLE/IMG_0001.MOV")).unwrap(), b"someone else");
    assert!(got[0].path.ends_with("IMG_0001 (2).HEIC"));
    assert!(got[1].path.ends_with("IMG_0001 (2).MOV"));
}

#[test]
fn space_is_checked_before_copying() {
    let (_d, p) = phone(LIVE);
    let mut all = items(&p);
    all[0].size = u64::MAX / 2;
    assert!(matches!(check_space(&all, tempdir().unwrap().path()), Err(Error::NoSpace { .. })));
}

#[test]
fn delete_needs_a_checked_copy_of_every_part() {
    let (_d, p) = phone(LIVE);
    let dest = tempdir().unwrap();
    let all = items(&p);
    let receipts = copy_item(&p, &all[0], dest.path()).unwrap();

    let none = remove_copied(&p, &all, &[]).unwrap();
    assert_eq!((none.deleted.len(), none.kept.len()), (0, 2));
    let half = remove_copied(&p, &all, &receipts[..1]).unwrap();
    assert!(half.deleted.is_empty());
    let mut other = receipts.clone();
    other.iter_mut().for_each(|r| r.phone = "another phone".into());
    assert!(remove_copied(&p, &all, &other).unwrap().deleted.is_empty());
    assert_eq!(p.files().unwrap().len(), 2);

    assert_eq!(remove_copied(&p, &all, &receipts).unwrap().deleted.len(), 2);
    assert!(p.files().unwrap().is_empty());
}

#[test]
fn delete_refuses_when_either_side_changed() {
    let (d, p) = phone(LIVE);
    let dest = tempdir().unwrap();
    let all = items(&p);
    let receipts = copy_item(&p, &all[0], dest.path()).unwrap();

    fs::write(&receipts[1].path, b"cl!p").unwrap();
    assert!(remove_copied(&p, &all, &receipts).unwrap().deleted.is_empty());
    fs::write(&receipts[1].path, b"clip").unwrap();
    // Same name and size, different photo.
    fs::write(d.path().join("100APPLE/IMG_0001.HEIC"), b"STILL").unwrap();
    assert!(remove_copied(&p, &all, &receipts).unwrap().deleted.is_empty());
    assert_eq!(p.files().unwrap().len(), 2);
}

#[test]
fn delete_refuses_with_icloud_photos_or_lock() {
    let (_d, mut p) = phone(LIVE);
    let dest = tempdir().unwrap();
    let all = items(&p);
    let receipts = copy_item(&p, &all[0], dest.path()).unwrap();
    p.info.icloud_photos = true;
    assert!(matches!(remove_copied(&p, &all, &receipts), Err(Error::Refused(_))));
    p.info.icloud_photos = false;
    p.info.locked = true;
    assert!(matches!(remove_copied(&p, &all, &receipts), Err(Error::Locked)));
    assert_eq!(p.files().unwrap().len(), 2);
}

/// Misbehaves the way a flaky cable or phone could.
struct Flaky {
    inner: FolderPhone,
    truncate: bool,
}

impl Phone for Flaky {
    fn info(&self) -> Result<PhoneInfo> {
        self.inner.info()
    }
    fn files(&self) -> Result<Vec<PhoneFile>> {
        self.inner.files()
    }
    fn thumbnail(&self, id: &str, n: u32) -> Result<Vec<u8>> {
        self.inner.thumbnail(id, n)
    }
    fn read(&self, id: &str, off: u64, len: u64) -> Result<Vec<u8>> {
        self.inner.read(id, off, len)
    }
    fn download(&self, id: &str, dir: &Path, name: &str) -> Result<()> {
        self.inner.download(id, dir, name)?;
        if self.truncate {
            fs::write(dir.join(name), b"x")?;
        }
        Ok(())
    }
    fn delete(&self, ids: &[String]) -> Result<Vec<String>> {
        self.inner.delete(&ids[..1])
    }
}

#[test]
fn bad_download_leaves_nothing_behind() {
    let (_d, inner) = phone(LIVE);
    let p = Flaky { inner, truncate: true };
    let dest = tempdir().unwrap();
    assert!(copy_item(&p, &items(&p)[0], dest.path()).is_err());
    assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 0);
}

#[test]
fn only_confirmed_deletions_are_reported() {
    let (_d, inner) = phone(LIVE);
    let p = Flaky { inner, truncate: false };
    let dest = tempdir().unwrap();
    let all = items(&p);
    let receipts = copy_item(&p, &all[0], dest.path()).unwrap();
    let got = remove_copied(&p, &all, &receipts).unwrap();
    assert_eq!((got.deleted.len(), got.kept.len()), (1, 1));
}

#[test]
fn matches_drive_copies() {
    let big = vec![7u8; 300_000];
    let (d, p) = phone(&[("100APPLE/IMG_0001.HEIC", &big), ("100APPLE/IMG_0002.HEIC", b"two"), ("100APPLE/IMG_0003.HEIC", b"three")]);
    let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_785_593_002); // 2026-08-01T14:03:22Z
    fs::File::options().write(true).open(d.path().join("100APPLE/IMG_0002.HEIC")).unwrap().set_modified(when).unwrap();
    let row = |id, name: &str, size, quick, taken: Option<&str>| DriveFile {
        id,
        name: name.into(),
        size,
        quick,
        taken: taken.map(Into::into),
    };
    let index = DriveIndex::new(vec![
        row(1, "renamed.heic", 300_000, Some(quick_file(&d.path().join("100APPLE/IMG_0001.HEIC")).unwrap()), None),
        // Seven hours behind UTC, converted to JPEG on import.
        row(2, "IMG_0002.JPG", 99, None, Some("2026-08-01T07:03:22")),
        // Same number, another year.
        row(3, "IMG_0003.JPG", 99, None, Some("2019-08-01T07:03:22")),
    ]);
    let files = p.files().unwrap();
    assert_eq!(index.find(&p, &files[0]).unwrap(), Match::OnDrive(vec![1]));
    assert_eq!(index.find(&p, &files[1]).unwrap(), Match::LooksAlike(vec![2]));
    assert_eq!(index.find(&p, &files[2]).unwrap(), Match::PhoneOnly);
}
