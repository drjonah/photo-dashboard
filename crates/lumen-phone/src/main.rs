//! `lumen-phone check`: a read-only look at a connected iPhone.
//!
//! It never changes the phone. One small photo is copied to a temporary folder
//! to prove that downloads work, then that copy is removed.

fn main() {
    if std::env::args().nth(1).as_deref() != Some("check") {
        eprintln!("usage: lumen-phone check");
        std::process::exit(2);
    }
    #[cfg(target_os = "macos")]
    {
        std::thread::spawn(|| {
            let code = match check() {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            };
            std::process::exit(code);
        });
        loop {
            objc2_core_foundation::CFRunLoop::run();
            // No sources yet: the worker's first request adds one.
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        eprintln!("This needs a Mac.");
        std::process::exit(1);
    }
}

#[cfg(target_os = "macos")]
fn check() -> lumen_phone::Result<()> {
    use lumen_phone::{copy, hash, items, mac::Phones, Error, Phone};
    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};

    let phones = Phones::start()?;
    let end = Instant::now() + Duration::from_secs(15);
    let found = loop {
        if let Some(p) = phones.list()?.into_iter().next() {
            break p;
        }
        if Instant::now() > end {
            return Err(Error::Refused("No iPhone found. Plug it in, unlock it and tap Trust.".into()));
        }
        std::thread::sleep(Duration::from_millis(300));
    };
    println!("found: {}", found.kind);

    let start = Instant::now();
    let phone = phones.open(&found.id, Duration::from_secs(300))?;
    let files = phone.files()?;
    let info = phone.info()?;
    println!("listed in: {:.1}s", start.elapsed().as_secs_f32());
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

    let Some(small) = files.iter().filter(|f| f.size > 0).min_by_key(|f| f.size) else { return Ok(()) };
    let sample = groups.iter().find(|g| g.files.iter().any(|f| f.id == small.id)).expect("every file is in a group");
    let t = Instant::now();
    println!("thumbnail: {}", outcome(phone.thumbnail(&sample.id, 320).map(|d| format!("{} bytes", d.len())), t));
    let t = Instant::now();
    println!("partial read: {}", outcome(hash::quick_phone(&phone, small).map(|_| "ok".into()), t));
    let dir = std::env::temp_dir().join(format!("lumen-phone-check-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let t = Instant::now();
    let copied = copy::copy_item(&phone, sample, &dir).map(|r| format!("{} files, checked", r.len()));
    println!("download: {}", outcome(copied, t));
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn outcome(r: lumen_phone::Result<String>, t: std::time::Instant) -> String {
    match r {
        Ok(s) => format!("{s} in {:.2}s", t.elapsed().as_secs_f32()),
        Err(e) => format!("FAILED, {e}"),
    }
}
