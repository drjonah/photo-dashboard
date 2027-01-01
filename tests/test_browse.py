import os
import shutil
import tempfile
import time
import unittest
from datetime import date
from pathlib import Path

from photocleanup import browse, export, library, media, search
from photocleanup.server import App


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.a, self.b = self.tmp / "A", self.tmp / "B"
        self.a.mkdir()
        self.b.mkdir()
        self.app = App(self.tmp / "home")
        self.db = self.app.db

    def put(self, path, data, when=1_600_000_000):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        os.utime(path, (when, when))
        return path

    def add(self, *paths):
        ids = [self.app.add_drive(str(p))["id"] for p in paths]
        for i in ids:
            self.scan(i)
        return ids

    def scan(self, sid):
        self.app.scan(sid)
        while sid in self.app.scanner.jobs:
            time.sleep(0.01)
        self.assertIsNone(self.app.scanner.last_error.get(sid))

    def row(self, name, source=None):
        r = self.db.all("SELECT * FROM files WHERE name=?" + (f" AND source={source}" if source else ""), (name,))
        self.assertEqual(len(r), 1, name)
        return r[0]


class Dates(Base):
    def test_timeline_groups_year_month_day(self):
        self.put(self.a / "a.jpg", b"a", 1_656_720_000)  # 2022-07-02
        self.put(self.a / "b.jpg", b"b", 1_656_806_400)  # 2022-07-03
        self.put(self.a / "c.jpg", b"c", 1_662_000_000)  # 2022-09-01 ish
        self.add(self.a)
        # Force known capture dates, as EXIF would.
        self.db.run("UPDATE files SET taken=? WHERE name='a.jpg'", ("2022-07-02T09:00:00",))
        self.db.run("UPDATE files SET taken=? WHERE name='b.jpg'", ("2022-07-02T18:00:00",))
        self.db.run("UPDATE files SET taken=? WHERE name='c.jpg'", ("2023-01-05T00:00:00",))
        t = browse.timeline(self.db, {})
        self.assertEqual(t["total"], 3)
        self.assertEqual([y["year"] for y in t["years"]], ["2023", "2022"])
        july = t["years"][1]["months"][0]
        self.assertEqual(july["month"], "2022-07")
        self.assertEqual(july["days"], [{"day": "2022-07-02", "count": 2}])
        day = browse.items(self.db, {}, day="2022-07-02")
        self.assertEqual(day["total"], 2)
        self.assertEqual({i["name"] for i in day["items"]}, {"a.jpg", "b.jpg"})

    def test_mtime_fills_taken_when_there_is_no_exif(self):
        self.put(self.a / "plain.jpg", b"x", 1_656_720_000)
        self.add(self.a)
        r = self.row("plain.jpg")
        self.assertTrue(r["taken"].startswith("2022-07-02") or r["taken"].startswith("2022-07-01"))


class Search(unittest.TestCase):
    def test_parse_dates_and_text(self):
        today = date(2027, 1, 1)
        self.assertEqual(search.parse("2024", today)["dates"], [(date(2024, 1, 1), date(2024, 12, 31))])
        self.assertEqual(search.parse("june 2024", today)["dates"], [(date(2024, 6, 1), date(2024, 6, 30))])
        self.assertEqual(search.parse("2024 june", today)["dates"], [(date(2024, 6, 1), date(2024, 6, 30))])
        self.assertEqual(search.parse("2023-07-04", today)["dates"], [(date(2023, 7, 4), date(2023, 7, 4))])
        p = search.parse("july 2022 beach", today)
        self.assertEqual(p["dates"], [(date(2022, 7, 1), date(2022, 7, 31))])
        self.assertEqual(p["text"], ["beach"])
        summer = search.parse("last summer", today)
        self.assertEqual(summer["dates"], [(date(2026, 6, 1), date(2026, 8, 31))])
        self.assertEqual(search.parse("iPhone", today)["text"], ["iPhone"])

    def test_clause_matches_name_folder_camera_place(self):
        w, a = search.clause("iPhone")
        self.assertIn("camera", w)
        self.assertGreaterEqual(a.count("iPhone"), 10)
        self.assertIn("sources", w)
        self.assertIn("labels", w)
        self.assertIn("ocr", w)
        self.assertIn("city", w)
        w, a = search.clause("2022")
        self.assertIn("taken", w)


