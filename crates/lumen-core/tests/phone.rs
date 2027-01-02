//! The phone as the app uses it, against a folder that stands in for one. No real phone is touched.

use lumen_core::engine::Engine;
use lumen_phone::folder::FolderPhone;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

fn put(path: &Path, data: &[u8], at: u64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
    fs::File::options().write(true).open(path).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(at)).unwrap();
}

fn until<T>(mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(t) = f() {
            return t;
        }
        assert!(Instant::now() < end, "took too long");
        std::thread::sleep(Duration::from_millis(20));
    }
}

struct Fx {
    _tmp: tempfile::TempDir,
    drive: PathBuf,
    phone: PathBuf,
    source: i64,
    engine: Engine,
}

const T: u64 = 1_700_000_000;

/// On the phone: a photo that is on the drive under another name, a Live Photo, and a new photo.
fn fx() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let (drive, phone) = (tmp.path().join("Drive"), tmp.path().join("phone"));
    put(&drive.join("old/renamed.jpg"), b"already here", T);
    put(&phone.join("100APPLE/IMG_0001.JPG"), b"already here", T);
    put(&phone.join("100APPLE/IMG_0002.HEIC"), b"still", T + 60);
    put(&phone.join("100APPLE/IMG_0002.MOV"), b"clip", T + 60);
    put(&phone.join("100APPLE/IMG_0003.JPG"), b"brand new", T + 120);
    let engine = Engine::open(tmp.path().join("home")).unwrap();
    let source = engine.add_drive(&drive, None).unwrap()["id"].as_i64().unwrap();
    let fx = Fx { _tmp: tmp, drive, phone, source, engine };
    fx.engine.scan(source).unwrap();
    fx.idle();
    fx.engine.pretend_phone(FolderPhone::new(&fx.phone));
    fx.engine.phone_open().unwrap();
    fx.settled();
    fx
}

impl Fx {
    fn idle(&self) {
        until(|| (!self.engine.scanning()).then_some(()));
    }

    /// Until every photo was compared with the drives.
    fn settled(&self) {
        until(|| {
            let p = self.engine.pulse().unwrap()["phone"].clone();
            (p["stage"] == "ready" && p["left"] == 0).then_some(())
        });
    }

    fn ids(&self, show: &str) -> Vec<i64> {
        let g = self.engine.phone_grid(show, "all", "new").unwrap();
        g["ids"].as_array().unwrap().iter().map(|i| i.as_i64().unwrap()).collect()
    }

    fn names(&self, show: &str) -> Vec<String> {
        self.ids(show).iter().map(|id| self.engine.phone_item(*id).unwrap()["name"].as_str().unwrap().to_string()).collect()
    }

    fn copy(&self, ids: &[i64]) -> Value {
        let out = self.engine.phone_copy(ids, &self.engine.phone_folder(self.source).unwrap()).unwrap();
        self.idle();
        out
    }
}

#[test]
fn shows_what_is_only_on_the_phone() {
    let fx = fx();
    assert_eq!(fx.names("all"), ["IMG_0003.JPG", "IMG_0002.HEIC", "IMG_0001.JPG"]);
    assert_eq!(fx.names("drive"), ["IMG_0001.JPG"]);
    assert_eq!(fx.names("only"), ["IMG_0003.JPG", "IMG_0002.HEIC"]);
    assert!(fx.ids("all").iter().all(|id| *id < 0), "never mistaken for photos in the library");
    let on = fx.engine.phone_item(fx.ids("drive")[0]).unwrap();
    assert_eq!(on["copies"][0]["rel"], "old/renamed.jpg");
    // Reading the phone again gives the same numbers.
    let before = fx.ids("all");
    fx.engine.unplug_phone();
    assert!(fx.engine.pulse().unwrap()["phone"].is_null());
    assert!(fx.engine.phone_grid("all", "all", "new").is_err());
    fx.engine.pretend_phone(FolderPhone::new(&fx.phone));
    fx.engine.phone_open().unwrap();
    fx.settled();
    assert_eq!(fx.ids("all"), before);
}

