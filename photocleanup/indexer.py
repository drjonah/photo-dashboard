"""Background Vision, place names and optional CLIP embeddings. Reads photos; never writes them."""
import json
import os
import threading
import time
from datetime import datetime

from . import albums, clipsearch, drives, events, library, places, vision

ITEM = library.ITEM


def labels_text(labels):
    names = []
    for x in labels or []:
        name = (x.get("name") if isinstance(x, dict) else str(x)).replace("_", " ")
        if name:
            names.append(name)
    return " ".join(names)


def sync_search_columns(db):
    """Copy Vision and place names onto files so search.clause can read them."""
    with db:
        db.con.execute(
            "UPDATE files SET city=(SELECT city FROM places WHERE file=files.id), "
            "region=(SELECT region FROM places WHERE file=files.id), "
            "country=(SELECT country FROM places WHERE file=files.id) "
            "WHERE id IN (SELECT file FROM places)")
        for r in db.con.execute("SELECT file, labels, ocr FROM vision"):
            labels = []
            try:
                labels = json.loads(r["labels"] or "[]")
            except (TypeError, ValueError):
                labels = []
            db.con.execute("UPDATE files SET labels=?, ocr=? WHERE id=?",
                           (labels_text(labels), r["ocr"] or "", r["file"]))


def refresh_fts(db, file_id):
    r = db.one(f"SELECT f.id, f.name, f.camera, f.taken, p.city, p.region, p.country, v.labels, v.ocr "
               f"FROM files f LEFT JOIN places p ON p.file=f.id LEFT JOIN vision v ON v.file=f.id "
               f"WHERE f.id=?", (file_id,))
    db.run("DELETE FROM smart_fts WHERE rowid=?", (file_id,))
    if not r:
        return
    labels = []
    try:
        labels = json.loads(r["labels"] or "[]")
    except ValueError:
        labels = []
    place = " ".join(x for x in (r["city"], r["region"], r["country"]) if x)
    db.run("INSERT INTO smart_fts(rowid, name, camera, taken, place, labels, ocr) VALUES(?,?,?,?,?,?,?)",
           (file_id, r["name"] or "", r["camera"] or "", r["taken"] or "", place,
            labels_text(labels), r["ocr"] or ""))


def drop_orphans(db):
    with db:
        for table in ("vision", "places", "clip"):
            db.con.execute(f"DELETE FROM {table} WHERE file NOT IN (SELECT id FROM files)")
        db.con.execute("DELETE FROM smart_fts WHERE rowid NOT IN (SELECT id FROM files)")


