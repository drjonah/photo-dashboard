//! An iPhone on a cable, next to the drives: what is on it, what is already on a drive, copying
//! from it and clearing it. `lumen-phone` does the talking; this keeps track and shows it.
//!
//! A photo is only deleted from the phone after every part of it was matched in full with a copy.

use lumen_phone::copy::{check_space, prove_item, Receipt};
use lumen_phone::folder::FolderPhone;
use lumen_phone::hash::quick_phone;
use lumen_phone::items::{group, Item};
use lumen_phone::jobs::{copy_all, match_all};
use lumen_phone::matching::{DriveFile, DriveIndex, Match};
use lumen_phone::receipts::Receipts;
use lumen_phone::remove::remove_copied;
use lumen_phone::{Error as PhoneError, Phone, PhoneFile, PhoneInfo};
use parking_lot::{Mutex, RwLock};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::browse;
use crate::decode::{decode_rgb, shown_size, video_frame};
use crate::drives;
use crate::engine::Engine;
use crate::error::{Error, Result};
use crate::{mover, mp4};

/// The folder that photos from a phone go to on a drive.
pub const FOLDER: &str = "From iPhone";
/// Deleted in groups, so that stopping or unplugging loses track of as little as possible.
const BATCH: usize = 200;
/// Where originals are kept while they are looked at. Emptied when the app or a phone is opened.
pub(crate) const OPENED: &str = "phone-open";
/// How many of them are kept, newest first.
const KEEP_OPEN: usize = 8;

impl From<PhoneError> for Error {
    fn from(e: PhoneError) -> Self {
        Error::msg(e.to_string())
    }
}

/// Where phones come from.
enum Source {
    Pretend(FolderPhone),
    #[cfg(target_os = "macos")]
    Cable(lumen_phone::mac::Phones),
}

impl Source {
    fn first(&self) -> Option<PhoneInfo> {
        match self {
            Self::Pretend(p) => p.info().ok(),
            #[cfg(target_os = "macos")]
            Self::Cable(p) => p.list().ok()?.into_iter().next(),
        }
    }

    fn open(&self, id: &str) -> lumen_phone::Result<Device> {
        let _ = id;
        match self {
            Self::Pretend(p) if p.info.locked => Err(PhoneError::Locked),
            Self::Pretend(p) => Ok(Box::new(p.clone())),
            #[cfg(target_os = "macos")]
            Self::Cable(p) => Ok(Box::new(p.open(id, Duration::from_secs(300))?)),
        }
    }
}

type Device = Box<dyn Phone + Send + Sync>;

/// The phone that is plugged in, and what was read from it.
#[derive(Default)]
pub struct Desk {
    source: Mutex<Option<Arc<Source>>>,
    session: Mutex<Option<Arc<Session>>>,
    /// Goes up when anything about the phone's photos changes.
    rev: AtomicU64,
}

struct Session {
    phone: String,
    stage: Mutex<Stage>,
    /// Unplugged or replaced. Work in the background ends.
    over: AtomicBool,
}

enum Stage {
    Reading,
    Ready(Arc<Roll>),
    Failed(String),
}

/// Everything on one phone.
struct Roll {
    device: Device,
    info: PhoneInfo,
    shots: RwLock<Vec<Shot>>,
    receipts: Mutex<Receipts>,
    /// What the library looked like when the shots were last compared with it.
    compared: Mutex<(u64, (i64, i64))>,
    comparing: AtomicBool,
    /// One original at a time is fetched for the viewer.
    fetching: Mutex<()>,
}

#[derive(Clone)]
struct Shot {
    /// Below zero, so that it is never mistaken for a photo in the library.
    id: i64,
    item: Item,
    /// The name of its pictures in the thumbnail cache.
    key: String,
    /// None until it was compared with the drives.
    on: Option<Match>,
}

