//! First-run import of the older Photo Cleanup app's index, so drives, choices, history,
//! favorites and albums carry over. The old index is only read.

use rusqlite::{Connection, OpenFlags};
use std::collections::HashSet;
use std::path::Path;

use crate::db::{python_home, Db};
use crate::error::{Error, Result};

const TABLES: &[&str] = &[
    "sources", "files", "rules", "keepers", "similar_keepers", "history", "trash", "log", "settings", "vision",
    "places", "favorites", "albums", "album_items", "events", "event_items",
];

fn columns(c: &Connection, schema: &str, table: &str) -> Result<Vec<String>> {
    let mut stmt = c.prepare(&format!("PRAGMA {schema}.table_info({table})"))?;
    let rows = stmt.query_map([], |r| r.get(1))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Everything is copied, or nothing is. Returns whether there was anything to import.
pub fn import_python_index(db: &Db, from: Option<&Path>) -> Result<bool> {
    let home = from.map(Path::to_path_buf).unwrap_or_else(python_home);
    let index = home.join("library.db");
    if !index.is_file() {
        return Ok(false);
    }
    let used: i64 = db.with(|c| Ok(c.query_row("SELECT (SELECT COUNT(*) FROM sources) + (SELECT COUNT(*) FROM settings WHERE key='imported')", [], |r| r.get(0))?))?;
    if used > 0 {
        return Ok(false);
    }
    // Check it can be read before touching the new index.
    let old = Connection::open_with_flags(&index, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    old.query_row("SELECT COUNT(*) FROM files", [], |r| r.get::<_, i64>(0))
        .map_err(|e| Error::msg(format!("The Photo Cleanup library couldn't be read: {e}")))?;
    drop(old);
    db.with(|c| {
        c.execute("ATTACH DATABASE ?1 AS py", [index.to_string_lossy().as_ref()])?;
        Ok(())
    })?;
    let copied = db.tx(|c| {
        for table in TABLES {
            // The two apps added columns at different times, so match them by name.
            let old: HashSet<String> = columns(c, "py", table)?.into_iter().collect();
            let both: Vec<String> = columns(c, "main", table)?.into_iter().filter(|n| old.contains(n)).collect();
            if both.is_empty() {
                continue;
            }
            let names = both.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(",");
            c.execute(&format!("INSERT INTO main.{table}({names}) SELECT {names} FROM py.{table}"), [])?;
        }
        c.execute(
            "INSERT INTO smart_fts(rowid, name, camera, taken, place, labels, ocr)
             SELECT id, name, ifnull(camera,''), ifnull(taken,''), trim(ifnull(city,'')||' '||ifnull(region,'')||' '||ifnull(country,'')),
                    ifnull(labels,''), ifnull(ocr,'') FROM main.files WHERE parent IS NULL",
            [],
        )?;
        c.execute("DELETE FROM settings WHERE key='events_sig'", [])?;
        c.execute("INSERT OR REPLACE INTO settings(key,value) VALUES('imported','1')", [])?;
        Ok(())
    });
    db.with(|c| Ok(c.execute_batch("DETACH DATABASE py")?))?;
    copied?;
    // Kept thumbnails, so unplugged drives stay browsable. They are made again if missing.
    let to = db.home.join("thumbs");
    std::fs::create_dir_all(&to)?;
    for e in std::fs::read_dir(home.join("thumbs")).into_iter().flatten().flatten() {
        let dest = to.join(e.file_name());
        if !dest.exists() {
            let _ = std::fs::copy(e.path(), dest);
        }
    }
    db.bump();
    Ok(true)
}
