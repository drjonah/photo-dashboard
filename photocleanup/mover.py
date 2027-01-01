"""The only code that changes files on a drive.

Rules it follows:
- Marked files are moved to a To Delete folder on their own drive, never straight deleted.
- A copy is only moved after both it and the copy being kept were read in full and match.
- A photo with no other copy is only moved if the person approved that separately.
- Nothing is ever overwritten.
- Each move is written to the journal first, so a crash can't lose track of a file.
"""
import ctypes
import errno
import os
import stat
import threading
from collections import defaultdict
from datetime import datetime

from . import albums, drives, events, library, media

_libc = ctypes.CDLL(None, use_errno=True)


class Hold(Exception):
    """This item stays where it is; the message says why."""


def now():
    return datetime.now().isoformat()[:19]


def rename_new(src, dst):
    """Rename that refuses to replace an existing file."""
    if hasattr(_libc, "renamex_np"):
        if _libc.renamex_np(os.fsencode(src), os.fsencode(dst), 4) == 0:  # RENAME_EXCL
            return
        e = ctypes.get_errno()
        if e not in (errno.ENOTSUP, errno.EINVAL):
            raise OSError(e, os.strerror(e), dst)
    if os.path.lexists(dst):
        raise FileExistsError(errno.EEXIST, "File exists", dst)
    os.rename(src, dst)


def within(root, rel):
    """Join and make sure no symlink leads outside the drive folder."""
    path = os.path.join(root, rel)
    real_root = os.path.realpath(root)
    parent = os.path.realpath(os.path.dirname(path))
    if parent != real_root and not parent.startswith(real_root.rstrip("/") + "/"):
        raise Hold("The folder now points somewhere else")
    return path


def review(db):
    """Sort everything marked into: has another copy, last copy, or waiting for a drive."""
    marked = db.all(f"SELECT * FROM files WHERE {library.ITEM} AND decision='delete'")
    ids = {m["id"] for m in marked}
    parts = defaultdict(list)
    for r in db.all(f"SELECT * FROM files WHERE state='ok' AND parent IN "
                    f"(SELECT id FROM files WHERE {library.ITEM} AND decision='delete')"):
        parts[r["parent"]].append(r)
    copies = defaultdict(list)
    for r in db.all(f"SELECT * FROM files WHERE state='ok' AND full IN (SELECT full FROM files WHERE state='ok' "
                    f"AND (id IN (SELECT id FROM files WHERE {library.ITEM} AND decision='delete') OR parent IN "
                    f"(SELECT id FROM files WHERE {library.ITEM} AND decision='delete')))"):
        if (r["parent"] or r["id"]) not in ids:
            copies[r["full"]].append(r)
    roots = {s["id"]: drives.root(s) for s in db.all("SELECT * FROM sources")}
    out = []
    for m in marked:
        files = [m, *parts[m["id"]]]
        others = [copies.get(f["full"], []) if f["full"] else [] for f in files]
        last = any(not o for o in others)
        need = set()
        if not roots.get(m["source"]):
            need.add(m["source"])
        if not last:
            for o in others:
                if not any(roots.get(c["source"]) for c in o):
                    need.add(o[0]["source"])
        cls = "waiting" if need else "copy" if not last else "last_shot" if m["shot"] else "last"
        out.append({"item": m, "files": files, "others": others, "class": cls, "last": last, "need": sorted(need)})
    return out


def summary(db):
    rows = review(db)
    out = {k: {"count": 0, "bytes": 0} for k in ("copy", "last", "last_shot", "waiting")}
    need = set()
    for r in rows:
        size = r["item"]["item_size"]
        out[r["class"]]["count"] += 1
        out[r["class"]]["bytes"] += size
        need |= set(r["need"])
    for k in ("copy", "last", "last_shot", "waiting"):
        these = sorted((r["item"] for r in rows if r["class"] == k), key=lambda i: i["taken"] or "")
        out[k]["items"] = [library.public(i) for i in these[:300]]
        out[k]["ids"] = [i["id"] for i in these]
    return out | {"need": sorted(need)}


class Job(threading.Thread):
    def __init__(self, name, work, total):
        super().__init__(daemon=True)
        self.label, self.work, self.total = name, work, total
        self.n, self.bytes, self.held, self.finished = 0, 0, [], False
        self.stop = threading.Event()

    def run(self):
        try:
            self.work(self)
        except Exception as e:
            self.held.append({"path": "", "why": f"Stopped early: {e}"})
        self.finished = True

    def status(self):
        return {"label": self.label, "done": self.n, "total": self.total, "bytes": self.bytes,
                "held": self.held[:200], "held_count": len(self.held), "finished": self.finished}


