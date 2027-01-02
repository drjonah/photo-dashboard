//! SQLite index. Same tables as the Python app so a first-run import keeps
//! drives, hashes, decisions, history, favorites, albums and events.

use parking_lot::{ReentrantMutex, ReentrantMutexGuard};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{Error, Result};

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS sources(
  id INTEGER PRIMARY KEY, name TEXT NOT NULL, volume TEXT NOT NULL, rel TEXT NOT NULL,
  position INTEGER NOT NULL, last_scan TEXT, scan_state TEXT NOT NULL DEFAULT 'new',
  total_bytes INTEGER, used_bytes INTEGER, last_errors INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS files(
  id INTEGER PRIMARY KEY, source INTEGER NOT NULL, rel TEXT NOT NULL, dir TEXT NOT NULL,
  name TEXT NOT NULL, ext TEXT NOT NULL, size INTEGER NOT NULL, mtime INTEGER NOT NULL,
  quick TEXT, full TEXT, kind TEXT NOT NULL, shot INTEGER NOT NULL DEFAULT 0,
  taken TEXT, width INTEGER, height INTEGER, duration REAL,
  camera TEXT, lat REAL, lon REAL, meta INTEGER NOT NULL DEFAULT 0,
  parent INTEGER, live INTEGER NOT NULL DEFAULT 0, edited INTEGER NOT NULL DEFAULT 0,
  item_size INTEGER NOT NULL DEFAULT 0, members TEXT NOT NULL DEFAULT '',
  state TEXT NOT NULL DEFAULT 'ok', protected INTEGER NOT NULL DEFAULT 0, decision TEXT,
  copies INTEGER NOT NULL DEFAULT 1, is_extra INTEGER NOT NULL DEFAULT 0,
  safe_extra INTEGER NOT NULL DEFAULT 0, keeper INTEGER,
  phash TEXT, similar INTEGER,
  city TEXT, region TEXT, country TEXT, labels TEXT, ocr TEXT,
  fav INTEGER NOT NULL DEFAULT 0, albums TEXT NOT NULL DEFAULT '',
  placeholder TEXT, blurhash TEXT,
  UNIQUE(source, rel));
CREATE INDEX IF NOT EXISTS f_full ON files(full);
CREATE INDEX IF NOT EXISTS f_quick ON files(quick);
CREATE INDEX IF NOT EXISTS f_parent ON files(parent);
CREATE INDEX IF NOT EXISTS f_dir ON files(source, dir);
CREATE INDEX IF NOT EXISTS f_pile ON files(state, decision, is_extra, shot);
CREATE TABLE IF NOT EXISTS rules(
  source INTEGER NOT NULL, dir TEXT NOT NULL, rule TEXT NOT NULL, PRIMARY KEY(source, dir));
CREATE TABLE IF NOT EXISTS keepers(full TEXT PRIMARY KEY, file INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS similar_keepers(grp INTEGER PRIMARY KEY, file INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS history(batch INTEGER NOT NULL, file INTEGER NOT NULL, prev TEXT);
CREATE INDEX IF NOT EXISTS h_batch ON history(batch);
CREATE TABLE IF NOT EXISTS trash(
  id INTEGER PRIMARY KEY, file INTEGER NOT NULL, item INTEGER NOT NULL, source INTEGER NOT NULL,
  rel TEXT NOT NULL, trash_rel TEXT NOT NULL, size INTEGER NOT NULL, full TEXT,
  reason TEXT NOT NULL, status TEXT NOT NULL, at TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS t_status ON trash(status);
CREATE TABLE IF NOT EXISTS log(
  id INTEGER PRIMARY KEY, at TEXT NOT NULL, action TEXT NOT NULL, drive TEXT NOT NULL,
  path TEXT NOT NULL, size INTEGER NOT NULL, detail TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS vision(
  file INTEGER PRIMARY KEY, quick TEXT, labels TEXT NOT NULL DEFAULT '[]',
  ocr TEXT NOT NULL DEFAULT '', at TEXT);
CREATE TABLE IF NOT EXISTS places(
  file INTEGER PRIMARY KEY, city TEXT, region TEXT, country TEXT, cc TEXT);
CREATE TABLE IF NOT EXISTS clip(
  file INTEGER PRIMARY KEY, quick TEXT, dim INTEGER NOT NULL, embedding BLOB NOT NULL);
CREATE VIRTUAL TABLE IF NOT EXISTS smart_fts USING fts5(
  name, camera, taken, place, labels, ocr, tokenize='porter unicode61');
CREATE TABLE IF NOT EXISTS favorites(
  hash TEXT PRIMARY KEY, quick TEXT NOT NULL, full TEXT, at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS albums(
  id INTEGER PRIMARY KEY, name TEXT NOT NULL, created TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS album_items(
  album INTEGER NOT NULL, hash TEXT NOT NULL, quick TEXT NOT NULL, full TEXT,
  PRIMARY KEY(album, hash));
CREATE TABLE IF NOT EXISTS events(
  id INTEGER PRIMARY KEY, kind TEXT NOT NULL, name TEXT NOT NULL,
  start TEXT NOT NULL, end TEXT NOT NULL, place TEXT,
  city TEXT, region TEXT, country TEXT, cover INTEGER,
  count INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS event_items(
  event INTEGER NOT NULL, file INTEGER NOT NULL, PRIMARY KEY(event, file));
CREATE INDEX IF NOT EXISTS e_kind ON events(kind, start);
"#;

pub fn default_home() -> PathBuf {
    if let Ok(p) = std::env::var("LUMEN_HOME") {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    {
        let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
        return PathBuf::from(base).join("Lumen");
    }
    #[cfg(not(windows))]
    {
        dirs_home().join("Library/Application Support/Lumen")
    }
}

pub fn python_home() -> PathBuf {
    if let Ok(p) = std::env::var("PHOTO_CLEANUP_HOME") {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    {
        let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
        return PathBuf::from(base).join("Photo Cleanup");
    }
    #[cfg(not(windows))]
    {
        dirs_home().join("Library/Application Support/Photo Cleanup")
    }
}

fn dirs_home() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

pub struct Db {
    pub home: PathBuf,
    conn: ReentrantMutex<Connection>,
    pub rev: AtomicU64,
}

impl Db {
    pub fn open(home: impl AsRef<Path>) -> Result<Self> {
        let home = home.as_ref().to_path_buf();
        std::fs::create_dir_all(&home)?;
        let conn = Connection::open(home.join("library.db"))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")?;
        conn.execute_batch(SCHEMA)?;
        migrate(&conn)?;
        Ok(Self {
            home,
            conn: ReentrantMutex::new(conn),
            rev: AtomicU64::new(0),
        })
    }

    pub fn bump(&self) {
        self.rev.fetch_add(1, Ordering::SeqCst);
    }

    pub fn rev(&self) -> u64 {
        self.rev.load(Ordering::SeqCst)
    }

    pub fn lock(&self) -> ReentrantMutexGuard<'_, Connection> {
        self.conn.lock()
    }

    pub fn with<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let g = self.conn.lock();
        f(&g)
    }

    pub fn tx<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let g = self.conn.lock();
        g.execute_batch("BEGIN IMMEDIATE")?;
        match f(&g) {
            Ok(v) => {
                g.execute_batch("COMMIT")?;
                Ok(v)
            }
            Err(e) => {
                let _ = g.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        self.with(|c| {
            Ok(c.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0))
                .optional()?)
        })
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, value],
            )?;
            Ok(())
        })
    }
}

fn migrate(conn: &Connection) -> Result<()> {
    let mut have = std::collections::HashSet::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_info(files)")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
        for name in rows {
            have.insert(name?);
        }
    }
    for (col, kind) in [
        ("camera", "TEXT"),
        ("lat", "REAL"),
        ("lon", "REAL"),
        ("meta", "INTEGER NOT NULL DEFAULT 0"),
        ("phash", "TEXT"),
        ("similar", "INTEGER"),
        ("city", "TEXT"),
        ("region", "TEXT"),
        ("country", "TEXT"),
        ("labels", "TEXT"),
        ("ocr", "TEXT"),
        ("fav", "INTEGER NOT NULL DEFAULT 0"),
        ("albums", "TEXT NOT NULL DEFAULT ''"),
        ("placeholder", "TEXT"),
        ("blurhash", "TEXT"),
    ] {
        if !have.contains(col) {
            conn.execute(&format!("ALTER TABLE files ADD COLUMN {col} {kind}"), [])?;
        }
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS f_similar ON files(similar);
         CREATE INDEX IF NOT EXISTS f_taken ON files(taken);
         CREATE INDEX IF NOT EXISTS f_camera ON files(camera);
         CREATE TABLE IF NOT EXISTS similar_keepers(grp INTEGER PRIMARY KEY, file INTEGER NOT NULL);",
    )?;
    conn.execute_batch(SCHEMA)?;
    Ok(())
}

pub fn col_i64(row: &Row, name: &str) -> rusqlite::Result<i64> {
    row.get(name)
}
pub fn col_opt_i64(row: &Row, name: &str) -> rusqlite::Result<Option<i64>> {
    row.get(name)
}
pub fn col_str(row: &Row, name: &str) -> rusqlite::Result<String> {
    row.get(name)
}
pub fn col_opt_str(row: &Row, name: &str) -> rusqlite::Result<Option<String>> {
    row.get(name)
}

pub fn json_row(row: &Row) -> rusqlite::Result<Value> {
    let mut map = serde_json::Map::new();
    let stmt = row.as_ref();
    for i in 0..stmt.column_count() {
        let name = stmt.column_name(i)?.to_string();
        let v = match row.get_ref(i)? {
            rusqlite::types::ValueRef::Null => Value::Null,
            rusqlite::types::ValueRef::Integer(n) => Value::from(n),
            rusqlite::types::ValueRef::Real(n) => serde_json::Number::from_f64(n)
                .map(Value::Number)
                .unwrap_or(Value::Null),
            rusqlite::types::ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into()),
            rusqlite::types::ValueRef::Blob(b) => Value::String(hex::encode(b)),
        };
        map.insert(name, v);
    }
    Ok(Value::Object(map))
}

pub fn now() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub fn err_sql(e: rusqlite::Error) -> Error {
    Error::Sql(e)
}
