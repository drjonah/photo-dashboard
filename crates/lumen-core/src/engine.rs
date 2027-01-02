//! The engine behind the app: drives, scans, background work, and one job at a time on files.

use parking_lot::Mutex;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::albums;
use crate::browse;
use crate::closeup;
use crate::db::Db;
use crate::drives;
use crate::error::{Error, Result};
use crate::events;
use crate::films;
use crate::import;
use crate::indexer;
use crate::library::{self, ITEM, ONE};
use crate::meaning::{self, Finder};
use crate::model::{Model, FACES, SEARCH};
use crate::mover::{self, Work};
use crate::people;
use crate::phone;
use crate::taste;
use crate::scanner::{self, ScanCtl, ScanStatus};
use crate::settings::Settings;
use crate::thumbs::Thumbs;

/// What is working on the drives. Scans wait in line; moves and deletions run alone.
#[derive(Default)]
struct Busy {
    queue: VecDeque<i64>,
    scanning: Option<(i64, Arc<ScanCtl>)>,
    status: Option<ScanStatus>,
    worker: bool,
    job: Option<Arc<Work>>,
    errors: HashMap<i64, String>,
}

/// The latest choice that was learned from, and when.
#[derive(Default)]
struct Learned {
    batch: Option<i64>,
    at: Option<Instant>,
}

/// A few choices are learned from together.
const LEARN_EVERY: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct Engine {
    pub db: Arc<Db>,
    pub thumbs: Arc<Thumbs>,
    busy: Arc<Mutex<Busy>>,
    index: Arc<indexer::Ctl>,
    model: Arc<Model>,
    faces: Arc<Model>,
    finder: Arc<Finder>,
    learned: Arc<Mutex<Learned>>,
    index_again: Arc<Mutex<bool>>,
    connected: Arc<Mutex<BTreeSet<i64>>>,
    sample: bool,
    pub(crate) phone: Arc<phone::Desk>,
}

impl Engine {
    /// The person's own library. Brings over an older Photo Cleanup library the first time.
    pub fn open_app(home: impl AsRef<Path>) -> Result<Self> {
        let e = Self::open(home)?;
        if import::import_python_index(&e.db, None)? {
            mover::recover(&e.db)?;
            events::recompute(&e.db, true)?;
        }
        Ok(e)
    }

    pub fn open(home: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(home, false)
    }

    /// Never imports anything, so sample and test libraries can't reach real drives.
    pub fn open_with(home: impl AsRef<Path>, sample: bool) -> Result<Self> {
        let db = Arc::new(Db::open(home)?);
        db.with(|c| Ok(c.execute("UPDATE sources SET scan_state='paused' WHERE scan_state='scanning'", [])?))?;
        let _ = std::fs::remove_dir_all(db.home.join(phone::OPENED));
        mover::recover(&db)?;
        albums::sync(&db)?;
        events::recompute(&db, false)?;
        let index = indexer::Ctl::default();
        index.paused.store(db.setting("index_paused")?.as_deref() == Some("1"), Ordering::SeqCst);
        let e = Self {
            thumbs: Arc::new(Thumbs::new(&db.home, Settings::load(&db)?.previews)),
            model: Arc::new(Model::new(&db.home, SEARCH, db.setting("meaning")?.as_deref() == Some("1"))),
            faces: Arc::new(Model::new(&db.home, FACES, db.setting("people")?.as_deref() == Some("1"))),
            finder: Default::default(),
            learned: Default::default(),
            db,
            busy: Default::default(),
            index: Arc::new(index),
            index_again: Default::default(),
            connected: Default::default(),
            sample,
            phone: Default::default(),
        };
        *e.connected.lock() = e.plugged_in()?;
        if e.db.setting("meaning")?.as_deref() == Some("1") {
            // Goes on with a download that was cut off.
            e.get_model(&e.model);
        }
        if e.db.setting("people")?.as_deref() == Some("1") {
            e.get_model(&e.faces);
        }
        Ok(e)
    }

