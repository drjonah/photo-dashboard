use lumen_phone::copy::{check_space, copy_item, prove_item};
use lumen_phone::folder::FolderPhone;
use lumen_phone::hash::quick_file;
use lumen_phone::items::{group, Item};
use lumen_phone::jobs::{copy_all, match_all};
use lumen_phone::matching::{DriveFile, DriveIndex, Match};
use lumen_phone::receipts::Receipts;
use lumen_phone::remove::remove_copied;
use lumen_phone::{Error, Phone, PhoneFile, PhoneInfo, Result};
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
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
    // The same name, size and moment need nothing read over the cable, hashed or not.
    let index = DriveIndex::new(vec![row(4, "IMG_0002.HEIC", 3, None, Some("2026-08-01T07:03:22"))]);
    assert_eq!(index.find(&p, &files[1]).unwrap(), Match::OnDrive(vec![4]));
}

#[test]
fn unplugging_keeps_finished_copies() {
    struct Pulled(FolderPhone, std::cell::Cell<u32>);
    impl Phone for Pulled {
        fn info(&self) -> Result<PhoneInfo> {
            self.0.info()
        }
        fn files(&self) -> Result<Vec<PhoneFile>> {
            self.0.files()
        }
        fn thumbnail(&self, id: &str, n: u32) -> Result<Vec<u8>> {
            self.0.thumbnail(id, n)
        }
        fn read(&self, id: &str, off: u64, len: u64) -> Result<Vec<u8>> {
            self.0.read(id, off, len)
        }
        fn download(&self, id: &str, dir: &Path, name: &str) -> Result<()> {
            self.1.set(self.1.get() + 1);
            if self.1.get() > 1 {
                return Err(Error::Unplugged);
            }
            self.0.download(id, dir, name)
        }
        fn delete(&self, _: &[String]) -> Result<Vec<String>> {
            unreachable!()
        }
    }
    let (_d, inner) = phone(&[("100APPLE/A.JPG", b"a"), ("100APPLE/B.JPG", b"b"), ("100APPLE/C.JPG", b"c")]);
    let p = Pulled(inner, Default::default());
    let dest = tempdir().unwrap();
    let mut done = Vec::new();
    let got = copy_all(&p, &items(&p), dest.path(), &AtomicBool::new(false), |i, r| done.push((i.id.clone(), r.len())));
    assert_eq!(got.receipts.len(), 1);
    assert!(got.receipts[0].path.is_file());
    assert!(matches!(got.stopped, Some(Error::Unplugged)));
    assert_eq!(done, [("100APPLE/A.JPG".to_string(), 1)]);
}

#[test]
fn one_bad_photo_does_not_end_the_copy_and_stop_does() {
    let (_d, inner) = phone(&[("100APPLE/A.JPG", b"aa"), ("100APPLE/B.JPG", b"x")]);
    // Truncating to "x" ruins A and leaves B intact.
    let p = Flaky { inner, truncate: true };
    let dest = tempdir().unwrap();
    let got = copy_all(&p, &items(&p), dest.path(), &AtomicBool::new(false), |_, _| {});
    assert_eq!((got.receipts.len(), got.failed.len()), (1, 1));
    assert!(got.stopped.is_none());
    let none = copy_all(&p, &items(&p), dest.path(), &AtomicBool::new(true), |_, _| panic!("stopped"));
    assert!(none.receipts.is_empty());
}

#[test]
fn live_photo_is_on_a_drive_only_with_its_clip() {
    let (d, p) = phone(LIVE);
    let row = |id, name: &str| {
        let path = d.path().join("100APPLE").join(name);
        DriveFile {
            id,
            name: name.into(),
            size: path.metadata().unwrap().len(),
            quick: Some(quick_file(&path).unwrap()),
            taken: None,
        }
    };
    let find = |rows| {
        let mut got = Vec::new();
        match_all(&p, &items(&p), &DriveIndex::new(rows), &AtomicBool::new(false), |_, m| got.push(m)).unwrap();
        got
    };
    assert_eq!(find(vec![row(1, "IMG_0001.HEIC")]), [Match::PhoneOnly]);
    assert_eq!(find(vec![row(1, "IMG_0001.HEIC"), row(2, "IMG_0001.MOV")]), [Match::OnDrive(vec![1, 2])]);
}

#[test]
fn photos_already_on_a_drive_can_be_cleared_without_a_second_copy() {
    let (_d, p) = phone(LIVE);
    let drive = tempdir().unwrap();
    let scratch = tempdir().unwrap();
    let all = items(&p);
    fs::write(drive.path().join("old.heic"), b"still").unwrap();
    fs::write(drive.path().join("old.mov"), b"clop").unwrap();
    let find = |f: &PhoneFile| vec![drive.path().join(if f.name.ends_with("MOV") { "old.mov" } else { "old.heic" })];

    // The clip has the right size but not the same contents.
    assert!(prove_item(&p, &all[0], scratch.path(), find).unwrap().is_none());
    fs::write(drive.path().join("old.mov"), b"clip").unwrap();
    let receipts = prove_item(&p, &all[0], scratch.path(), find).unwrap().unwrap();
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
    assert_eq!(fs::read_dir(drive.path()).unwrap().count(), 2);
    assert_eq!(remove_copied(&p, &all, &receipts).unwrap().deleted.len(), 2);
}

#[test]
fn receipts_survive_a_restart_and_a_torn_line() {
    let (_d, p) = phone(LIVE);
    let dest = tempdir().unwrap();
    let all = items(&p);
    let made = copy_item(&p, &all[0], dest.path()).unwrap();
    let file = dest.path().join("receipts.jsonl");
    Receipts::open(&file).unwrap().add(&made[..1]).unwrap();
    let mut torn = fs::read(&file).unwrap();
    torn.extend(b"{\"phone\":\"sam");
    fs::write(&file, torn).unwrap();
    Receipts::open(&file).unwrap().add(&made[1..]).unwrap();

    let ids = all[0].files.iter().map(|f| f.id.as_str());
    let kept = Receipts::open(&file).unwrap();
    assert_eq!(kept.get("sample", ids.clone()), made);
    assert!(kept.get("another phone", ids).is_empty());
}