impl Shot {
    /// The same photo has the same number each time, so a picture is never shown for another one.
    fn new(phone: &str, item: Item) -> Self {
        let f = &item.files[0];
        let hash = Sha256::digest(format!("{phone}\n{}\n{}\n{:?}", f.id, f.size, f.taken));
        let n = hash[..6].iter().fold(0i64, |n, b| n << 8 | i64::from(*b));
        Self { id: -n - 1, key: hex::encode(hash), item, on: None }
    }

    fn day(&self) -> String {
        self.item.taken.and_then(local).map(|t| t.format("%Y-%m-%d").to_string()).unwrap_or_default()
    }

    fn place(&self) -> &'static str {
        match self.on {
            None => "checking",
            Some(Match::OnDrive(_)) => "drive",
            Some(Match::LooksAlike(_)) => "alike",
            Some(Match::PhoneOnly) => "only",
        }
    }
}

fn local(at: f64) -> Option<chrono::NaiveDateTime> {
    Some(chrono::DateTime::from_timestamp(at as i64, 0)?.with_timezone(&chrono::Local).naive_local())
}

impl Desk {
    /// Shown with every pulse, so this asks the phone for nothing.
    pub(crate) fn status(&self) -> Value {
        let source = self.source.lock().clone();
        let info = source.and_then(|s| s.first());
        let mut session = self.session.lock();
        if session.as_ref().is_some_and(|s| info.as_ref().is_none_or(|i| i.id != s.phone)) {
            self.close(&mut session);
        }
        let Some(info) = info else { return Value::Null };
        let mut out = json!({
            "name": info.name, "locked": info.locked, "stage": "found", "rev": self.rev.load(Ordering::SeqCst),
            "count": Value::Null, "left": 0, "why": Value::Null,
        });
        if let Some(s) = session.as_ref() {
            match &*s.stage.lock() {
                Stage::Reading => out["stage"] = json!("reading"),
                Stage::Failed(why) => {
                    out["stage"] = json!("failed");
                    out["why"] = json!(why);
                }
                Stage::Ready(roll) => {
                    let shots = roll.shots.read();
                    out["stage"] = json!("ready");
                    out["count"] = json!(shots.len());
                    out["left"] = json!(shots.iter().filter(|s| s.on.is_none()).count());
                }
            }
        }
        out
    }

    fn close(&self, session: &mut Option<Arc<Session>>) {
        if let Some(old) = session.take() {
            old.over.store(true, Ordering::SeqCst);
        }
        self.changed();
    }

    fn changed(&self) {
        self.rev.fetch_add(1, Ordering::SeqCst);
    }

    fn set(&self, source: Option<Source>) {
        *self.source.lock() = source.map(Arc::new);
        self.changed();
    }

    fn roll(&self) -> Result<(Arc<Session>, Arc<Roll>)> {
        let session = self.session.lock().clone().ok_or_else(|| Error::msg("No iPhone is open. Plug it in and unlock it."))?;
        let roll = match &*session.stage.lock() {
            Stage::Ready(roll) => roll.clone(),
            Stage::Reading => return Err(Error::msg("The iPhone is still being read.")),
            Stage::Failed(why) => return Err(Error::msg(why.clone())),
        };
        Ok((session, roll))
    }
}

impl Roll {
    fn find(&self, id: i64) -> Result<Shot> {
        let shots = self.shots.read();
        shots.iter().find(|s| s.id == id).cloned().ok_or_else(|| PhoneError::Missing.into())
    }

    /// The chosen photos, in the order they are shown.
    fn pick(&self, ids: &[i64]) -> Vec<Shot> {
        let want: HashSet<i64> = ids.iter().copied().collect();
        self.shots.read().iter().filter(|s| want.contains(&s.id)).cloned().collect()
    }