    pub(crate) fn sources(&self) -> Result<Vec<Value>> {
        self.db.read(|c| {
            let mut stmt = c.prepare_cached("SELECT * FROM sources ORDER BY position, id")?;
            let rows = stmt.query_map([], crate::db::json_row)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub(crate) fn source(&self, sid: i64) -> Result<Value> {
        self.sources()?
            .into_iter()
            .find(|s| s["id"].as_i64() == Some(sid))
            .ok_or_else(|| Error::msg("That drive isn't in the list any more."))
    }

    pub(crate) fn root(s: &Value) -> Option<PathBuf> {
        drives::root(s["volume"].as_str()?, s["rel"].as_str()?, false)
    }

    fn plugged_in(&self) -> Result<BTreeSet<i64>> {
        Ok(self.sources()?.iter().filter(|s| Self::root(s).is_some()).filter_map(|s| s["id"].as_i64()).collect())
    }

    // ---- one thing at a time ----

    /// Run something that changes files or drives while nothing else does.
    pub(crate) fn alone<T>(&self, f: impl FnOnce(&Work) -> Result<T>) -> Result<T> {
        struct Done<'a>(&'a Engine);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.busy.lock().job = None;
                self.0.index.busy.store(false, Ordering::SeqCst);
                self.0.db.bump();
            }
        }
        let work = Arc::new(Work::default());
        {
            let mut b = self.busy.lock();
            if b.worker {
                return Err(Error::msg("A drive is still being read. Wait for it to finish, or pause it."));
            }
            if b.job.is_some() {
                return Err(Error::msg("Wait for the current job to finish."));
            }
            b.job = Some(work.clone());
            self.index.busy.store(true, Ordering::SeqCst);
        }
        let _done = Done(self);
        let _awake = crate::awake::Awake::new("Working on photos");
        f(&work)
    }

    /// Delete what is staged, for good. The totals are the ones that were shown.
    pub fn delete_staged(&self, copies: i64, last: Option<i64>) -> Result<Value> {
        self.alone(|w| {
            // Once they are gone for good, nothing else shows that they were deleted.
            taste::remember(&self.db)?;
            mover::delete_staged(&self.db, copies, last, w)
        })
    }

    pub fn restore(&self, items: Option<&[i64]>) -> Result<Value> {
        self.alone(|w| mover::restore(&self.db, items, w))
    }

    /// Stop after the file being worked on. What is already done stays done.
    pub fn stop_job(&self) {
        if let Some(w) = &self.busy.lock().job {
            w.stop.store(true, Ordering::SeqCst);
        }
    }

    /// A drive is being read, or waits to be.
    pub fn scanning(&self) -> bool {
        self.busy.lock().worker
    }

    // ---- drives ----

    pub fn add_drive(&self, path: &Path, name: Option<&str>) -> Result<Value> {
        let (volume, rel) = drives::locate(path)?;
        for s in self.sources()? {
            if drives::overlaps(s["volume"].as_str().unwrap_or(""), s["rel"].as_str().unwrap_or(""), &volume, &rel) {
                return Err(Error::msg(format!("That folder is already covered by {}.", s["name"].as_str().unwrap_or("a drive"))));
            }
        }
        let name = name
            .map(str::to_string)
            .or_else(|| path.file_name().map(|s| s.to_string_lossy().into()))
            .unwrap_or_else(|| "Drive".into());
        let name: String = name.trim().chars().take(60).collect();
        let id = self.db.with(|c| {
            c.execute(
                "INSERT INTO sources(name,volume,rel,position) VALUES(?1,?2,?3,(SELECT COALESCE(MAX(position),0)+1 FROM sources))",
                params![name, volume, rel],
            )?;
            Ok(c.last_insert_rowid())
        })?;
        self.connected.lock().insert(id);
        self.db.bump();
        Ok(json!({"id": id}))
    }

    /// Forget a drive. Its files are not touched.
    pub fn remove_drive(&self, sid: i64) -> Result<()> {
        self.alone(|_| {
            self.source(sid)?;
            self.db.tx(|c| {
                let pending: i64 = c.query_row(
                    "SELECT COUNT(*) FROM trash WHERE source=?1 AND status NOT IN ('restored','emptied')",
                    [sid],
                    |r| r.get(0),
                )?;
                if pending > 0 {
                    return Err(Error::msg("This drive still has photos in Staging. Take them back or delete them first."));
                }
                for (table, id) in [("vision", "file"), ("scores", "file"), ("places", "file"), ("smart_fts", "rowid"), ("history", "file")] {
                    c.execute(&format!("DELETE FROM {table} WHERE {id} IN (SELECT id FROM files WHERE source=?1)"), [sid])?;
                }
                c.execute("DELETE FROM files WHERE source=?1", [sid])?;
                c.execute("DELETE FROM rules WHERE source=?1", [sid])?;
                c.execute("DELETE FROM sources WHERE id=?1", [sid])?;
                Ok(())
            })?;
            self.busy.lock().errors.remove(&sid);
            self.connected.lock().remove(&sid);
            library::regroup(&self.db)?;
            library::regroup_similar(&self.db)?;
            albums::sync(&self.db)?;
            events::recompute(&self.db, true)?;
            Ok(())
        })
    }