class Indexer:
    """Runs after a scan. Incremental, pausable, and safe to start again."""

    def __init__(self, db, thumbs=None):
        self.db, self.thumbs = db, thumbs
        self.stop = threading.Event()
        self.thread = None
        self.phase, self.n, self.total, self.error = "Idle", 0, 0, None
        self.lock = threading.Lock()
        self.clip_on = db.setting("clip_enabled", "0") == "1"
        self.vision_s = self.clip_s = 0.0
        self.vision_n = self.clip_n = 0
        self.again = False

    def status(self):
        running = bool(self.thread and self.thread.is_alive())
        return {"running": running, "paused": self.stop.is_set() and not running,
                "phase": self.phase, "done": self.n, "total": self.total, "error": self.error,
                "clip": clipsearch.status(self.db.home, self.clip_on),
                "vision_avg_s": (self.vision_s / self.vision_n) if self.vision_n else None,
                "clip_avg_s": (self.clip_s / self.clip_n) if self.clip_n else None}

    def start(self):
        with self.lock:
            if self.thread and self.thread.is_alive():
                self.again = True  # a scan finished while we were already reading
                return
            self.stop.clear()
            self.error = None
            self.again = False
            self.thread = threading.Thread(target=self.run, daemon=True)
            self.thread.start()

    def pause(self):
        self.stop.set()

    def _pending(self):
        if self._todo_places() or self._todo_vision():
            return True
        return bool(self.clip_on and clipsearch.ready(self.db.home) and self._todo_clip())

    def run(self):
        try:
            while not self.stop.is_set():
                self.again = False
                drop_orphans(self.db)
                sync_search_columns(self.db)
                self._places()
                if self.stop.is_set():
                    return
                self._vision()
                if self.stop.is_set():
                    return
                if self.clip_on and clipsearch.ready(self.db.home):
                    self._clip()
                if self.stop.is_set():
                    return
                if not self.again and not self._pending():
                    break
            albums.sync(self.db)
            events.recompute(self.db)
            if not self.stop.is_set():
                self.phase = "Idle"
        except Exception as e:
            self.error = str(e) or type(e).__name__
            self.phase = "Failed"

    def _todo_places(self):
        return self.db.all(
            f"SELECT f.id, f.lat, f.lon FROM files f LEFT JOIN places p ON p.file=f.id "
            f"WHERE {ITEM} AND f.lat IS NOT NULL AND p.file IS NULL")

    def _todo_vision(self):
        return self.db.all(
            f"SELECT f.id, f.source, f.rel, f.kind, f.quick FROM files f "
            f"LEFT JOIN vision v ON v.file=f.id WHERE {ITEM} AND f.kind IN ('photo','video') "
            f"AND (v.file IS NULL OR v.quick IS NOT f.quick)")

    def _todo_clip(self):
        return self.db.all(
            f"SELECT f.id, f.source, f.rel, f.kind, f.quick FROM files f "
            f"LEFT JOIN clip c ON c.file=f.id WHERE {ITEM} AND f.kind IN ('photo','video') "
            f"AND (c.file IS NULL OR c.quick IS NOT f.quick)")

    def _places(self):
        rows = self._todo_places()
        self.phase, self.n, self.total = "Naming places", 0, len(rows)
        for r in rows:
            if self.stop.is_set():
                return
            hit = places.lookup(r["lat"], r["lon"])
            with self.db:
                if hit:
                    self.db.con.execute(
                        "INSERT OR REPLACE INTO places(file,city,region,country,cc) VALUES(?,?,?,?,?)",
                        (r["id"], hit["city"], hit["region"], hit["country"], hit["cc"]))
                    self.db.con.execute("UPDATE files SET city=?, region=?, country=? WHERE id=?",
                                        (hit["city"], hit["region"], hit["country"], r["id"]))
                else:
                    self.db.con.execute(
                        "INSERT OR REPLACE INTO places(file,city,region,country,cc) VALUES(?,?,?,?,?)",
                        (r["id"], None, None, None, None))
                    self.db.con.execute("UPDATE files SET city=NULL, region=NULL, country=NULL WHERE id=?",
                                        (r["id"],))
            refresh_fts(self.db, r["id"])
            self.n += 1

    def _file_path(self, row):
        src = self.db.one("SELECT * FROM sources WHERE id=?", (row["source"],))
        root = src and drives.root(src)
        if not root:
            return None
        path = os.path.join(root, row["rel"])
        return path if os.path.isfile(path) else None

    def _vision(self):
        try:
            vision.ensure_helper(self.db.home)
        except vision.VisionError as e:
            self.error = str(e)
            return
        rows = self._todo_vision()
        self.phase, self.n, self.total = "Reading photos", 0, len(rows)
        work = self.db.home / "vision-tmp"
        work.mkdir(parents=True, exist_ok=True)
        for r in rows:
            if self.stop.is_set():
                return
            path = self._file_path(r)
            if not path:
                self.n += 1
                continue
            tmp, cleanup = None, False
            t0 = time.monotonic()
            try:
                src, cleanup = vision.prepare_image(path, r["kind"], work)
                if not src:
                    raise vision.VisionError("no keyframe")
                got = vision.analyze(self.db.home, src)
                with self.db:
                    self.db.con.execute(
                        "INSERT OR REPLACE INTO vision(file,quick,labels,ocr,at) VALUES(?,?,?,?,?)",
                        (r["id"], r["quick"], json.dumps(got["labels"]), got["ocr"],
                         datetime.now().isoformat()[:19]))
                    self.db.con.execute("UPDATE files SET labels=?, ocr=? WHERE id=?",
                                        (labels_text(got["labels"]), got["ocr"], r["id"]))
                refresh_fts(self.db, r["id"])
                self.vision_s += time.monotonic() - t0
                self.vision_n += 1
            except Exception:
                with self.db:
                    self.db.con.execute(
                        "INSERT OR REPLACE INTO vision(file,quick,labels,ocr,at) VALUES(?,?,?,?,?)",
                        (r["id"], r["quick"], "[]", "", datetime.now().isoformat()[:19]))
                    self.db.con.execute("UPDATE files SET labels='', ocr='' WHERE id=?", (r["id"],))
            finally:
                if cleanup and src:
                    try:
                        os.unlink(src)
                    except OSError:
                        pass
            self.n += 1

    def _thumb_or_file(self, row, path):
        if self.thumbs and row["quick"]:
            p = self.thumbs.get(row["quick"], 480, path, row["kind"])
            if p:
                return str(p)
        return path

    def _clip(self):
        rows = self._todo_clip()
        self.phase, self.n, self.total = "Understanding photos", 0, len(rows)
        for r in rows:
            if self.stop.is_set():
                return
            path = self._file_path(r)
            if not path:
                self.n += 1
                continue
            t0 = time.monotonic()
            try:
                src = self._thumb_or_file(r, path)
                vec = clipsearch.embed_image(self.db.home, src)
                with self.db:
                    self.db.con.execute(
                        "INSERT OR REPLACE INTO clip(file,quick,dim,embedding) VALUES(?,?,?,?)",
                        (r["id"], r["quick"], len(vec), clipsearch.pack(vec)))
                self.clip_s += time.monotonic() - t0
                self.clip_n += 1
            except Exception as e:
                self.error = str(e) or type(e).__name__
            self.n += 1