    /// Checked copies made earlier that are still where they were put.
    fn proof(&self, item: &Item) -> Option<Vec<Receipt>> {
        let got = self.receipts.lock().get(&self.info.id, item.files.iter().map(|f| f.id.as_str()));
        let whole = got.len() == item.files.len()
            && got.iter().zip(&item.files).all(|(r, f)| r.size == f.size && fs::metadata(&r.path).is_ok_and(|m| m.len() == f.size));
        whole.then_some(got)
    }
}

impl Engine {
    /// Use a folder as if it were a phone.
    pub fn pretend_phone(&self, mut phone: FolderPhone) {
        phone.preview = |path, px| {
            let img = decode_rgb(path, px).or_else(|| video_frame(path, px)).ok_or(PhoneError::Missing)?;
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
                .encode(&img.pixels, img.width, img.height, image::ExtendedColorType::Rgb8)
                .map_err(|e| PhoneError::Device(e.to_string()))?;
            Ok(out)
        };
        phone.measure = |path| match mp4::read(path) {
            Some(v) => (v.width.unwrap_or(0) as u32, v.height.unwrap_or(0) as u32, v.duration.unwrap_or(0.0)),
            None => shown_size(path).map_or((0, 0, 0.0), |(w, h)| (w as u32, h as u32, 0.0)),
        };
        self.phone.set(Some(Source::Pretend(phone)));
    }

    pub fn unplug_phone(&self) {
        self.phone.set(None);
    }

    /// Watch the cable for real phones. Waits for the app's main thread to be running.
    #[cfg(target_os = "macos")]
    pub fn watch_phones(&self) -> Result<()> {
        self.phone.set(Some(Source::Cable(lumen_phone::mac::Phones::start()?)));
        Ok(())
    }