    /// The order decides which copy is kept: the highest drive wins.
    pub fn reorder(&self, ids: &[i64]) -> Result<()> {
        self.db.tx(|c| {
            for (i, sid) in ids.iter().enumerate() {
                c.execute("UPDATE sources SET position=?1 WHERE id=?2", params![i as i64 + 1, sid])?;
            }
            Ok(())
        })?;
        library::regroup(&self.db)
    }

    pub fn rename_drive(&self, sid: i64, name: &str) -> Result<()> {
        let name: String = name.trim().chars().take(60).collect();
        if name.is_empty() {
            return Err(Error::msg("Give the drive a name."));
        }
        self.db.with(|c| Ok(c.execute("UPDATE sources SET name=?1 WHERE id=?2", params![name, sid])?))?;
        self.db.bump();
        Ok(())
    }

    /// Protect a folder, or leave it out. Returns whether the drive has to be scanned to take effect.
    pub fn set_rule(&self, sid: i64, folder: &str, rule: Option<&str>) -> Result<Value> {
        if !matches!(rule, None | Some("skip") | Some("protect")) {
            return Err(Error::msg("That isn't a folder rule."));
        }
        self.alone(|_| {
            let old: Option<String> = self.db.tx(|c| {
                let old = c
                    .query_row("SELECT rule FROM rules WHERE source=?1 AND dir=?2", params![sid, folder], |r| r.get(0))
                    .optional()?;
                c.execute("DELETE FROM rules WHERE source=?1 AND dir=?2", params![sid, folder])?;
                if let Some(rule) = rule {
                    c.execute("INSERT INTO rules VALUES(?1,?2,?3)", params![sid, folder, rule])?;
                }
                Ok(old)
            })?;
            library::apply_rules(&self.db, sid)?;
            library::regroup(&self.db)?;
            if rule == Some("skip") {
                library::regroup_similar(&self.db)?;
                events::recompute(&self.db, false)?;
            }
            Ok(json!({"rescan": old.as_deref() == Some("skip") && rule != Some("skip")}))
        })
    }

    // ---- scanning ----

    /// Scan and analyze on this thread. Used for samples and tests.
    pub fn scan_blocking(&self, sid: i64) -> Result<()> {
        let ctl = ScanCtl { stop: AtomicBool::new(false) };
        scanner::scan_source(&self.db, &self.thumbs, sid, &ctl, |_| {})?;
        self.analyze(&indexer::Ctl::default())
    }

    /// Read a drive in the background, after any that are already waiting.
    pub fn scan(&self, sid: i64) -> Result<()> {
        let s = self.source(sid)?;
        if Self::root(&s).is_none() {
            return Err(Error::msg(format!("Plug in {} to scan it.", s["name"].as_str().unwrap_or("the drive"))));
        }
        let mut b = self.busy.lock();
        if b.job.is_some() {
            return Err(Error::msg("Wait for the current job to finish."));
        }
        if b.queue.contains(&sid) || b.scanning.as_ref().is_some_and(|(id, ctl)| *id == sid && !ctl.stop.load(Ordering::SeqCst)) {
            return Ok(());
        }
        b.errors.remove(&sid);
        b.queue.push_back(sid);
        if !b.worker {
            b.worker = true;
            self.index.busy.store(true, Ordering::SeqCst);
            let e = self.clone();
            std::thread::spawn(move || e.scan_all());
        }
        drop(b);
        self.db.bump();
        Ok(())
    }