class Matching(Base):
    def test_search_finds_filename_folder_camera_and_date(self):
        from datetime import datetime
        from photocleanup.sample import _exif
        jpg = b"\xff\xd8" + _exif("iPhone 13", datetime(2022, 5, 6, 7), -33.8568, 151.2153) + b"\xff\xd9"
        self.put(self.a / "Holidays/IMG_9.jpg", jpg)
        self.put(self.a / "notes/scan.jpg", b"no details")
        self.add(self.a)
        self.assertEqual(browse.items(self.db, {"q": "IMG_9"})["total"], 1)
        self.assertEqual(browse.items(self.db, {"q": "Holidays"})["total"], 1)
        self.assertEqual(browse.items(self.db, {"q": "iPhone"})["total"], 1)
        self.assertEqual(browse.items(self.db, {"q": "2022"})["total"], 1)
        self.assertEqual(browse.items(self.db, {"q": "may 2022"})["total"], 1)
        self.assertEqual(browse.items(self.db, {"q": "2022-05-06"})["total"], 1)
        self.assertEqual(browse.items(self.db, {"q": "-33.8568"})["total"], 1)
        self.assertEqual(browse.items(self.db, {"q": "iPhone", "kind": "video"})["total"], 0)
        self.assertEqual(library.items(self.db, "rest", {"q": "Holidays"})["total"], 1)

    def test_later_fields_plug_into_clause(self):
        w, a = search.clause("paris", fields=("name", "city"))
        self.assertIn("city", w)
        self.assertNotIn("camera", w)


class Offline(Base):
    def test_unplugged_drive_stays_in_the_library(self):
        self.put(self.a / "keep.jpg", b"photo-bytes")
        self.put(self.b / "other.jpg", b"other-bytes")
        a, b = self.add(self.a, self.b)
        row = self.row("keep.jpg")
        thumb = self.app.thumbs.dir / f"{row['quick'][:40]}-480.jpg"
        thumb.write_bytes(b"fake-thumb")
        self.a.rename(self.tmp / "gone")
        drives = {d["id"]: d for d in self.app.drive_list()}
        self.assertFalse(drives[a]["connected"])
        self.assertTrue(drives[b]["connected"])
        lib = browse.items(self.db, {})
        names = {i["name"]: i for i in lib["items"]}
        self.assertEqual(lib["total"], 2)
        self.assertTrue(names["keep.jpg"]["offline"])
        self.assertFalse(names["other.jpg"]["offline"])
        detail = browse.item(self.db, row["id"])
        self.assertFalse(detail["original"])
        self.assertIn("Plug in A to open the original.", detail["offline_message"])
        self.assertTrue(self.app.thumbs.have(row["quick"], 480))
        with self.assertRaises(ValueError) as e:
            browse.original_path(self.db, row["id"])
        self.assertIn("Plug in A", str(e.exception))
        (self.tmp / "gone").rename(self.a)
        self.assertTrue(browse.item(self.db, row["id"])["original"])

    def test_prune_keeps_indexed_thumbs_and_drops_orphans_first(self):
        self.put(self.a / "keep.jpg", b"photo-bytes")
        self.add(self.a)
        row = self.row("keep.jpg")
        thumbs = media.Thumbs(self.tmp / "home", cap=80)
        thumbs.keep = lambda: {row["quick"][:40]}
        indexed = thumbs.dir / f"{row['quick'][:40]}-480.jpg"
        orphan = thumbs.dir / f"{'0' * 40}-480.jpg"
        preview = thumbs.dir / f"{row['quick'][:40]}-2048.jpg"
        indexed.write_bytes(b"i" * 40)
        orphan.write_bytes(b"o" * 40)
        preview.write_bytes(b"p" * 40)
        thumbs.prune()
        self.assertTrue(indexed.exists())
        self.assertFalse(orphan.exists())


class CopyOut(Base):
    def test_copy_never_overwrites_or_moves(self):
        self.put(self.a / "pic.jpg", b"original-bytes")
        self.add(self.a)
        dest = self.tmp / "Desktop"
        dest.mkdir()
        (dest / "pic.jpg").write_bytes(b"already-there")
        fid = self.row("pic.jpg")["id"]
        first = export.copy_out(self.db, fid, dest)
        self.assertEqual(first["name"], "pic (2).jpg")
        self.assertEqual((dest / "pic.jpg").read_bytes(), b"already-there")
        self.assertEqual((dest / "pic (2).jpg").read_bytes(), b"original-bytes")
        second = export.copy_out(self.db, fid, dest)
        self.assertEqual(second["name"], "pic (3).jpg")
        self.assertEqual((self.a / "pic.jpg").read_bytes(), b"original-bytes")
        self.assertEqual(sorted(p.name for p in dest.iterdir()), ["pic (2).jpg", "pic (3).jpg", "pic.jpg"])

    def test_unique_path_adds_suffix(self):
        d = self.tmp / "out"
        d.mkdir()
        (d / "a.jpg").write_bytes(b"1")
        self.assertEqual(export.unique_path(d, "a.jpg").name, "a (2).jpg")
        (d / "a (2).jpg").write_bytes(b"2")
        self.assertEqual(export.unique_path(d, "a.jpg").name, "a (3).jpg")


def _ff(*args):
    import subprocess
    subprocess.run(["ffmpeg", "-v", "error", "-y", *map(str, args)], check=True)


def _picture(path, src, q=3):
    path.parent.mkdir(parents=True, exist_ok=True)
    _ff("-f", "lavfi", "-i", src, "-frames:v", "1", "-q:v", str(q), path)
    os.utime(path, (1_600_000_000, 1_600_000_000))
    return path


