"""SQLite index. One table row per file; a photo's companions (Live Photo video,
edited version, .AAE sidecar) point at it through `parent`."""
import os
import sqlite3
import threading
from pathlib import Path

HOME = Path(os.environ.get("PHOTO_CLEANUP_HOME")
            or Path.home() / "Library/Application Support/Photo Cleanup")

SCHEMA = """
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
"""


class DB:
    """One connection shared by all threads behind a re-entrant lock."""

    def __init__(self, home=None):
        self.home = Path(home or HOME)
        self.home.mkdir(parents=True, exist_ok=True)
        self.lock = threading.RLock()
        self.con = sqlite3.connect(self.home / "library.db", check_same_thread=False)
        self.con.row_factory = sqlite3.Row
        self.con.execute("PRAGMA journal_mode=WAL")
        self.con.execute("PRAGMA synchronous=FULL")
        self.con.executescript(SCHEMA)
        have = {r["name"] for r in self.con.execute("PRAGMA table_info(files)")}
        for col, kind in (("camera", "TEXT"), ("lat", "REAL"), ("lon", "REAL"),
                          ("meta", "INTEGER NOT NULL DEFAULT 0"),
                          ("phash", "TEXT"), ("similar", "INTEGER"),
                          ("city", "TEXT"), ("region", "TEXT"), ("country", "TEXT"),
                          ("labels", "TEXT"), ("ocr", "TEXT"),
                          ("fav", "INTEGER NOT NULL DEFAULT 0"),
                          ("albums", "TEXT NOT NULL DEFAULT ''")):
            if col not in have:
                self.con.execute(f"ALTER TABLE files ADD COLUMN {col} {kind}")
        # Indexes and tables added after the first release. Safe on an index from either later version.
        self.con.execute("CREATE INDEX IF NOT EXISTS f_similar ON files(similar)")
        self.con.execute("CREATE INDEX IF NOT EXISTS f_taken ON files(taken)")
        self.con.execute("CREATE INDEX IF NOT EXISTS f_camera ON files(camera)")
        self.con.execute("CREATE TABLE IF NOT EXISTS similar_keepers(grp INTEGER PRIMARY KEY, file INTEGER NOT NULL)")
        self.con.executescript("""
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
""")
        self.rev = 0  # bumped whenever the index or a decision changes

    def setting(self, key, default=None):
        r = self.one("SELECT value FROM settings WHERE key=?", (key,))
        return r["value"] if r else default

    def set_setting(self, key, value):
        self.run("INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                 (key, str(value)))

    def __enter__(self):
        """`with db:` is one transaction (nested uses join the outer one)."""
        self.lock.acquire()
        self._depth = getattr(self, "_depth", 0) + 1
        return self

    def __exit__(self, exc_type, *_):
        try:
            self._depth -= 1
            if self._depth == 0:
                if exc_type:
                    self.con.rollback()
                else:
                    self.con.commit()
        finally:
            self.lock.release()

    def all(self, sql, args=()):
        with self.lock:
            return self.con.execute(sql, args).fetchall()

    def one(self, sql, args=()):
        with self.lock:
            return self.con.execute(sql, args).fetchone()

    def run(self, sql, args=()):
        with self:
            return self.con.execute(sql, args)

    def many(self, sql, rows):
        with self:
            self.con.executemany(sql, rows)