    /// Start reading the phone. Does nothing if that is going on, or done.
    pub fn phone_open(&self) -> Result<()> {
        let source = self.phone.source.lock().clone();
        let (source, info) = source
            .and_then(|s| s.first().map(|i| (s, i)))
            .ok_or_else(|| Error::msg("No iPhone is plugged in."))?;
        let mut slot = self.phone.session.lock();
        if slot.as_ref().is_some_and(|s| s.phone == info.id && !matches!(*s.stage.lock(), Stage::Failed(_))) {
            return Ok(());
        }
        self.phone.close(&mut slot);
        let session = Arc::new(Session { phone: info.id, stage: Mutex::new(Stage::Reading), over: AtomicBool::new(false) });
        *slot = Some(session.clone());
        drop(slot);
        let e = self.clone();
        std::thread::spawn(move || {
            let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| e.read_phone(&source, &session.phone)))
                .unwrap_or_else(|_| Err(Error::msg("Something went wrong while reading the iPhone.")));
            match read {
                Ok(roll) => {
                    let roll = Arc::new(roll);
                    *session.stage.lock() = Stage::Ready(roll.clone());
                    e.phone.changed();
                    e.compare(&session, &roll);
                }
                Err(why) => *session.stage.lock() = Stage::Failed(why.to_string()),
            }
            e.phone.changed();
        });
        Ok(())
    }

    fn read_phone(&self, source: &Source, id: &str) -> Result<Roll> {
        let _awake = crate::awake::Awake::new("Reading an iPhone");
        let device = source.open(id)?;
        let shots = group(&device.files()?).into_iter().map(|i| Shot::new(id, i)).collect();
        let _ = fs::remove_dir_all(self.opened());
        Ok(Roll {
            info: device.info()?,
            device,
            shots: RwLock::new(shots),
            receipts: Mutex::new(Receipts::open(self.db.home.join("phone-copies.jsonl"))?),
            compared: Default::default(),
            comparing: AtomicBool::new(false),
            fetching: Mutex::new(()),
        })
    }

    /// How many files the library knows by content. Changes when a drive was read or forgotten.
    fn library_mark(&self) -> Result<(i64, i64)> {
        self.db.read(|c| {
            Ok(c.query_row("SELECT COUNT(quick), COALESCE(MAX(id),0) FROM files WHERE state='ok'", [], |r| Ok((r.get(0)?, r.get(1)?)))?)
        })
    }

    /// Find out which of the phone's photos are on a drive.
    fn compare(&self, session: &Session, roll: &Roll) {
        if roll.comparing.swap(true, Ordering::SeqCst) {
            return;
        }
        struct Done<'a>(&'a AtomicBool);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _done = Done(&roll.comparing);
        let Ok(index) = self.library_mark().and_then(|mark| {
            *roll.compared.lock() = (self.db.rev(), mark);
            self.drive_index()
        }) else {
            return;
        };
        let items: Vec<Item> = roll.shots.read().iter().map(|s| s.item.clone()).collect();
        let (copied, rest): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|i| roll.proof(i).is_some());
        let mut found: HashMap<String, Match> = HashMap::new();
        let publish = |found: &mut HashMap<String, Match>| {
            for s in roll.shots.write().iter_mut() {
                if let Some(m) = found.remove(&s.item.id) {
                    // It may have been copied since it was compared.
                    let copied = !matches!(m, Match::OnDrive(_)) && roll.proof(&s.item).is_some();
                    s.on = Some(if copied { Match::OnDrive(vec![]) } else { m });
                }
            }
            found.clear();
            self.phone.changed();
        };
        // A copy made by Lumen counts wherever it was put. Where it is also in the library is a bonus.
        for i in &copied {
            let on = match index.find_item(&*roll.device, i) {
                Ok(Match::OnDrive(ids)) => ids,
                _ => Vec::new(),
            };
            found.insert(i.id.clone(), Match::OnDrive(on));
        }
        let mut told = Instant::now();
        let ended = match_all(&*roll.device, &rest, &index, &session.over, |item, m| {
            found.insert(item.id.clone(), m);
            if told.elapsed() > Duration::from_secs(1) {
                publish(&mut found);
                told = Instant::now();
            }
        });
        publish(&mut found);
        if ended.is_err() {
            // Photos that weren't reached stay "checking", and the next look starts again.
            *roll.compared.lock() = Default::default();
        }
    }

    fn drive_index(&self) -> Result<DriveIndex> {
        self.db.read(|c| {
            let mut stmt = c.prepare("SELECT id, name, size, quick, taken, dated, mtime FROM files WHERE state='ok'")?;
            let rows = stmt.query_map([], |r| {
                let taken = crate::dates::moment(r.get(4)?, r.get::<_, Option<String>>(5)?.as_deref(), r.get(6)?);
                Ok(DriveFile { id: r.get(0)?, name: r.get(1)?, size: r.get::<_, i64>(2)? as u64, quick: r.get(3)?, taken })
            })?;
            Ok(DriveIndex::new(rows.collect::<rusqlite::Result<_>>()?))
        })
    }

    /// The phone's photos in the same form as the library's grid, with how many are where.
    pub fn phone_grid(&self, show: &str, kind: &str, sort: &str) -> Result<Value> {
        let (session, roll) = self.phone.roll()?;
        let (rev, mark) = *roll.compared.lock();
        if rev != self.db.rev() && !self.scanning() && !roll.comparing.load(Ordering::SeqCst) {
            let now = self.library_mark()?;
            if now != mark {
                let (e, session, roll) = (self.clone(), session.clone(), roll.clone());
                std::thread::spawn(move || e.compare(&session, &roll));
            } else {
                roll.compared.lock().0 = self.db.rev();
            }
        }
        let shots = roll.shots.read();
        let mut sums: HashMap<&str, (usize, u64)> = ["only", "alike", "drive", "checking"].map(|k| (k, (0, 0))).into();
        for s in shots.iter() {
            let sum = sums.entry(s.place()).or_default();
            sum.0 += 1;
            sum.1 += s.item.size;
        }
        let mut list: Vec<&Shot> = shots
            .iter()
            .filter(|s| show == "all" || s.place() == show)
            .filter(|s| kind == "all" || s.item.video() == (kind == "video"))
            .collect();
        match sort {
            "old" => list.reverse(),
            "big" => list.sort_by_key(|s| std::cmp::Reverse(s.item.size)),
            _ => {}
        }
        let mut secs = serde_json::Map::new();
        let mut days: Vec<(String, usize, &str)> = Vec::new();
        for s in &list {
            let day = s.day();
            match days.last_mut() {
                Some(last) if last.0 == day => last.1 += 1,
                _ => days.push((day, 1, "")),
            }
            if s.item.video() {
                secs.insert(s.id.to_string(), json!(s.item.files[0].duration.round() as i64));
            }
        }
        let flags = |s: &&Shot| {
            let on = match s.on {
                Some(Match::OnDrive(_)) => 64,
                Some(Match::LooksAlike(_)) => 256,
                Some(Match::PhoneOnly) => 512,
                None => 0,
            };
            i64::from(s.item.video()) | if s.item.live { 2 } else { 0 } | on
        };
        Ok(json!({
            "ids": list.iter().map(|s| s.id).collect::<Vec<_>>(),
            "src": [],
            "sizes": list.iter().map(|s| s.item.size).collect::<Vec<_>>(),
            "ratio": list.iter().map(|s| ratio(&s.item.files[0])).collect::<Vec<_>>(),
            "flags": list.iter().map(flags).collect::<Vec<_>>(),
            "color": vec![""; list.len()],
            "secs": secs,
            "days": days,
            "bytes": list.iter().map(|s| s.item.size).sum::<u64>(),
            "sums": sums.into_iter().map(|(k, (count, bytes))| (k.to_string(), json!({"count": count, "bytes": bytes}))).collect::<serde_json::Map<_, _>>(),
            "can_delete": roll.info.can_delete && !roll.info.icloud_photos,
            "icloud": roll.info.icloud_photos,
        }))
    }

    /// One photo on the phone, and where its copies are.
    pub fn phone_item(&self, id: i64) -> Result<Value> {
        let (_, roll) = self.phone.roll()?;
        let s = roll.find(id)?;
        let f = &s.item.files[0];
        let (ids, alike) = match &s.on {
            Some(Match::OnDrive(ids)) => (ids.clone(), vec![]),
            Some(Match::LooksAlike(ids)) => (vec![], ids.clone()),
            _ => (vec![], vec![]),
        };
        let mut copies = Vec::new();
        let mut seen = HashSet::new();
        for id in ids {
            // A drive that was forgotten a moment ago is no reason to show nothing.
            let Ok((r, path)) = browse::locate(&self.db, id) else { continue };
            let drive = self.source(r.source)?["name"].clone();
            seen.extend(path.clone());
            copies.push(json!({"drive": drive, "rel": r.rel, "connected": path.is_some()}));
        }
        for r in roll.proof(&s.item).unwrap_or_default().iter().filter(|r| !seen.contains(&r.path)) {
            copies.push(json!({"drive": "Copied by Lumen", "rel": r.path, "connected": true}));
        }
        Ok(json!({
            "id": s.id,
            "name": f.name,
            "folder": f.folder,
            "taken": s.item.taken.and_then(local).map(|t| t.format("%Y-%m-%dT%H:%M:%S").to_string()),
            "width": f.width, "height": f.height, "duration": f.duration,
            "size": s.item.size,
            "video": s.item.video(), "live": s.item.live, "edited": s.item.edited,
            "place": s.place(),
            "parts": s.item.files.iter().map(|f| json!({"name": f.name, "size": f.size})).collect::<Vec<_>>(),
            "copies": copies,
            "alike": alike,
        }))
    }

    /// A JPEG of a photo on the phone, kept like any other thumbnail.
    pub fn phone_picture(&self, id: i64, px: u32) -> Result<Option<PathBuf>> {
        let (_, roll) = self.phone.roll()?;
        let s = roll.find(id)?;
        if let Some(p) = self.thumbs.cached(&s.key, px) {
            return Ok(Some(p));
        }
        // A video is too much to fetch for a look. Its small picture will do until it is played.
        if px > 480 && !s.item.video() {
            let path = self.fetch(&roll, &s, &s.item.files[0])?;
            return Ok(self.thumbs.get(&s.key, px, &path, "photo"));
        }
        if let Some(p) = self.thumbs.cached(&s.key, 480) {
            return Ok(Some(p));
        }
        let jpeg = roll.device.thumbnail(&s.item.id, 480)?;
        Ok(self.thumbs.put(&s.key, 480, &jpeg))
    }

    fn opened(&self) -> PathBuf {
        self.db.home.join(OPENED)
    }

    /// The video of a photo on the phone, copied to this computer so that it can play.
    pub fn phone_clip(&self, id: i64) -> Result<PathBuf> {
        let (_, roll) = self.phone.roll()?;
        let s = roll.find(id)?;
        let clip = s.item.files.iter().find(|f| s.item.video() || f.name.to_lowercase().ends_with(".mov"));
        self.fetch(&roll, &s, clip.ok_or_else(|| Error::msg("This photo has no video."))?)
    }

    /// Fetch one file to look at. Only the last few are kept.
    fn fetch(&self, roll: &Roll, s: &Shot, f: &PhoneFile) -> Result<PathBuf> {
        let _one = roll.fetching.lock();
        let dir = self.opened();
        let ext = f.name.rsplit_once('.').map_or("", |n| n.1).to_lowercase();
        let path = dir.join(format!("{}.{ext}", &s.key[..24]));
        if fs::metadata(&path).is_ok_and(|m| m.len() == f.size) {
            return Ok(path);
        }
        let coming = dir.join("coming");
        let _ = fs::remove_dir_all(&coming);
        fs::create_dir_all(&coming)?;
        check_space(&[Item { files: vec![f.clone()], size: f.size, ..s.item.clone() }], &coming)?;
        roll.device.download(&f.id, &coming, "file")?;
        fs::rename(coming.join("file"), &path)?;
        let mut old: Vec<_> = fs::read_dir(&dir)?
            .flatten()
            .filter(|e| e.path() != path && e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| (e.metadata().and_then(|m| m.created()).ok(), e.path()))
            .collect();
        old.sort();
        for (_, p) in old.iter().take(old.len().saturating_sub(KEEP_OPEN - 1)) {
            let _ = fs::remove_file(p);
        }
        Ok(path)
    }

    /// Where photos go on a drive in the list.
    pub fn phone_folder(&self, source: i64) -> Result<PathBuf> {
        let root = Self::root(&self.source(source)?).ok_or_else(|| Error::msg("That drive isn't plugged in."))?;
        Ok(root.join(FOLDER))
    }

    /// Copy photos from the phone to a folder, and check each one. Nothing is overwritten.
    pub fn phone_copy(&self, ids: &[i64], dest: &Path) -> Result<Value> {
        let (_, roll) = self.phone.roll()?;
        let out = self.alone(|w| {
            let shots = roll.pick(ids);
            let items: Vec<Item> = shots.iter().map(|s| s.item.clone()).collect();
            w.start("Copying from the iPhone", items.len());
            let new = !dest.exists();
            fs::create_dir_all(dest)?;
            let mut trouble = None;
            let out = copy_all(&*roll.device, &items, dest, &w.stop, |item, receipts| {
                w.step(item.size as i64);
                if receipts.is_empty() {
                    return;
                }
                let noted = roll.receipts.lock().add(receipts).map_err(Error::from).and_then(|_| {
                    self.phone_log("Copied from iPhone", &roll.info.name, item, &format!("To {}", receipts[0].path.display()))
                });
                if let Err(e) = noted {
                    trouble = Some(e);
                    w.stop.store(true, Ordering::SeqCst);
                }
            });
            if let Some(e) = trouble {
                return Err(e);
            }
            if new {
                // Only goes if it is empty, when nothing could be copied.
                let _ = fs::remove_dir(dest);
            }
            let copied: HashSet<&str> = out.receipts.iter().map(|r| r.file.as_str()).collect();
            for s in roll.shots.write().iter_mut() {
                if copied.contains(s.item.id.as_str()) && !matches!(s.on, Some(Match::OnDrive(_))) {
                    s.on = Some(Match::OnDrive(vec![]));
                }
            }
            self.phone.changed();
            let done = items.iter().filter(|i| copied.contains(i.id.as_str()));
            let bytes: u64 = done.clone().map(|i| i.size).sum();
            if let (Some(why), true) = (&out.stopped, copied.is_empty()) {
                return Err(Error::msg(why.to_string()));
            }
            let held = out.failed.iter().map(|(id, e)| (id.clone(), e.to_string())).collect();
            Ok(answer("copied", done.count(), bytes, held, out.stopped.map(|e| e.to_string()), w.stopped()))
        })?;
        // The copies join the library when they went to one of its drives.
        if let Ok((volume, rel)) = drives::locate(dest) {
            for s in self.sources()? {
                let text = |k: &str| s[k].as_str().unwrap_or("").to_string();
                if text("volume") == volume && drives::inside(&rel.to_lowercase(), &text("rel").to_lowercase()) {
                    // The photos are safe either way. Without this, the next scan finds them.
                    let _ = self.scan(s["id"].as_i64().unwrap_or(0));
                }
            }
        }
        Ok(out)
    }

    /// Delete photos from the phone for good. Each one needs a copy that was just read in full and
    /// matched; the others stay, with the reason.
    pub fn phone_delete(&self, ids: &[i64], expected: usize) -> Result<Value> {
        let (_, roll) = self.phone.roll()?;
        self.alone(|w| {
            let shots = roll.pick(ids);
            if shots.len() != expected {
                return Err(Error::msg("The photos on the iPhone changed. Look again before deleting."));
            }
            w.start("Checking copies and deleting", shots.len());
            let (mut count, mut bytes, mut held, mut ended) = (0, 0, Vec::new(), None);
            'all: for batch in shots.chunks(BATCH) {
                let (mut items, mut receipts) = (Vec::new(), Vec::new());
                for s in batch {
                    if w.stopped() {
                        break 'all;
                    }
                    match self.prove(&roll, s) {
                        Ok(Some(r)) => {
                            items.push(s.item.clone());
                            receipts.extend(r);
                        }
                        Ok(None) => held.push((s.item.id.clone(), "It has no identical copy. Copy it first".to_string())),
                        Err(e @ (PhoneError::Unplugged | PhoneError::Locked | PhoneError::NoSpace { .. })) => {
                            ended = Some(e.to_string());
                            break 'all;
                        }
                        Err(e) => held.push((s.item.id.clone(), e.to_string())),
                    }
                    w.step(s.item.size as i64);
                }
                let out = match remove_copied(&*roll.device, &items, &receipts) {
                    Ok(out) => out,
                    Err(e) => {
                        ended = Some(e.to_string());
                        break;
                    }
                };
                let deleted: HashSet<String> = out.deleted.into_iter().collect();
                roll.forget(&deleted);
                self.phone.changed();
                let why: HashMap<&str, &str> = out.kept.iter().map(|(id, why)| (id.as_str(), why.as_str())).collect();
                let copy: HashMap<&str, &Path> = receipts.iter().map(|r| (r.file.as_str(), r.path.as_path())).collect();
                for i in &items {
                    if let Some(why) = i.files.iter().find_map(|f| why.get(f.id.as_str())) {
                        held.push((i.id.clone(), why.to_string()));
                    } else {
                        count += 1;
                        bytes += i.size;
                    }
                    if i.files.iter().any(|f| deleted.contains(&f.id)) {
                        let at = copy.get(i.id.as_str()).map(|p| format!("Copy at {}", p.display())).unwrap_or_default();
                        self.phone_log("Deleted from iPhone", &roll.info.name, i, &at)?;
                    }
                }
            }
            if let (Some(why), 0) = (&ended, count) {
                return Err(Error::msg(why.clone()));
            }
            Ok(answer("deleted", count, bytes, held, ended, w.stopped()))
        })
    }

    /// Receipts for every part of a photo: from when Lumen copied it, or by comparing it in full
    /// with what the library says is the same. None when there is no identical copy to rely on.
    fn prove(&self, roll: &Roll, s: &Shot) -> lumen_phone::Result<Option<Vec<Receipt>>> {
        if let Some(r) = roll.proof(&s.item) {
            return Ok(Some(r));
        }
        let mut copies: HashMap<&str, Vec<PathBuf>> = HashMap::new();
        for f in &s.item.files {
            let quick = quick_phone(&*roll.device, f)?;
            let paths = self.same_content(&quick, f.size).map_err(|e| PhoneError::Device(e.to_string()))?;
            if paths.is_empty() {
                return Ok(None);
            }
            copies.insert(&f.id, paths);
        }
        let scratch = self.opened();
        fs::create_dir_all(&scratch)?;
        let got = prove_item(&*roll.device, &s.item, &scratch, |f| copies.get(f.id.as_str()).cloned().unwrap_or_default())?;
        if let Some(r) = &got {
            roll.receipts.lock().add(r)?;
        }
        Ok(got)
    }

    /// Files on drives that are plugged in with this size and sampled content.
    fn same_content(&self, quick: &str, size: u64) -> Result<Vec<PathBuf>> {
        let ids: Vec<i64> = self.db.read(|c| {
            let mut stmt = c.prepare_cached("SELECT id FROM files WHERE quick=?1 AND size=?2 AND state='ok'")?;
            let rows = stmt.query_map(rusqlite::params![quick, size as i64], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        Ok(ids.into_iter().filter_map(|id| browse::locate(&self.db, id).ok()?.1).collect())
    }

    fn phone_log(&self, action: &str, phone: &str, item: &Item, detail: &str) -> Result<()> {
        self.db.with(|c| Ok(mover::log(c, action, phone, &item.id, item.size as i64, detail)?))?;
        Ok(())
    }
}

impl Roll {
    /// Take deleted files off the list. What is left of a photo is grouped again.
    fn forget(&self, gone: &HashSet<String>) {
        let mut shots = self.shots.write();
        let mut changed = Vec::new();
        shots.retain(|s| {
            let whole = !s.item.files.iter().any(|f| gone.contains(&f.id));
            if !whole {
                changed.extend(s.item.files.iter().filter(|f| !gone.contains(&f.id)).cloned());
            }
            whole
        });
        if !changed.is_empty() {
            shots.extend(group(&changed).into_iter().map(|i| Shot { on: Some(Match::PhoneOnly), ..Shot::new(&self.info.id, i) }));
            let when = |s: &Shot| s.item.taken.unwrap_or(f64::MIN);
            shots.sort_by(|a, b| when(b).total_cmp(&when(a)).then_with(|| a.item.id.cmp(&b.item.id)));
        }
    }
}

/// Width for a height of 100, like the library's.
fn ratio(f: &PhoneFile) -> u32 {
    if f.width == 0 || f.height == 0 { 133 } else { (f.width * 100 / f.height).clamp(30, 400) }
}

/// The same shape as the answers about drives. Only the first of many reasons are sent.
fn answer(verb: &str, count: usize, bytes: u64, held: Vec<(String, String)>, ended: Option<String>, stopped: bool) -> Value {
    let list: Vec<Value> = held.iter().take(200).map(|(path, why)| json!({"id": 0, "path": path, "why": why})).collect();
    json!({verb: count, "bytes": bytes, "held": list, "held_count": held.len(), "ended": ended, "stopped": stopped || ended.is_some()})
}