class SimilarBrowse(Base):
    def scene(self, path, kind="mandel"):
        src = ("mandelbrot=s=1600x1200:start_scale=3:end_scale=3:inner=convergence" if kind == "mandel"
               else "color=0x2a9d8f:s=1600x1200,drawbox=x=100:y=300:w=500:h=500:c=0xe9c46a:t=fill")
        return _picture(path, src)

    def pair(self):
        a = self.scene(self.a / "orig.jpg")
        _ff("-i", a, "-vf", "scale=800:600", "-q:v", "8", self.b / "small.jpg")
        os.utime(self.b / "small.jpg", (1_600_000_000, 1_600_000_000))
        self.scene(self.a / "other.jpg", "box")
        self.add(self.a, self.b)
        return self.row("orig.jpg"), self.row("small.jpg"), self.row("other.jpg")

    def test_similar_photos_stay_in_the_library_and_search(self):
        orig, small, other = self.pair()
        lib = browse.items(self.db, {})
        names = {i["name"]: i for i in lib["items"]}
        self.assertEqual(lib["total"], 3)
        self.assertTrue(names["orig.jpg"]["alike"])
        self.assertTrue(names["small.jpg"]["alike"])
        self.assertFalse(names["other.jpg"]["alike"])
        self.assertEqual(browse.items(self.db, {"q": "small"})["total"], 1)
        self.assertEqual(browse.items(self.db, {"q": "orig"})["items"][0]["name"], "orig.jpg")
        only = browse.items(self.db, {"similar": "yes"})
        self.assertEqual({i["name"] for i in only["items"]}, {"orig.jpg", "small.jpg"})
        rest = browse.items(self.db, {"similar": "no"})
        self.assertEqual({i["name"] for i in rest["items"]}, {"other.jpg"})
        detail = browse.item(self.db, orig["id"])
        self.assertEqual({i["name"] for i in detail["alike_items"]}, {"orig.jpg", "small.jpg"})
        self.assertTrue(any(i["keep"] and i["name"] == "orig.jpg" for i in detail["alike_items"]))
        self.assertEqual(browse.item(self.db, other["id"])["alike_items"], [])
        self.assertEqual(library.counts(self.db, {})["sim"]["count"], 2)


PR3_SCHEMA = """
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
  UNIQUE(source, rel));
CREATE INDEX IF NOT EXISTS f_taken ON files(taken);
CREATE INDEX IF NOT EXISTS f_camera ON files(camera);
CREATE TABLE IF NOT EXISTS keepers(full TEXT PRIMARY KEY, file INTEGER NOT NULL);
"""

MAIN_SCHEMA = """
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
  UNIQUE(source, rel));
CREATE INDEX IF NOT EXISTS f_similar ON files(similar);
CREATE TABLE IF NOT EXISTS keepers(full TEXT PRIMARY KEY, file INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS similar_keepers(grp INTEGER PRIMARY KEY, file INTEGER NOT NULL);
"""


class Migrate(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def seed(self, schema, extra_cols=""):
        import sqlite3
        from photocleanup.db import DB
        home = self.tmp / "home"
        home.mkdir()
        con = sqlite3.connect(home / "library.db")
        con.executescript(schema)
        con.execute("INSERT INTO sources(name, volume, rel, position) VALUES('A','vol','',0)")
        cols = "source, rel, dir, name, ext, size, mtime, kind, taken, camera, item_size" + extra_cols
        vals = "1, 'a.jpg', '', 'a.jpg', '.jpg', 12, 1600000000000000000, 'photo', '2022-07-02T09:00:00', 'iPhone', 12"
        if extra_cols:
            vals += ", 'abcd', 1"
        con.execute(f"INSERT INTO files({cols}) VALUES({vals})")
        con.commit()
        con.close()
        return DB(home)

    def check(self, db):
        cols = {r["name"] for r in db.all("PRAGMA table_info(files)")}
        self.assertTrue({"camera", "lat", "lon", "meta", "phash", "similar"} <= cols)
        tables = {r["name"] for r in db.all("SELECT name FROM sqlite_master WHERE type='table'")}
        self.assertIn("similar_keepers", tables)
        indexes = {r["name"] for r in db.all("SELECT name FROM sqlite_master WHERE type='index'")}
        self.assertTrue({"f_similar", "f_taken", "f_camera"} <= indexes)
        self.assertEqual(browse.count(db), 1)
        self.assertEqual(browse.timeline(db, {})["total"], 1)
        self.assertEqual(browse.items(db, {"q": "iPhone"})["total"], 1)
        db.con.close()

    def test_opens_an_index_from_the_library_branch(self):
        self.check(self.seed(PR3_SCHEMA))

    def test_opens_an_index_from_main_with_similar(self):
        self.check(self.seed(MAIN_SCHEMA, extra_cols=", phash, similar"))


if __name__ == "__main__":
    unittest.main()
