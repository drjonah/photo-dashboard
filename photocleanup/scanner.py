"""Read-only scanning. Never writes, renames or deletes anything on a drive."""
import os
import stat
import threading
from datetime import datetime

from . import albums, drives, events, library, media

SKIP_DIRS = {"$recycle.bin", "system volume information", drives.TRASH.casefold()}
SKIP_SUFFIX = (".photoslibrary", ".photolibrary", ".aplibrary", ".app")
DATALESS = 0x40000000  # iCloud placeholder whose contents aren't on this Mac


class Stopped(Exception):
    pass


class Scan(threading.Thread):
    def __init__(self, db, source_id, done=None):
        super().__init__(daemon=True)
        self.db, self.sid, self.done = db, source_id, done
        self.stop = threading.Event()
        self.phase, self.n, self.total, self.errors, self.error = "Looking for files", 0, 0, 0, None

    def status(self):
        return {"phase": self.phase, "done": self.n, "total": self.total, "errors": self.errors}

    def check(self):
        if self.stop.is_set():
            raise Stopped

    def _drive_gone(self, root):
        if not drives.present(root):
            raise RuntimeError("The drive was unplugged. Plug it in and scan again to carry on.")

    def _state(self, state):
        self.db.run("UPDATE sources SET scan_state=? WHERE id=?", (state, self.sid))

    def run(self):
        try:
            self._state("scanning")
            self.scan()
            self.db.run("UPDATE sources SET scan_state='done', last_scan=?, last_errors=? WHERE id=?",
                        (datetime.now().isoformat()[:19], self.errors, self.sid))
        except Stopped:
            self._state("paused")
        except Exception as e:
            self.error = str(e) or type(e).__name__
            self._state("failed")
        finally:
            if self.done:
                self.done(self)

    def scan(self):
        src = self.db.one("SELECT * FROM sources WHERE id=?", (self.sid,))
        root = drives.root(src, fresh=True)
        if not root:
            raise RuntimeError("The drive isn't plugged in.")
        total, used = drives.usage(root)
        self.db.run("UPDATE sources SET total_bytes=?, used_bytes=? WHERE id=?", (total, used, self.sid))
        found, unread = self.walk(root)
        dirs = self.read(root, found)
        self.prune(src, root, {f[0] for f in found}, unread, dirs)
        library.apply_rules(self.db, self.sid)
        for d in dirs:
            library.bundle(self.db, self.sid, d)
        self.confirm()
        library.regroup(self.db)
        self.fingerprint()
        library.regroup_similar(self.db)
        albums.sync(self.db)
        events.recompute(self.db)

    def walk(self, root):
        """List media files. Folders that can't be read are reported, not treated as empty."""
        skip = {r["dir"] for r in self.db.all(
            "SELECT dir FROM rules WHERE source=? AND rule='skip'", (self.sid,))}
        dev, found, unread, stack = os.stat(root).st_dev, [], [], [""]
        while stack:
            self.check()
            rel = stack.pop()
            try:
                with os.scandir(os.path.join(root, rel)) as it:
                    entries = list(it)
            except OSError:
                if not rel:
                    raise RuntimeError("macOS didn't let the app read this drive. Check Privacy & Security, "
                                       "Files and Folders.")
                unread.append(rel)
                self.errors += 1
                continue
            for e in entries:
                p = f"{rel}/{e.name}" if rel else e.name
                try:
                    p.encode()
                    if e.name.startswith(".") or e.is_symlink():
                        continue
                    st = e.stat(follow_symlinks=False)
                    if stat.S_ISDIR(st.st_mode):
                        low = e.name.casefold()
                        if low not in SKIP_DIRS and not low.endswith(SKIP_SUFFIX) \
                                and p not in skip and st.st_dev == dev:
                            stack.append(p)
                    elif stat.S_ISREG(st.st_mode) and os.path.splitext(e.name)[1].lower() in media.KNOWN \
                            and not getattr(st, "st_flags", 0) & DATALESS:
                        found.append((p, st.st_size, st.st_mtime_ns))
                        self.n = self.total = len(found)
                except (OSError, UnicodeEncodeError):
                    self.errors += 1
                    unread.append(p)
        return found, unread

    def read(self, root, found):
        """Fingerprint new and changed files only. Returns the folders that changed."""
        known = {r["rel"]: (r["size"], r["mtime"]) for r in self.db.all(
            "SELECT rel, size, mtime FROM files WHERE source=? AND state='ok'", (self.sid,))}
        self.reread(root)
        new = [f for f in found if known.get(f[0]) != f[1:]]
        self.phase, self.n, self.total = "Reading photos", 0, len(new)
        dirs, batch = set(), []

        def flush():
            with self.db:
                for row in batch:
                    # A changed file starts over: old hash, old decision and old group are dropped.
                    self.db.con.execute(
                        "INSERT INTO files(source,rel,dir,name,ext,size,mtime,quick,kind,shot,taken,width,"
                        "height,duration,camera,lat,lon,meta) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(source,rel) DO UPDATE SET "
                        "size=excluded.size, mtime=excluded.mtime, quick=excluded.quick, kind=excluded.kind, "
                        "shot=excluded.shot, taken=excluded.taken, width=excluded.width, height=excluded.height, "
                        "duration=excluded.duration, camera=excluded.camera, lat=excluded.lat, lon=excluded.lon, "
                        "meta=excluded.meta, full=NULL, phash=NULL, similar=NULL, decision=NULL, parent=NULL, members='', "
                        "copies=1, is_extra=0, safe_extra=0, keeper=NULL, state='ok'", row)
            batch.clear()

        for rel, size, mtime in new:
            try:
                self.check()
            except Stopped:
                flush()
                raise
            path, (folder, name) = os.path.join(root, rel), os.path.split(rel)
            ext = os.path.splitext(name)[1].lower()
            try:
                quick = media.quick_hash(path, size)
                i = media.info(path, ext, mtime)
            except Exception:
                self.errors += 1
                if not drives.present(root):
                    flush()
                    raise RuntimeError("The drive was unplugged. Plug it in and scan again to carry on.")
                continue
            kind = "photo" if ext in media.PHOTO else "video" if ext in media.VIDEO else "sidecar"
            batch.append((self.sid, rel, folder, name, ext, size, mtime, quick, kind, i["shot"], i["taken"],
                          i["width"], i["height"], i["duration"], i["camera"], i["lat"], i["lon"], media.META))
            dirs.add(folder)
            self.n += 1
            if len(batch) >= 40:
                flush()
        flush()
        # Folders whose files were read in a scan that was paused before grouping finished.
        dirs |= {r["dir"] for r in self.db.all(
            "SELECT DISTINCT dir FROM files WHERE source=? AND state='ok' AND parent IS NULL AND members=''",
            (self.sid,))}
        return dirs

    def reread(self, root):
        """Fill in details an older version didn't read. Choices already made are kept."""
        old = self.db.all("SELECT id, rel, ext, size, mtime FROM files WHERE source=? AND state='ok' AND meta<?",
                          (self.sid, media.META))
        self.phase, self.n, self.total = "Reading photo details", 0, len(old)
        for r in old:
            self.check()
            path = os.path.join(root, r["rel"])
            try:
                st = os.stat(path)
                if (st.st_size, st.st_mtime_ns) == (r["size"], r["mtime"]):
                    i = media.info(path, r["ext"], r["mtime"])
                    self.db.run("UPDATE files SET camera=?, lat=?, lon=?, shot=?, width=?, height=?, taken=?, meta=? WHERE id=?",
                                (i["camera"], i["lat"], i["lon"], i["shot"], i["width"], i["height"], i["taken"],
                                 media.META, r["id"]))
            except Exception:
                self._drive_gone(root)
                self.errors += 1
            self.n += 1

    def prune(self, src, root, seen, unread, dirs):
        """Forget files that are gone, but only when the drive was really readable."""
        if drives.root(src, fresh=True) != root:
            raise RuntimeError("The drive was unplugged during the scan.")
        with self.db:
            for r in self.db.all("SELECT id, rel, dir FROM files WHERE source=? AND state='ok'", (self.sid,)):
                if r["rel"] not in seen and not any(drives.inside(r["rel"], u) for u in unread):
                    self.db.con.execute("DELETE FROM files WHERE id=?", (r["id"],))
                    dirs.add(r["dir"])

    def confirm(self):
        """Read files that look alike from start to finish, on every plugged-in drive."""
        roots = {s["id"]: drives.root(s) for s in self.db.all("SELECT * FROM sources")}
        todo = [r for r in self.db.all(
            "SELECT id, source, rel, size, mtime FROM files WHERE state='ok' AND full IS NULL AND quick IN "
            "(SELECT quick FROM files WHERE state='ok' GROUP BY quick HAVING COUNT(*)>1) ORDER BY source, rel")
            if roots.get(r["source"])]
        self.phase, self.n, self.total = "Checking duplicates", 0, len(todo)
        for r in todo:
            self.check()
            path = os.path.join(roots[r["source"]], r["rel"])
            try:
                st = os.stat(path)
                if (st.st_size, st.st_mtime_ns) == (r["size"], r["mtime"]):
                    full = media.full_hash(path, lambda _: self.check())
                    self.db.run("UPDATE files SET full=? WHERE id=? AND size=? AND mtime=?",
                                (full, r["id"], r["size"], r["mtime"]))
            except OSError:
                self._drive_gone(roots.get(r["source"]))
                self.errors += 1
            self.n += 1

    def fingerprint(self):
        """pHash photos that don't have one yet, on every plugged-in drive."""
        roots = {s["id"]: drives.root(s) for s in self.db.all("SELECT * FROM sources")}
        todo = [r for r in self.db.all(
            "SELECT id, source, rel, ext, size, mtime FROM files WHERE state='ok' AND parent IS NULL "
            "AND kind='photo' AND (phash IS NULL OR length(phash)<22) ORDER BY source, rel")
            if roots.get(r["source"])]
        self.phase, self.n, self.total = "Comparing photos", 0, len(todo)
        for r in todo:
            self.check()
            path = os.path.join(roots[r["source"]], r["rel"])
            try:
                st = os.stat(path)
                if (st.st_size, st.st_mtime_ns) == (r["size"], r["mtime"]):
                    digest = media.phash(path, r["ext"])
                    if digest:
                        self.db.run("UPDATE files SET phash=? WHERE id=? AND size=? AND mtime=?",
                                    (digest, r["id"], r["size"], r["mtime"]))
            except OSError:
                self._drive_gone(roots.get(r["source"]))
                self.errors += 1
            self.n += 1


class Scanner:
    def __init__(self, db):
        self.db, self.jobs, self.last_error = db, {}, {}
        # A scan that was running when the app closed can simply be resumed.
        db.run("UPDATE sources SET scan_state='paused' WHERE scan_state='scanning'")

    def start(self, sid):
        with self.db.lock:
            if sid in self.jobs:
                return
            self.last_error.pop(sid, None)
            job = self.jobs[sid] = Scan(self.db, sid, self._done)
        job.start()

    def _done(self, job):
        with self.db.lock:
            self.jobs.pop(job.sid, None)
            if job.error:
                self.last_error[job.sid] = job.error

    def pause(self, sid):
        if job := self.jobs.get(sid):
            job.stop.set()

    def status(self, sid):
        job = self.jobs.get(sid)
        return job.status() if job else None