    fn scan_all(&self) {
        let _awake = crate::awake::Awake::new("Reading drives");
        loop {
            let (sid, ctl) = {
                let mut b = self.busy.lock();
                b.status = None;
                let Some(sid) = b.queue.pop_front() else {
                    b.scanning = None;
                    b.worker = false;
                    self.index.busy.store(false, Ordering::SeqCst);
                    break;
                };
                let ctl = Arc::new(ScanCtl { stop: AtomicBool::new(false) });
                b.scanning = Some((sid, ctl.clone()));
                (sid, ctl)
            };
            self.db.bump();
            let busy = self.busy.clone();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                scanner::scan_source(&self.db, &self.thumbs, sid, &ctl, move |st| busy.lock().status = Some(st))
            }))
            .unwrap_or_else(|_| {
                let _ = self.db.with(|c| Ok(c.execute("UPDATE sources SET scan_state='failed' WHERE id=?1", [sid])?));
                Err(Error::msg("Something went wrong while reading this drive. Scan it again."))
            });
            if let Err(e) = result {
                self.busy.lock().errors.insert(sid, e.to_string());
            }
            self.db.bump();
        }
        self.db.bump();
        self.start_index();
    }

    pub fn pause(&self, sid: i64) {
        let mut b = self.busy.lock();
        b.queue.retain(|id| *id != sid);
        if let Some((id, ctl)) = &b.scanning {
            if *id == sid {
                ctl.stop.store(true, Ordering::SeqCst);
            }
        }
        drop(b);
        self.db.bump();
    }

    // ---- background analysis ----

    fn analyze(&self, ctl: &indexer::Ctl) -> Result<()> {
        indexer::run(&self.db, &self.thumbs, ctl)?;
        closeup::pass(&self.db, &self.thumbs, ctl)?;
        films::pass(&self.db, ctl)?;
        people::pass(&self.db, &self.thumbs, ctl, &self.faces)?;
        meaning::pass(&self.db, &self.thumbs, ctl, &self.model)?;
        if self.model.ready() {
            taste::learn(&self.db)?;
        }
        Ok(())
    }

    /// Learn from new choices, when nothing else is going on.
    fn learn_soon(&self) -> Result<()> {
        let idle = |x: &AtomicBool| !x.load(Ordering::SeqCst);
        if !self.model.ready() || !idle(&self.index.paused) || !idle(&self.index.busy) || !idle(&self.index.running) {
            return Ok(());
        }
        let mut last = self.learned.lock();
        if last.at.is_some_and(|t| t.elapsed() < LEARN_EVERY) {
            return Ok(());
        }
        let batch = self.db.read(|c| Ok(c.query_row("SELECT MAX(batch) FROM history", [], |r| r.get(0))?))?;
        if last.batch != batch {
            *last = Learned { batch, at: Some(Instant::now()) };
            let db = self.db.clone();
            std::thread::spawn(move || taste::learn(&db));
        }
        Ok(())
    }

    pub fn start_index(&self) {
        {
            let mut again = self.index_again.lock();
            *again = true;
            if self.index.paused.load(Ordering::SeqCst) || self.index.running.swap(true, Ordering::SeqCst) {
                return;
            }
        }
        let e = self.clone();
        std::thread::spawn(move || loop {
            *e.index_again.lock() = false;
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| e.analyze(&e.index)));
            let again = e.index_again.lock();
            if !*again || e.index.paused.load(Ordering::SeqCst) {
                e.index.running.store(false, Ordering::SeqCst);
                break;
            }
        });
    }

    pub fn pause_index(&self, on: bool) -> Result<()> {
        self.db.set_setting("index_paused", if on { "1" } else { "0" })?;
        self.index.paused.store(on, Ordering::SeqCst);
        if !on {
            self.start_index();
        }
        Ok(())
    }

    // ---- search by meaning ----

    /// Turning it on downloads the model first. Turning it off deletes the model, and keeps what
    /// it learned about each photo so turning it on again is quick.
    pub fn use_meaning(&self, on: bool) -> Result<()> {
        self.db.set_setting("meaning", if on { "1" } else { "0" })?;
        if on {
            self.get_model(&self.model);
            if self.model.ready() {
                self.start_index();
            }
        } else {
            self.model.remove();
            self.finder.rest(Duration::ZERO);
        }
        self.db.bump();
        Ok(())
    }

    fn get_model(&self, model: &Arc<Model>) {
        let e = self.clone();
        model.get(move || {
            e.db.bump();
            e.start_index();
        });
    }

    /// Photos that look like what was typed and that `library::grid` doesn't find, best first.
    pub fn looks_like(&self, pile: &str, filter: &Value) -> Result<Value> {
        self.finder.grid(&self.db, &self.model, pile, filter)
    }

    // ---- people ----

    /// Turning it on downloads the model first. Turning it off forgets every face and name.
    pub fn use_people(&self, on: bool) -> Result<()> {
        self.db.set_setting("people", if on { "1" } else { "0" })?;
        if on {
            self.get_model(&self.faces);
            if self.faces.ready() {
                self.start_index();
            }
        } else {
            self.faces.remove();
            people::forget(&self.db, &self.thumbs)?;
        }
        self.db.bump();
        Ok(())
    }

    /// A small square JPEG of a face.
    pub fn face_path(&self, face: i64) -> Result<Option<PathBuf>> {
        let key = format!("face-{face}");
        if let Some(p) = self.thumbs.cached(&key, 240) {
            return Ok(Some(p));
        }
        let Some((photo, place)) = people::whereabouts(&self.db, face)? else { return Ok(None) };
        let Some(from) = self.thumb_path(photo, 2048)? else { return Ok(None) };
        let to = self.thumbs.path_for(&key, 240);
        Ok(people::portrait(&from, place, &to).map(|()| to))
    }

    // ---- settings ----

    /// The settings, and the space that what Lumen keeps takes up.
    pub fn settings(&self) -> Result<Value> {
        let size = |p: PathBuf| p.metadata().map_or(0, |m| m.len());
        let (small, large) = self.thumbs.sizes();
        let home = &self.db.home;
        let index: u64 = ["library.db", "library.db-wal"].iter().map(|f| size(home.join(f))).sum();
        Ok(json!({
            "values": Settings::load(&self.db)?,
            "home": home.to_string_lossy(),
            "space": {
                "small": small,
                "large": large,
                "index": index,
                "models": size(self.model.weights()) + size(self.faces.weights()),
                "free": drives::usage(home).map(|(total, used)| total.saturating_sub(used)),
            },
        }))
    }

    /// Change some settings and do what follows from it.
    pub fn change_settings(&self, change: &Value) -> Result<()> {
        let old = Settings::load(&self.db)?;
        let new = old.with(change)?;
        if new.similar == old.similar {
            new.save(&self.db)?;
        } else {
            // A scan or a move would be working with the old groups.
            self.alone(|_| {
                new.save(&self.db)?;
                library::regroup_similar(&self.db)
            })?;
        }
        if new.previews != old.previews {
            self.thumbs.set_cap(new.previews);
        }
        self.db.bump();
        Ok(())
    }

    pub fn clear_previews(&self) {
        self.thumbs.clear_large();
        self.db.bump();
    }

    /// When the app starts: carry on looking at photos, and read the drives that are here if asked to.
    pub fn start(&self) -> Result<()> {
        self.start_index();
        let here: Vec<i64> = self.connected.lock().iter().copied().collect();
        self.read_again(&here)
    }

    /// Look for new photos on drives that were just plugged in, for those who want that. A drive
    /// someone paused stays paused.
    fn read_again(&self, drives: &[i64]) -> Result<()> {
        if !Settings::load(&self.db)?.read_on_connect {
            return Ok(());
        }
        for s in self.sources()? {
            let id = s["id"].as_i64().unwrap_or(0);
            if drives.contains(&id) && s["scan_state"] != "paused" {
                // It can be gone again by now, and then there is nothing to read.
                let _ = self.scan(id);
            }
        }
        Ok(())
    }

    // ---- what the app shows ----

    /// Cheap enough to ask for every second. `rev` changes when anything else should be read again.
    pub fn pulse(&self) -> Result<Value> {
        self.finder.rest(Duration::from_secs(60));
        self.learn_soon()?;
        let here = self.plugged_in()?;
        let came_back: Vec<i64> = {
            let mut last = self.connected.lock();
            let changed = *last != here;
            let new = here.difference(&last).copied().collect();
            *last = here;
            if changed {
                self.db.bump();
            }
            new
        };
        if !came_back.is_empty() {
            // A move that was cut off by unplugging is settled now. If something else is running,
            // the next start of the app does it.
            let _ = self.alone(|_| mover::recover(&self.db));
            self.start_index();
            self.read_again(&came_back)?;
        }
        let b = self.busy.lock();
        Ok(json!({
            "rev": self.db.rev(),
            "scan": b.scanning.as_ref().map(|(id, ctl)| json!({
                "drive": id, "stopping": ctl.stop.load(Ordering::SeqCst), "status": b.status,
            })),
            "queue": b.queue,
            "job": b.job.as_ref().map(|w| w.progress.lock().clone()),
            "index": self.index.status(),
            "phone": self.phone.status(),
            "meaning": self.model.status(),
            "people": self.faces.status(),
        }))
    }

    pub fn state(&self) -> Result<Value> {
        let rev = self.db.rev();
        let shots = Settings::load(&self.db)?.library_shots;
        let (trash, can_undo, favorites, trips): ((i64, i64), bool, i64, i64) = self.db.read(|c| {
            Ok((
                c.query_row("SELECT COUNT(DISTINCT item), COALESCE(SUM(size),0) FROM trash WHERE status='moved'", [], |r| Ok((r.get(0)?, r.get(1)?)))?,
                c.query_row("SELECT EXISTS(SELECT 1 FROM history)", [], |r| r.get(0))?,
                c.query_row(&format!("SELECT COUNT(*) FROM files WHERE {ONE} AND fav=1"), [], |r| r.get(0))?,
                c.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?,
            ))
        })?;
        Ok(json!({
            "rev": rev,
            "drives": self.drive_list()?,
            "piles": library::counts(&self.db)?,
            "library": browse::count(&self.db, shots)?,
            "hide_shots": !shots,
            "trash": {"count": trash.0, "bytes": trash.1},
            "can_undo": can_undo,
            "albums": albums::list_albums(&self.db)?,
            "favorites": favorites,
            "trips": trips,
            "people": people::count(&self.db)?,
            "analysis_left": indexer::pending(&self.db)?.max(films::pending(&self.db)?).max(meaning::pending(&self.db, &self.model)?).max(people::pending(&self.db, &self.faces)?).max(closeup::pending(&self.db)?),
            "sample": self.sample,
        }))
    }

    pub fn drive_list(&self) -> Result<Vec<Value>> {
        let kinds = library::storage(&self.db)?;
        let counts: HashMap<i64, i64> = self.db.read(|c| {
            let mut stmt = c.prepare_cached(&format!("SELECT source, COUNT(*) FROM files WHERE {ITEM} GROUP BY 1"))?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        let errors = self.busy.lock().errors.clone();
        Ok(self
            .sources()?
            .iter()
            .map(|s| {
                let id = s["id"].as_i64().unwrap_or(0);
                let root = Self::root(s);
                let mine = kinds.get(&id).cloned().unwrap_or(json!({"dup": 0, "shot": 0, "rest": 0}));
                let known = || (s["total_bytes"].as_u64().unwrap_or(0), s["used_bytes"].as_u64().unwrap_or(0));
                let (mut total, mut used) = root.as_ref().and_then(|p| drives::usage(p)).unwrap_or_else(known);
                if self.sample {
                    // The pretend drives are folders on this computer. Show them as small drives.
                    let photos: u64 = ["dup", "shot", "rest"].iter().filter_map(|k| mine[k].as_u64()).sum();
                    used = photos + photos / 5;
                    total = used * if id % 2 == 1 { 17 } else { 12 } / 10;
                }
                json!({
                    "id": id,
                    "name": s["name"],
                    "items": counts.get(&id).copied().unwrap_or(0),
                    "connected": root.is_some(),
                    "path": root.as_ref().map(|p| p.to_string_lossy()),
                    "writable": root.as_ref().is_some_and(|p| drives::writable(p)),
                    "whole": self.sample || s["rel"] == "",
                    "internal": s["volume"] == drives::INTERNAL && !self.sample,
                    "kinds": mine,
                    "last_scan": s["last_scan"],
                    "scan_state": s["scan_state"],
                    "error": errors.get(&id),
                    "unreadable": s["last_errors"],
                    "total": total,
                    "used": used,
                })
            })
            .collect())
    }

    /// Drives that are plugged in, and whether they are in the list already.
    pub fn volumes(&self) -> Result<Vec<Value>> {
        let have = self.sources()?;
        let mut out: Vec<Value> = drives::mounts(true)
            .into_iter()
            .map(|(vid, path)| {
                let (total, used) = drives::usage(&path).unwrap_or((0, 0));
                json!({
                    "name": path.file_name().map(|s| s.to_string_lossy()).unwrap_or_default(),
                    "path": path.to_string_lossy(),
                    "total": total,
                    "used": used,
                    "added": have.iter().any(|s| s["volume"] == vid.as_str()),
                })
            })
            .collect();
        out.sort_by_key(|v| v["name"].as_str().unwrap_or("").to_lowercase());
        Ok(out)
    }

    /// The folders inside a folder, with their rules and how many photos they hold.
    pub fn tree(&self, sid: i64, folder: &str) -> Result<Value> {
        let root = Self::root(&self.source(sid)?);
        let (rules, counts): (HashMap<String, String>, HashMap<String, i64>) = self.db.read(|c| {
            let mut stmt = c.prepare_cached("SELECT dir, rule FROM rules WHERE source=?1")?;
            let rules = stmt.query_map([sid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            let mut stmt = c.prepare_cached(&format!("SELECT dir, COUNT(*) n FROM files WHERE source=?1 AND {ITEM} GROUP BY dir"))?;
            let counts = stmt.query_map([sid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            Ok((rules, counts))
        })?;
        let mut names = BTreeSet::new();
        let mut unread = false;
        if let Some(root) = &root {
            let dir = if folder.is_empty() { root.clone() } else { mover::within(root, folder)?.to_path_buf() };
            match std::fs::read_dir(&dir) {
                Ok(rd) => {
                    for e in rd.flatten() {
                        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
                        if let (true, Ok(name)) = (is_dir, e.file_name().into_string()) {
                            if scanner::looks_inside(&name) {
                                names.insert(name);
                            }
                        }
                    }
                }
                Err(_) => unread = true,
            }
        }
        let prefix = if folder.is_empty() { String::new() } else { format!("{folder}/") };
        for d in counts.keys().chain(rules.keys()) {
            if let Some(rest) = d.strip_prefix(&prefix).filter(|r| !r.is_empty()) {
                names.insert(rest.split('/').next().unwrap_or(rest).to_string());
            }
        }
        let mut names: Vec<String> = names.into_iter().collect();
        names.sort_by_key(|n| n.to_lowercase());
        let above = |dir: &str| rules.iter().find(|(d, _)| *d != dir && drives::inside(dir, d)).map(|(_, r)| r.clone());
        let folders: Vec<Value> = names
            .into_iter()
            .map(|n| {
                let d = format!("{prefix}{n}");
                let items: i64 = counts.iter().filter(|(k, _)| drives::inside(k, &d)).map(|(_, c)| *c).sum();
                json!({"name": n, "dir": d, "rule": rules.get(&d), "from_above": above(&d), "items": items})
            })
            .collect();
        Ok(json!({"dir": folder, "folders": folders, "connected": root.is_some(), "unread": unread}))
    }

    /// A JPEG of a photo or video at most `px` wide or tall. None when its drive is unplugged and
    /// nothing was kept.
    pub fn thumb_path(&self, fid: i64, px: u32) -> Result<Option<PathBuf>> {
        // The clip of a live photo is shown as its photo, which is sharper and made already.
        let (fid, quick, kind): (i64, Option<String>, String) = self.db.read(|c| {
            let sql = "SELECT id, quick, kind FROM files WHERE id=(SELECT COALESCE((SELECT p.id FROM files p WHERE p.id=f.parent AND f.kind='video'), f.id) FROM files f WHERE f.id=?1)";
            Ok(c.prepare_cached(sql)?.query_row([fid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?)
        })?;
        let key = quick.unwrap_or_default();
        if let Some(p) = self.thumbs.cached(&key, px) {
            return Ok(Some(p));
        }
        if let (_, Some(path)) = browse::locate(&self.db, fid)? {
            return Ok(self.thumbs.get(&key, px, &path, &kind));
        }
        Ok(self.thumbs.cached(&key, 480))
    }

    pub fn log(&self, limit: i64) -> Result<Value> {
        self.db.read(|c| {
            let mut stmt = c.prepare("SELECT * FROM log ORDER BY id DESC LIMIT ?1")?;
            let rows: Vec<Value> = stmt.query_map([limit.clamp(1, 5000)], crate::db::json_row)?.collect::<rusqlite::Result<_>>()?;
            Ok(json!(rows))
        })
    }

    /// Keep every photo of a group, so it stops being suggested.
    pub fn keep_all(&self, key: &str) -> Result<i64> {
        let (col, key): (&str, rusqlite::types::Value) = match key.strip_prefix("s:") {
            Some(gid) => ("is_extra=0 AND similar", gid.parse::<i64>().map_err(|_| Error::msg("That group is gone."))?.into()),
            None => ("full", key.to_string().into()),
        };
        let ids: Vec<i64> = self.db.with(|c| {
            let mut stmt = c.prepare(&format!("SELECT id FROM files WHERE {} AND {col}=?1", library::OPEN))?;
            let rows = stmt.query_map([key], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        library::decide(&self.db, &ids, Some("keep"), false)
    }
}
