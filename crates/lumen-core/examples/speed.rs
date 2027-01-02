//! How long each question takes on a large library. Writes a made-up index and no photos.
//!
//!     cargo run --release -p lumen-core --example speed -- [photos]

use lumen_core::engine::Engine;
use lumen_core::{browse, events, library, mover};
use serde_json::json;
use std::time::Instant;

const CITIES: [(&str, f64, f64); 6] =
    [("Portland", 45.52, -122.68), ("Tokyo", 35.68, 139.69), ("Reykjavik", 64.15, -21.94), ("Sydney", -33.87, 151.21), ("San Diego", 32.72, -117.16), ("Lisbon", 38.72, -9.14)];

fn time<T>(what: &str, f: impl Fn() -> T) -> T {
    let mut best = f64::MAX;
    let mut out = None;
    for _ in 0..3 {
        let t = Instant::now();
        out = Some(f());
        best = best.min(t.elapsed().as_secs_f64() * 1000.0);
    }
    println!("{best:>9.1} ms  {what}");
    out.unwrap()
}

fn main() {
    let n: i64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(100_000);
    let home = tempfile::tempdir().expect("a temporary folder");
    let drive = tempfile::tempdir().expect("a temporary folder");
    let engine = Engine::open(home.path()).expect("the library opens");
    let source = engine.add_drive(drive.path(), Some("Big")).expect("the drive is added")["id"].as_i64().unwrap();
    let db = &engine.db;
    db.tx(|c| {
        let mut put = c.prepare(
            "INSERT INTO files(source, rel, dir, name, ext, size, mtime, quick, full, kind, shot, taken, width, height, camera, lat, lon, meta, item_size, phash, city, labels)
             VALUES(?1,?2,?3,?4,'jpg',?5,0,?6,?6,?7,?8,?9,4032,3024,'iPhone 15 Pro',?10,?11,1,?5,?12,?13,'[\"sky\",\"outdoor\"]')",
        )?;
        let mut x = 88172645463325252u64;
        for i in 0..n {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            // One photo in eight is a copy of the one before it, and one in twelve looks like it.
            let same = if i % 8 == 7 { i - 1 } else { i };
            let (city, lat, lon) = CITIES[(i / 400 % 6) as usize];
            let day = chrono::DateTime::from_timestamp(1_420_000_000 + i * 3_000, 0).unwrap();
            let print = if i % 12 == 5 { format!("{:016x}808080", (x >> 9) ^ 1) } else { format!("{x:016x}{:06x}", x & 0xffffff) };
            put.execute(rusqlite::params![
                source, format!("{}/IMG_{i}.JPG", i / 500), format!("{}", i / 500), format!("IMG_{i}.JPG"), 2_000_000 + i % 1000, format!("h{same}"),
                if i % 15 == 0 { "video" } else { "photo" }, i64::from(i % 20 == 3), day.format("%Y-%m-%dT%H:%M:%S").to_string(),
                lat + (i % 97) as f64 * 0.001, lon + (i % 89) as f64 * 0.001, print, city
            ])?;
        }
        Ok(())
    })
    .expect("the index is written");

    println!("{n} photos and videos");
    time("group copies (after a scan or a change)", || library::regroup(db).unwrap());
    time("group similar photos (after analysis)", || library::regroup_similar(db).unwrap());
    let none = json!({});
    let grid = time("open the library", || library::grid(db, "library", &none, "new").unwrap());
    println!("              {} KB for the window", grid.to_string().len() / 1000);
    time("open the library, one city", || library::grid(db, "library", &json!({"city": "Tokyo"}), "new").unwrap());
    time("search", || library::grid(db, "library", &json!({"q": "tokyo 2018"}), "new").unwrap());
    time("filter choices", || library::facets(db, "library", &none).unwrap());
    time("months", || library::months(db, &none).unwrap());
    time("sidebar counts", || engine.state().unwrap());
    time("what is running (asked all the time)", || engine.pulse().unwrap());
    time("first page of duplicates", || library::groups_filtered(db, false, &none, "size", 0, 40).unwrap());
    time("first page of similar photos", || library::groups_filtered(db, true, &none, "size", 0, 40).unwrap());
    time("folders that are copies", || library::folder_matches(db).unwrap());
    time("map, whole world", || library::points(db, "library", &none, 10.0).unwrap());
    time("trips", || events::listing(db).unwrap());
    time("one photo", || browse::item(db, n / 2).unwrap());
    let ids: Vec<i64> = (1..=5000).collect();
    time("mark 5,000 photos", || library::decide(db, &ids, Some("delete"), false).unwrap());
    time("open staging", || mover::staging(db).unwrap());
}