class Mover:
    def __init__(self, db):
        self.db, self.job = db, None
        self.recover()

    def busy(self):
        return self.job is not None and not self.job.finished

    def start(self, name, work, total):
        with self.db.lock:
            if self.busy():
                raise ValueError("Wait for the current job to finish.")
            self.job = Job(name, work, total)
            self.job.start()

    def _sources(self):
        return {s["id"]: s for s in self.db.all("SELECT * FROM sources")}

    def _log(self, action, drive, path, size, detail=""):
        self.db.con.execute("INSERT INTO log(at,action,drive,path,size,detail) VALUES(?,?,?,?,?,?)",
                            (now(), action, drive, path, size, detail))

    def recover(self):
        """Settle moves that were interrupted, by looking at where each file actually is."""
        for t in self.db.all("SELECT * FROM trash WHERE status IN ('moving','restoring','emptying')"):
            src = self.db.one("SELECT * FROM sources WHERE id=?", (t["source"],))
            root = src and drives.root(src, fresh=True)
            if not root:
                continue  # settled the next time the drive is here
            here = os.path.lexists(os.path.join(root, t["rel"]))
            there = os.path.lexists(os.path.join(root, t["trash_rel"]))
            with self.db:
                if there:
                    self.db.con.execute("UPDATE trash SET status='moved' WHERE id=?", (t["id"],))
                    self.db.con.execute("UPDATE files SET state='trashed' WHERE id=?", (t["file"],))
                elif t["status"] == "emptying":
                    self.db.con.execute("UPDATE trash SET status='emptied' WHERE id=?", (t["id"],))
                elif here:
                    self.db.con.execute("UPDATE trash SET status='restored' WHERE id=?", (t["id"],))
                    self.db.con.execute("UPDATE files SET state='ok' WHERE id=?", (t["file"],))
        library.regroup(self.db)
        library.regroup_similar(self.db)
        albums.sync(self.db)
        events.recompute(self.db)

    # ---- marked files -> To Delete ----

    def move(self, expected, allow_last, allow_shots):
        rows = review(self.db)
        ready = [r for r in rows if r["class"] == "copy" or (r["class"] == "last" and allow_last)
                 or (r["class"] == "last_shot" and allow_shots)]
        if len(ready) != expected:
            raise ValueError("The list changed since you looked. Check the new total and try again.")
        if not ready:
            raise ValueError("Nothing is ready to move.")
        approved = {r["item"]["id"] for r in ready if r["last"]}
        self.start("Moving to To Delete", lambda job: self._move(job, ready, approved), len(ready))

    def _move(self, job, ready, approved):
        sources, checked = self._sources(), {}
        batch = {r["item"]["id"] for r in ready}
        for r in ready:
            if job.stop.is_set():
                break
            item = r["item"]
            try:
                self._move_item(item["id"], sources, batch, approved, checked)
                job.bytes += item["item_size"]
            except (Hold, OSError) as e:
                why = str(e) if isinstance(e, Hold) else (e.strerror or "The file couldn't be read")
                job.held.append({"path": f"{sources[item['source']]['name']} / {item['rel']}", "why": why})
            job.n += 1
        library.regroup(self.db)
        library.regroup_similar(self.db)
        albums.sync(self.db)
        events.recompute(self.db)

    def _verify(self, f, root, checked):
        """Read a file in full and make sure it is still what the scan saw."""
        path = within(root, f["rel"])
        st = os.lstat(path)
        if not stat.S_ISREG(st.st_mode) or (st.st_size, st.st_mtime_ns) != (f["size"], f["mtime"]):
            raise Hold("It changed since the last scan. Scan the drive again")
        if f["id"] not in checked:
            checked[f["id"]] = media.full_hash(path)
        return path, st, checked[f["id"]]

    def _move_item(self, item_id, sources, batch, approved, checked):
        db = self.db
        item = db.one(f"SELECT * FROM files WHERE id=? AND {library.ITEM}", (item_id,))
        if not item or item["decision"] != "delete":
            raise Hold("It is no longer marked")
        if item["protected"]:
            raise Hold("It is in a protected folder")
        files = [item, *db.all("SELECT * FROM files WHERE parent=? AND state='ok'", (item_id,))]
        root = drives.root(sources[item["source"]])
        if not root:
            raise Hold("The drive isn't plugged in")
        plan = []
        for f in files:
            if item_id in approved:
                path = within(root, f["rel"])
                st = os.lstat(path)
                if not stat.S_ISREG(st.st_mode) or (st.st_size, st.st_mtime_ns) != (f["size"], f["mtime"]):
                    raise Hold("It changed since the last scan. Scan the drive again")
                plan.append((f, path, "last"))
                continue
            path, st, digest = self._verify(f, root, checked)
            if digest != f["full"]:
                raise Hold("It changed since the last scan. Scan the drive again")
            why = "The kept copy couldn't be checked"
            for c in db.all("SELECT * FROM files WHERE state='ok' AND full=? AND id!=?", (f["full"], f["id"])):
                owner = c["parent"] or c["id"]
                if owner in batch or owner == item_id or db.one(
                        "SELECT 1 FROM files WHERE id=? AND decision='delete'", (owner,)):
                    continue
                croot = drives.root(sources[c["source"]])
                if not croot:
                    why = "The kept copy's drive isn't plugged in"
                    continue
                try:
                    _, cst, cdigest = self._verify(c, croot, checked)
                except (Hold, OSError):
                    continue
                if cdigest == digest and (cst.st_dev, cst.st_ino) != (st.st_dev, st.st_ino):
                    break
            else:
                raise Hold(why)
            plan.append((f, path, "copy"))
        self._rename_all(plan, item, root, sources[item["source"]]["name"])

    def _rename_all(self, plan, item, root, drive):
        done = []
        try:
            for f, path, reason in plan:
                trash_rel = self._free_name(root, f["rel"])
                dst = within(root, trash_rel)
                with self.db:
                    tid = self.db.con.execute(
                        "INSERT INTO trash(file,item,source,rel,trash_rel,size,full,reason,status,at) "
                        "VALUES(?,?,?,?,?,?,?,?,'moving',?)",
                        (f["id"], item["id"], f["source"], f["rel"], trash_rel, f["size"], f["full"],
                         reason, now())).lastrowid
                try:
                    rename_new(path, dst)
                except OSError:
                    self.db.run("DELETE FROM trash WHERE id=?", (tid,))
                    raise
                done.append((tid, f, path, dst))
                with self.db:
                    self.db.con.execute("UPDATE trash SET status='moved' WHERE id=?", (tid,))
                    self.db.con.execute("UPDATE files SET state='trashed' WHERE id=?", (f["id"],))
                    self._log("Moved to To Delete", drive, f["rel"], f["size"],
                              "Another copy was checked" if reason == "copy" else "No other copy, approved")
        except OSError:
            for tid, f, path, dst in reversed(done):  # keep a photo and its video together
                rename_new(dst, path)
                with self.db:
                    self.db.con.execute("UPDATE trash SET status='restored' WHERE id=?", (tid,))
                    self.db.con.execute("UPDATE files SET state='ok' WHERE id=?", (f["id"],))
                    self._log("Put back", drive, f["rel"], f["size"], "Part of the item couldn't be moved")
            raise

    @staticmethod
    def _free_name(root, rel):
        stem, ext = os.path.splitext(rel)
        n = 1
        while True:
            t = f"{drives.TRASH}/{stem}{f' ({n})' if n > 1 else ''}{ext}"
            os.makedirs(os.path.dirname(os.path.join(root, t)), exist_ok=True)
            if not os.path.lexists(os.path.join(root, t)):
                return t
            n += 1

    # ---- To Delete -> back, or gone ----

    def trash(self):
        """What is in To Delete now, and which files no longer have a copy elsewhere."""
        sources = self._sources()
        rows = self.db.all("SELECT * FROM trash WHERE status='moved' ORDER BY id DESC")
        roots = {i: drives.root(s) for i, s in sources.items()}
        safe = self._still_copied(rows, roots)
        out = {"count": 0, "bytes": 0, "last": 0, "waiting": 0, "ready": 0, "ready_bytes": 0, "items": []}
        for t in rows:
            out["count"] += 1
            out["bytes"] += t["size"]
            if not roots.get(t["source"]):
                out["waiting"] += 1
            else:
                out["ready"] += 1
                out["ready_bytes"] += t["size"]
                out["last"] += t["id"] not in safe
            if len(out["items"]) < 300:
                out["items"].append({"id": t["id"], "file": t["file"], "item": t["item"], "source": t["source"],
                                     "rel": t["rel"], "size": t["size"], "last": t["id"] not in safe,
                                     "at": t["at"]})
        return out

    def _still_copied(self, rows, roots):
        """Trash ids whose content is in a file that is on a plugged-in drive right now."""
        safe, seen = set(), {}
        for t in rows:
            if not t["full"]:
                continue
            if t["full"] not in seen:
                ok = False
                for c in self.db.all("SELECT source, rel, size, mtime FROM files WHERE state='ok' AND full=?",
                                     (t["full"],)):
                    try:
                        st = os.lstat(os.path.join(roots[c["source"]], c["rel"]))
                        ok = stat.S_ISREG(st.st_mode) and (st.st_size, st.st_mtime_ns) == (c["size"], c["mtime"])
                    except (OSError, TypeError, KeyError):
                        continue
                    if ok:
                        break
                seen[t["full"]] = ok
            if seen[t["full"]]:
                safe.add(t["id"])
        return safe

    def restore(self, ids=None):
        rows = self.db.all("SELECT * FROM trash WHERE status='moved' ORDER BY id")
        if ids is not None:
            items = {t["item"] for t in rows if t["id"] in set(ids)}
            rows = [t for t in rows if t["item"] in items]
        if not rows:
            raise ValueError("Nothing to restore.")
        self.start("Restoring", lambda job: self._restore(job, rows), len(rows))

    def _restore(self, job, rows):
        sources = self._sources()
        for t in rows:
            src = sources[t["source"]]
            root = drives.root(src)
            try:
                if not root:
                    raise Hold("The drive isn't plugged in")
                src_path = within(root, t["trash_rel"])
                os.makedirs(os.path.dirname(os.path.join(root, t["rel"])), exist_ok=True)
                dst = within(root, t["rel"])
                self.db.run("UPDATE trash SET status='restoring' WHERE id=?", (t["id"],))
                try:
                    rename_new(src_path, dst)
                except OSError:
                    self.db.run("UPDATE trash SET status='moved' WHERE id=?", (t["id"],))
                    raise
                with self.db:
                    self.db.con.execute("UPDATE trash SET status='restored' WHERE id=?", (t["id"],))
                    self.db.con.execute("UPDATE files SET state='ok', decision=CASE WHEN parent IS NULL THEN 'keep' "
                                        "END WHERE id=?", (t["file"],))
                    self._log("Restored", src["name"], t["rel"], t["size"])
                job.bytes += t["size"]
                self._tidy(root, t["trash_rel"])
            except FileExistsError:
                job.held.append({"path": f"{src['name']} / {t['rel']}", "why": "A file with that name is there now"})
            except (Hold, OSError) as e:
                job.held.append({"path": f"{src['name']} / {t['rel']}", "why": str(e)})
            job.n += 1
        library.regroup(self.db)
        library.regroup_similar(self.db)
        albums.sync(self.db)
        events.recompute(self.db)

    def empty(self, expected, allow_last):
        """Permanently delete what is in To Delete. Only ever called from an explicit confirmation."""
        roots = {i: drives.root(s, fresh=True) for i, s in self._sources().items()}
        rows = [t for t in self.db.all("SELECT * FROM trash WHERE status='moved' ORDER BY id")
                if roots.get(t["source"])]
        safe = self._still_copied(rows, roots)
        rows = [t for t in rows if allow_last or t["id"] in safe]
        if len(rows) != expected:
            raise ValueError("To Delete changed since you looked. Check the new total and try again.")
        if not rows:
            raise ValueError("Nothing to delete.")
        self.start("Deleting for good", lambda job: self._empty(job, rows, allow_last), len(rows))

    def _empty(self, job, rows, allow_last):
        sources = self._sources()
        for t in rows:
            if job.stop.is_set():
                break
            src = sources[t["source"]]
            root = drives.root(src)
            try:
                if not root:
                    raise Hold("The drive isn't plugged in")
                if not drives.inside(t["trash_rel"], drives.TRASH) or ".." in t["trash_rel"].split("/"):
                    raise Hold("It isn't in the To Delete folder")
                path = within(root, t["trash_rel"])
                st = os.lstat(path)
                if not stat.S_ISREG(st.st_mode) or st.st_size != t["size"]:
                    raise Hold("The file in To Delete isn't the one that was moved there")
                if not allow_last and not self._still_copied([t], {i: drives.root(s) for i, s in sources.items()}):
                    raise Hold("Its other copy is gone")
                self.db.run("UPDATE trash SET status='emptying' WHERE id=?", (t["id"],))
                try:
                    os.unlink(path)
                except OSError:
                    self.db.run("UPDATE trash SET status='moved' WHERE id=?", (t["id"],))
                    raise
                with self.db:
                    self.db.con.execute("UPDATE trash SET status='emptied' WHERE id=?", (t["id"],))
                    self.db.con.execute("DELETE FROM files WHERE id=? AND state='trashed'", (t["file"],))
                    self._log("Deleted for good", src["name"], t["rel"], t["size"])
                job.bytes += t["size"]
                self._tidy(root, t["trash_rel"])
            except (Hold, OSError) as e:
                job.held.append({"path": f"{src['name']} / {t['rel']}", "why": str(e)})
            job.n += 1
        library.regroup(self.db)
        library.regroup_similar(self.db)
        albums.sync(self.db)
        events.recompute(self.db)

    @staticmethod
    def _tidy(root, trash_rel):
        """Remove now-empty folders inside To Delete. rmdir refuses if anything is left."""
        d = os.path.dirname(trash_rel)
        while d and drives.inside(d, drives.TRASH):
            try:
                os.rmdir(os.path.join(root, d))
            except OSError:
                break
            d = os.path.dirname(d)