#[test]
fn copies_join_the_library_and_then_the_phone_can_be_cleared() {
    let fx = fx();
    let out = fx.copy(&fx.ids("only"));
    assert_eq!((out["copied"].as_i64(), out["held_count"].as_i64()), (Some(2), Some(0)));
    assert_eq!(fs::read(fx.drive.join("From iPhone/100APPLE/IMG_0002.MOV")).unwrap(), b"clip");
    // Four, as a clip that isn't a real video has no length, and the library shows it on its own.
    assert_eq!(fx.engine.state().unwrap()["library"], 4);
    fx.ids("all");
    fx.settled();
    assert_eq!(fx.ids("drive").len(), 3);

    let all = fx.ids("all");
    assert!(fx.engine.phone_delete(&all, 2).is_err(), "the number that was shown must be right");
    let out = fx.engine.phone_delete(&all, 3).unwrap();
    assert_eq!((out["deleted"].as_i64(), out["held_count"].as_i64()), (Some(3), Some(0)));
    assert!(fx.ids("all").is_empty());
    assert_eq!(fs::read_dir(fx.phone.join("100APPLE")).unwrap().count(), 0);
    let log = fx.engine.log(100).unwrap();
    let count = |what: &str| log.as_array().unwrap().iter().filter(|r| r["action"] == what).count();
    assert_eq!((count("Copied from iPhone"), count("Deleted from iPhone")), (2, 3));
}

#[test]
fn nothing_without_an_identical_copy_is_deleted() {
    let fx = fx();
    let out = fx.engine.phone_delete(&fx.ids("all"), 3).unwrap();
    assert_eq!((out["deleted"].as_i64(), out["held_count"].as_i64()), (Some(1), Some(2)));
    assert!(!fx.phone.join("100APPLE/IMG_0001.JPG").exists());
    assert!(fx.phone.join("100APPLE/IMG_0002.MOV").exists() && fx.phone.join("100APPLE/IMG_0003.JPG").exists());

    // A copy that was changed or removed after it was made doesn't count either.
    fx.copy(&fx.ids("only"));
    let made = fx.drive.join("From iPhone/100APPLE");
    fs::write(made.join("IMG_0002.HEIC"), b"STILL").unwrap();
    fs::remove_file(made.join("IMG_0003.JPG")).unwrap();
    let out = fx.engine.phone_delete(&fx.ids("all"), 2).unwrap();
    assert_eq!((out["deleted"].as_i64(), out["held_count"].as_i64()), (Some(0), Some(2)));
    assert!(fx.phone.join("100APPLE/IMG_0002.MOV").exists() && fx.phone.join("100APPLE/IMG_0003.JPG").exists());
}

#[test]
fn a_picked_folder_is_never_removed_and_a_locked_phone_says_so() {
    let fx = fx();
    let empty = fx._tmp.path().join("picked");
    fs::create_dir(&empty).unwrap();
    for e in fs::read_dir(fx.phone.join("100APPLE")).unwrap().flatten() {
        fs::remove_file(e.path()).unwrap();
    }
    let out = fx.engine.phone_copy(&fx.ids("only"), &empty).unwrap();
    assert_eq!((out["copied"].as_i64(), out["held_count"].as_i64()), (Some(0), Some(2)));
    assert!(empty.is_dir());

    fx.engine.unplug_phone();
    fx.engine.pulse().unwrap();
    let mut phone = FolderPhone::new(&fx.phone);
    phone.info.locked = true;
    fx.engine.pretend_phone(phone);
    fx.engine.phone_open().unwrap();
    let why = until(|| fx.engine.pulse().unwrap()["phone"]["why"].as_str().map(str::to_string));
    assert!(why.contains("Unlock"), "{why}");
}

#[test]
fn a_phone_that_syncs_with_icloud_is_left_alone() {
    let fx = fx();
    fx.engine.unplug_phone();
    fx.engine.pulse().unwrap();
    let mut phone = FolderPhone::new(&fx.phone);
    phone.info.icloud_photos = true;
    fx.engine.pretend_phone(phone);
    fx.engine.phone_open().unwrap();
    fx.settled();
    assert_eq!(fx.engine.phone_grid("all", "all", "new").unwrap()["can_delete"], false);
    let why = fx.engine.phone_delete(&fx.ids("drive"), 1).unwrap_err().to_string();
    assert!(why.contains("iCloud"), "{why}");
    assert!(fx.phone.join("100APPLE/IMG_0001.JPG").exists());
}
