//! Tests a connected iPhone by hand.
//!
//! - `check` changes nothing on the phone. It copies one small photo to a
//!   temporary folder to prove that downloads work, then removes that copy.
//! - `copy-newest DIR` copies the 3 newest photos to DIR, so a person can look
//!   at them, and records them in `DIR/trial.json`.
//! - `delete-copied DIR` permanently deletes exactly those photos.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if !matches!(args[..], ["check"] | ["copy-newest" | "delete-copied", _]) {
        eprintln!("usage: lumen-phone check | copy-newest DIR | delete-copied DIR");
        std::process::exit(2);
    }
    #[cfg(target_os = "macos")]
    trial::start();
    #[cfg(not(target_os = "macos"))]
    {
        eprintln!("This needs a Mac.");
        std::process::exit(1);
    }
}

#[cfg(target_os = "macos")]
mod trial {
    use lumen_phone::copy::{self, Receipt};
    use lumen_phone::items::{self, Item};
    use lumen_phone::mac::{MacPhone, Phones};
    use lumen_phone::{hash, remove, Error, Phone, Result};
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::time::{Duration, Instant, SystemTime};

    const COUNT: usize = 3;
    const RECENT: f64 = 24.0 * 3600.0;

    #[derive(Serialize, Deserialize)]
    struct Trial {
        items: Vec<Item>,
        receipts: Vec<Receipt>,
    }

    /// Runs the command on a worker while the main thread serves the framework.
    pub fn start() -> ! {
        std::thread::spawn(|| {
            let args: Vec<String> = std::env::args().skip(1).collect();
            let done = match args[0].as_str() {
                "check" => check(),
                "copy-newest" => copy_newest(Path::new(&args[1])),
                _ => delete_copied(Path::new(&args[1])),
            };
            if let Err(e) = &done {
                eprintln!("{e}");
            }
            std::process::exit(done.is_err() as i32);
        });
        loop {
            objc2_core_foundation::CFRunLoop::run();
            // No sources yet: the worker's first request adds one.
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn connect() -> Result<MacPhone> {
        let phones = Phones::start()?;
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(p) = phones.list()?.into_iter().next() {
                return phones.open(&p.id, Duration::from_secs(300));
            }
            if Instant::now() > end {
                return Err(Error::Refused("No iPhone found. Plug it in, unlock it and tap Trust.".into()));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    fn check() -> Result<()> {
        let t = Instant::now();
        let phone = connect()?;
        println!("connected in: {:.1}s", t.elapsed().as_secs_f32());
        let t = Instant::now();
        let files = phone.files()?;
        println!("listed in: {:.1}s", t.elapsed().as_secs_f32());
        let info = phone.info()?;
        println!("device: {}", info.kind);
        println!("iCloud Photos on: {}", info.icloud_photos);
        println!("phone allows deleting: {}", info.can_delete);
        println!("sends originals: {}", info.originals);

        let mut kinds: BTreeMap<String, (usize, u64)> = BTreeMap::new();
        for f in &files {
            let k = kinds.entry(items::split_name(&f.name).1).or_default();
            k.0 += 1;
            k.1 += f.size;
        }
        for (ext, (n, size)) in kinds {
            println!("  {ext}: {n} files, {:.2} GB", size as f64 / 1e9);
        }
        let groups = items::group(&files);
        println!("photos and videos: {}", groups.len());
        println!("live: {}", groups.iter().filter(|g| g.live).count());
        println!("without a date: {}", groups.iter().filter(|g| g.taken.is_none()).count());

        let Some(sample) = groups.iter().filter(|g| g.size > 0).min_by_key(|g| g.size) else { return Ok(()) };
        let t = Instant::now();
        println!("thumbnail: {}", outcome(phone.thumbnail(&sample.id, 320).map(|d| format!("{} bytes", d.len())), t));
        let t = Instant::now();
        println!("partial read: {}", outcome(hash::quick_phone(&phone, &sample.files[0]).map(|_| "ok".into()), t));
        let dir = std::env::temp_dir().join(format!("lumen-phone-check-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let t = Instant::now();
        let copied = copy::copy_item(&phone, sample, &dir).map(|r| format!("{} files, checked", r.len()));
        println!("download: {}", outcome(copied, t));
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    fn outcome(r: Result<String>, t: Instant) -> String {
        match r {
            Ok(s) => format!("{s} in {:.2}s", t.elapsed().as_secs_f32()),
            Err(e) => format!("FAILED, {e}"),
        }
    }

    fn copy_newest(dir: &Path) -> Result<()> {
        let phone = connect()?;
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        // Newest first, and undated photos sort last.
        let items: Vec<Item> = items::group(&phone.files()?).into_iter().take(COUNT).collect();
        if items.len() < COUNT || items.iter().any(|i| i.taken.is_none_or(|t| (now - t).abs() > RECENT)) {
            return Err(Error::Refused(format!("The {COUNT} newest photos were not all taken in the last day.")));
        }
        copy::check_space(&items, dir)?;
        let mut receipts = Vec::new();
        for item in &items {
            receipts.extend(copy::copy_item(&phone, item, dir)?);
            println!("{}: taken {:.0} minutes ago, {} files", item.id, (now - item.taken.unwrap_or(now)) / 60.0, item.files.len());
        }
        let trial = serde_json::to_vec_pretty(&Trial { items, receipts }).map_err(std::io::Error::from)?;
        std::fs::write(dir.join("trial.json"), trial)?;
        Ok(())
    }

    fn delete_copied(dir: &Path) -> Result<()> {
        let trial: Trial = serde_json::from_slice(&std::fs::read(dir.join("trial.json"))?).map_err(std::io::Error::from)?;
        if trial.items.len() > COUNT {
            return Err(Error::Refused(format!("This command deletes at most {COUNT} photos.")));
        }
        let phone = connect()?;
        let before = phone.files()?.len();
        let t = Instant::now();
        let out = remove::remove_copied(&phone, &trial.items, &trial.receipts)?;
        println!("deleted {} files in {:.1}s", out.deleted.len(), t.elapsed().as_secs_f32());
        for (id, why) in &out.kept {
            println!("kept {id}: {why}");
        }
        std::thread::sleep(Duration::from_secs(3));
        let after = phone.files()?;
        println!("files listed: {before} before, {} after", after.len());
        println!("still listed: {}", after.iter().filter(|f| out.deleted.contains(&f.id)).count());
        Ok(())
    }
}
