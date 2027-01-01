"""Local web server. Listens on this Mac only and makes no outside requests. The page itself asks
OpenStreetMap for map pictures, only after streets are turned on in the map view."""
import json
import mimetypes
import os
import re
import secrets
import subprocess
import threading
import time
import traceback
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

from . import albums, browse, clipsearch, drives, events, export, library, media, smartsearch
from .db import DB
from .indexer import Indexer
from .mover import Mover, summary
from .scanner import Scanner

WEB = Path(__file__).parent / "web"
TYPES = {".mov": "video/mp4", ".m4v": "video/mp4", ".mp4": "video/mp4", ".jpg": "image/jpeg",
         ".jpeg": "image/jpeg", ".png": "image/png"}


class App:
    def __init__(self, home=None, sample=False):
        self.db = DB(home)
        self.sample = sample
        self.scanner = Scanner(self.db)
        self.mover = Mover(self.db)
        self.matches = library.FolderMatches(self.db)
        self.thumbs = media.Thumbs(self.db.home)
        self.thumbs.keep = self._thumb_keys
        self.indexer = Indexer(self.db, self.thumbs)
        albums.sync(self.db)
        events.recompute(self.db)
        self.token = secrets.token_urlsafe(24)
        self.clip_job = None
        self._warming = False

    def _thumb_keys(self):
        return {r["quick"][:40] for r in self.db.all(
            "SELECT DISTINCT quick FROM files WHERE quick IS NOT NULL")}

    # ---- reads ----

    def sources(self):
        return self.db.all("SELECT * FROM sources ORDER BY position, id")

    def source(self, sid):
        s = self.db.one("SELECT * FROM sources WHERE id=?", (int(sid),))
        if not s:
            raise ValueError("That drive isn't in the list any more.")
        return s

    def drive_list(self):
        n = {r["source"]: r["n"] for r in self.db.all(
            f"SELECT source, COUNT(*) n FROM files WHERE {library.ITEM} GROUP BY source")}
        out, kinds = [], library.storage(self.db)
        for s in self.sources():
            root = drives.root(s)
            mine = kinds[s["id"]]
            total, used = drives.usage(root) if root else (s["total_bytes"], s["used_bytes"])
            if self.sample:  # pretend sizes, so the made-up drives look like drives
                total = 48_000_000 if s["name"] != "Old Seagate" else 24_000_000
                used = sum(mine.values()) + total // 6
            out.append({"id": s["id"], "name": s["name"], "items": n.get(s["id"], 0), "connected": bool(root),
                        "path": root, "writable": bool(root) and drives.writable(root),
                        "whole": self.sample or not s["rel"], "kinds": mine, "last_scan": s["last_scan"], "scan_state": s["scan_state"],
                        "scan": self.scanner.status(s["id"]), "error": self.scanner.last_error.get(s["id"]),
                        "unreadable": s["last_errors"], "total": total, "used": used})
        return out

    def state(self, f):
        t = self.db.one("SELECT COUNT(*) n, COALESCE(SUM(size),0) b FROM trash WHERE status='moved'")
        busy = bool(self.scanner.jobs)
        return {"drives": self.drive_list(), "piles": library.counts(self.db, f), "rev": self.db.rev,
                "library": browse.count(self.db, f),
                "trash": {"count": t["n"], "bytes": t["b"]}, "sample": self.sample,
                "can_undo": self.db.one("SELECT 1 FROM history LIMIT 1") is not None,
                "folders": self.matches.found[:50] if busy else self.matches.get()[:50],
                "job": self.mover.job.status() if self.mover.job else None,
                "index": self.indexer.status(),
                "clip_job": self.clip_job,
                "albums": albums.list_albums(self.db),
                "favorites": len(albums.favorite_ids(self.db))}

    def volumes(self):
        have = [(s["volume"], s["rel"]) for s in self.sources()]
        out = []
        for vid, path in drives.mounts(fresh=True).items():
            total, used = drives.usage(path)
            out.append({"name": os.path.basename(path), "path": path, "total": total, "used": used,
                        "added": any(v == vid for v, _ in have)})
        return out

    def tree(self, sid, folder):
        s = self.source(sid)
        root = drives.root(s)
        rules = {r["dir"]: r["rule"] for r in self.db.all("SELECT dir, rule FROM rules WHERE source=?", (s["id"],))}
        counts = {}
        for r in self.db.all(f"SELECT dir, COUNT(*) n FROM files WHERE source=? AND {library.ITEM} GROUP BY dir",
                             (s["id"],)):
            counts[r["dir"]] = r["n"]
        names = set()
        unread_here = False
        if root:
            path = os.path.realpath(os.path.join(root, folder))
            base = os.path.realpath(root)
            if path != base and not path.startswith(base.rstrip("/") + "/"):
                raise ValueError("That folder is outside the drive.")
            try:
                with os.scandir(path) as it:
                    names = {e.name for e in it if e.is_dir(follow_symlinks=False) and not e.name.startswith(".")
                             and e.name != drives.TRASH}
            except OSError:
                unread_here = True
        prefix = folder + "/" if folder else ""
        known = {d for d in [*counts, *rules] if d.startswith(prefix) and d != folder and d}
        names |= {d[len(prefix):].split("/")[0] for d in known}
        out = []
        for n in sorted(names, key=str.casefold):
            d = prefix + n
            up = [rules[a] for a in library._ancestors(os.path.dirname(d)) if a in rules]
            unread = False
            if root:
                try:
                    with os.scandir(os.path.join(root, d)):
                        pass
                except OSError:
                    unread = True
            out.append({"name": n, "dir": d, "rule": rules.get(d), "inherited": up[0] if up else None,
                        "items": sum(c for k, c in counts.items() if drives.inside(k, d)), "unread": unread})
        return {"dir": folder, "folders": out, "connected": bool(root), "unread": unread_here}

    # ---- changes ----

    def not_busy(self):
        if self.mover.busy():
            raise ValueError("Wait for the current job to finish.")
        if self.scanner.jobs:
            raise ValueError("Still reading a drive. Wait for it to finish, or pause it.")

    def add_drive(self, path, name=None):
        volume, rel = drives.locate(path)
        new = {"volume": volume, "rel": rel}
        for s in self.sources():
            if drives.overlaps(s, new):
                raise ValueError(f"That folder is already covered by {s['name']}.")
        name = (name or os.path.basename(path.rstrip("/")) or "Drive").strip()[:60]
        with self.db:
            pos = (self.db.one("SELECT MAX(position) p FROM sources")["p"] or 0) + 1
            sid = self.db.con.execute("INSERT INTO sources(name,volume,rel,position) VALUES(?,?,?,?)",
                                      (name, volume, rel, pos)).lastrowid
        return {"id": sid}

    def remove_drive(self, sid):
        self.not_busy()
        s = self.source(sid)
        if self.db.one("SELECT 1 FROM trash WHERE source=? AND status NOT IN ('restored','emptied')", (s["id"],)):
            raise ValueError("This drive still has files in To Delete. Restore or empty them first.")
        with self.db:
            ids = [r["id"] for r in self.db.all("SELECT id FROM files WHERE source=?", (s["id"],))]
            for i in range(0, len(ids), 500):
                part = ids[i:i + 500]
                marks = ",".join("?" * len(part))
                for t in ("vision", "places", "clip"):
                    self.db.con.execute(f"DELETE FROM {t} WHERE file IN ({marks})", part)
                self.db.con.execute(f"DELETE FROM smart_fts WHERE rowid IN ({marks})", part)
            for t in ("files", "rules"):
                self.db.con.execute(f"DELETE FROM {t} WHERE source=?", (s["id"],))
            self.db.con.execute("DELETE FROM sources WHERE id=?", (s["id"],))
        library.regroup(self.db)
        library.regroup_similar(self.db)
        albums.sync(self.db)
        events.recompute(self.db, force=True)

    def reorder(self, ids):
        with self.db:
            for i, sid in enumerate(ids):
                self.db.con.execute("UPDATE sources SET position=? WHERE id=?", (i + 1, int(sid)))
            library.regroup(self.db)

    def set_rule(self, sid, folder, rule):
        self.not_busy()
        s = self.source(sid)
        if rule not in (None, "skip", "protect"):
            raise ValueError("rule")
        with self.db:
            old = self.db.one("SELECT rule FROM rules WHERE source=? AND dir=?", (s["id"], folder))
            self.db.con.execute("DELETE FROM rules WHERE source=? AND dir=?", (s["id"], folder))
            if rule:
                self.db.con.execute("INSERT INTO rules VALUES(?,?,?)", (s["id"], folder, rule))
            library.apply_rules(self.db, s["id"])
            library.regroup(self.db)
        return {"rescan": bool(old and old["rule"] == "skip" and rule != "skip")}

    def scan(self, sid):
        if self.mover.busy():
            raise ValueError("Wait for the current job to finish.")
        s = self.source(sid)
        if not self.scanner.jobs:
            self.mover.recover()
        self.scanner.start(s["id"])
        threading.Thread(target=self._index_after_scan, daemon=True).start()

    def _index_after_scan(self):
        while self.scanner.jobs:
            time.sleep(0.2)
        self.indexer.start()

    def watch_tick(self, here):
        """One pass of the plug-in watcher. `here` is the set of drives seen last time."""
        for s in self.sources():
            if not drives.root(s):
                here.discard(s["id"])
            elif not self.mover.busy():
                err = (self.scanner.last_error.get(s["id"]) or "").lower()
                missed = (s["id"] in here and s["scan_state"] == "failed"
                          and s["id"] not in self.scanner.jobs
                          and ("unplugged" in err or "plugged in" in err))
                if s["id"] not in here or missed:
                    here.add(s["id"])
                    self.scanner.last_error.pop(s["id"], None)
                    # A scan that failed because the drive was unplugged must run again
                    # when the drive comes back. Paused scans stay paused until Resume.
                    if s["scan_state"] in ("done", "failed"):
                        self.scan(s["id"])
        return here

    def watch(self):
        """Look for new photos by itself: once when the app opens, and whenever a drive is plugged in."""
        here = set()
        while True:
            try:
                self.watch_tick(here)
            except Exception:
                traceback.print_exc()
            time.sleep(4)

    def warm(self):
        """Make 480px thumbs while drives are plugged in, so unplugged drives stay browsable."""
        while True:
            try:
                roots = {s["id"]: drives.root(s) for s in self.sources()}
                for r in self.db.all(
                        f"SELECT id, source, rel, quick, kind FROM files WHERE {library.ITEM} AND quick IS NOT NULL"):
                    root = roots.get(r["source"])
                    if not root or self.thumbs.have(r["quick"], 480):
                        continue
                    path = os.path.join(root, r["rel"])
                    if os.path.isfile(path):
                        self.thumbs.get(r["quick"], 480, path, r["kind"])
            except Exception:
                traceback.print_exc()
            time.sleep(6)

    def pick_folder(self):
        r = subprocess.run(["osascript", "-e", 'POSIX path of (choose folder with prompt "Choose a folder of photos")'],
                           capture_output=True, text=True)
        return {"path": r.stdout.strip() or None}

    def ids_for(self, b):
        if "ids" in b:
            return [int(i) for i in b["ids"]]
        w, a = library.pile_sql(b["pile"], b.get("filter") or {}, self.db)
        return [r["id"] for r in self.db.all(f"SELECT id FROM files WHERE {w}", a)]

    def get(self, path, q):
        f = json.loads(q.get("filter", "{}"))
        num = lambda k, d: int(q.get(k, d))
        if path == "state":
            return self.state(f)
        if path == "items":
            return library.items(self.db, q["pile"], f, q.get("sort"), num("offset", 0), num("limit", 120))
        if path == "library":
            return browse.items(self.db, f, num("offset", 0), num("limit", 120), q.get("day") or None)
        if path == "timeline":
            return browse.timeline(self.db, f)
        if path == "item":
            return browse.item(self.db, num("id", 0), f)
        if path == "cameras":
            if q.get("pile") == "library":
                return browse.cameras(self.db, f)
            return library.cameras(self.db, q["pile"])
        if path == "points":
            return library.points(self.db, q["pile"], f, q["cell"])
        if path == "extent":
            return library.extent(self.db, q["pile"], f)
        if path == "groups":
            fn = library.similar_groups if q.get("pile") == "sim" else library.groups
            return fn(self.db, f, q.get("sort"), num("offset", 0), num("limit", 20))
        if path == "folder":
            return library.folder_detail(self.db, num("source", 0), q.get("dir", ""), num("limit", 60))
        if path == "volumes":
            return self.volumes()
        if path == "tree":
            return self.tree(q["source"], q.get("dir", ""))
        if path == "review":
            return summary(self.db)
        if path == "trash":
            return self.mover.trash()
        if path == "log":
            return [dict(r) for r in self.db.all("SELECT * FROM log ORDER BY id DESC LIMIT 500")]
        if path == "search":
            clip_on = self.db.setting("clip_enabled", "0") == "1"
            return smartsearch.search(self.db, q.get("q", ""), int(q.get("limit") or 120), clip_on)
        if path == "index":
            return self.indexer.status()
        if path == "events":
            return {"trips": events.listing(self.db, "trip"), "events": events.listing(self.db, "event")}
        if path == "event":
            return events.one(self.db, num("id", 0))
        if path == "albums":
            return {"albums": albums.list_albums(self.db)}
        if path == "onthisday":
            return browse.on_this_day(self.db, q.get("today") or None, f)
        raise KeyError(path)

    def post(self, path, b):
        if path == "decide":
            if self.mover.busy():
                raise ValueError("Wait for the current job to finish.")
            return {"changed": library.decide(self.db, self.ids_for(b), b["decision"], bool(b.get("all_copies")))}
        if path == "undo":
            if self.mover.busy():
                raise ValueError("Wait for the current job to finish.")
            return {"changed": library.undo(self.db)}
        if path == "keeper":
            if b.get("similar"):
                return library.set_similar_keep(self.db, int(b["id"]))
            return library.set_keeper(self.db, int(b["id"]))
        if path == "mark-extras":
            return {"changed": library.mark_extras(self.db, b["keys"])}
        if path == "mark-similar":
            return {"changed": library.mark_similar_others(self.db, b["key"])}
        if path == "keep-all":
            key = str(b["key"])
            if key.startswith("s:"):
                ids = [r["id"] for r in self.db.all(
                    f"SELECT id FROM files WHERE {library.OPEN} AND is_extra=0 AND similar=?", (int(key[2:]),))]
            else:
                ids = [r["id"] for r in self.db.all(f"SELECT id FROM files WHERE {library.OPEN} AND full=?", (key,))]
            return {"changed": library.decide(self.db, ids, "keep")}
        if path == "mark-folder":
            return {"changed": library.mark_folder(self.db, int(b["source"]), b["dir"])}
        if path == "drives/add":
            return self.add_drive(b["path"], b.get("name"))
        if path == "drives/remove":
            return self.remove_drive(b["id"])
        if path == "drives/order":
            return self.reorder(b["ids"])
        if path == "drives/rename":
            return self.db.run("UPDATE sources SET name=? WHERE id=?", (b["name"].strip()[:60] or "Drive", int(b["id"]))) and None
        if path == "drives/pick":
            return self.pick_folder()
        if path == "rule":
            return self.set_rule(b["source"], b["dir"], b.get("rule"))
        if path == "scan":
            return self.scan(b["id"])
        if path == "pause":
            return self.scanner.pause(int(b["id"]))
        if path in ("move", "restore", "empty") and self.scanner.jobs:
            raise ValueError("Still reading a drive. Wait for it to finish, or pause it.")
        if path == "move":
            return self.mover.move(int(b["expected"]), bool(b.get("allow_last")), bool(b.get("allow_shots")))
        if path == "restore":
            return self.mover.restore(b.get("ids"))
        if path == "empty":
            return self.mover.empty(int(b["expected"]), bool(b.get("allow_last")))
        if path == "stop":
            return self.mover.job and self.mover.job.stop.set()
        if path == "reveal":
            return export.reveal(self.db, int(b["id"]))
        if path == "copy":
            return export.copy_out(self.db, int(b["id"]), b.get("dest"))
        if path == "index/start":
            self.indexer.start()
            return self.indexer.status()
        if path == "index/pause":
            self.indexer.pause()
            return self.indexer.status()
        if path == "clip/enable":
            return self.enable_clip()
        if path == "clip/disable":
            self.db.set_setting("clip_enabled", "0")
            self.indexer.clip_on = False
            return clipsearch.status(self.db.home, False)
        if path == "fav":
            ids = [int(i) for i in b.get("ids") or ([b["id"]] if b.get("id") else [])]
            if b.get("toggle") and len(ids) == 1:
                return albums.toggle_fav(self.db, ids[0])
            return albums.set_fav(self.db, ids, b.get("on", True))
        if path == "albums/create":
            return albums.create_album(self.db, b.get("name"))
        if path == "albums/rename":
            return albums.rename_album(self.db, b["id"], b.get("name"))
        if path == "albums/delete":
            return albums.delete_album(self.db, b["id"])
        if path == "albums/add":
            return albums.add_to_album(self.db, b["id"], b.get("ids") or [])
        if path == "albums/remove":
            return albums.remove_from_album(self.db, b["id"], b.get("ids") or [])
        raise KeyError(path)

    def enable_clip(self):
        if self.clip_job and not self.clip_job.get("finished"):
            raise ValueError("CLIP is already downloading.")
        self.clip_job = {"phase": "Starting", "finished": False, "error": None}

        def run():
            try:
                def progress(phase):
                    self.clip_job = {"phase": phase, "finished": False, "error": None}
                clipsearch.install(self.db.home, progress)
                self.db.set_setting("clip_enabled", "1")
                self.indexer.clip_on = True
                self.clip_job = {"phase": "Ready", "finished": True, "error": None}
                self.indexer.start()
            except Exception as e:
                self.clip_job = {"phase": "Failed", "finished": True, "error": str(e)}

        threading.Thread(target=run, daemon=True).start()
        return self.clip_job


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    app: App = None

    def log_message(self, *_):
        pass

    def allowed(self):
        """Only this Mac's own page may talk to the server, not other websites."""
        port = self.server.server_address[1]
        return (self.headers.get("Host") in (f"localhost:{port}", f"127.0.0.1:{port}")
                and self.headers.get("Sec-Fetch-Site", "none") in ("none", "same-origin"))

    def send(self, code, body=b"", kind="application/json", extra=()):
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("X-Content-Type-Options", "nosniff")
        for k, v in extra or [("Cache-Control", "no-store")]:
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def reply(self, fn):
        try:
            self.send(200, json.dumps(fn()).encode())
        except (ValueError, drives.DriveError) as e:
            self.send(409, json.dumps({"error": str(e)}).encode())
        except KeyError:
            self.send(404, b'{"error":"Not found"}')
        except (BrokenPipeError, ConnectionResetError):
            pass
        except Exception as e:
            traceback.print_exc()
            self.send(500, json.dumps({"error": f"Something went wrong: {e}"}).encode())

    def do_GET(self):
        if not self.allowed():
            return self.send(403)
        u = urlsplit(self.path)
        q = {k: v[0] for k, v in parse_qs(u.query, keep_blank_values=True).items()}
        parts = u.path.strip("/").split("/")
        try:
            if parts[0] == "api":
                return self.reply(lambda: self.app.get("/".join(parts[1:]), q))
            if parts[0] in ("thumb", "preview", "media") and len(parts) == 2 and parts[1].isdigit():
                return self.picture(parts[0], int(parts[1]))
            name = parts[0] or "index.html"
            if name not in ("index.html", "app.js", "style.css"):
                return self.send(404)
            body = (WEB / name).read_bytes()
            if name == "index.html":
                body = body.replace(b"__TOKEN__", self.app.token.encode())
            self.send(200, body, (mimetypes.guess_type(name)[0] or "text/plain") + "; charset=utf-8", [
                ("Cache-Control", "no-store"),
                ("Content-Security-Policy", "default-src 'self'; img-src 'self' https://tile.openstreetmap.org; style-src 'self' 'unsafe-inline'; "
                                            "frame-ancestors 'none'")])
        except (BrokenPipeError, ConnectionResetError):
            pass

    def do_POST(self):
        n = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(n)
        u = urlsplit(self.path)
        if not self.allowed() or not secrets.compare_digest(self.headers.get("X-Token", ""), self.app.token):
            return self.send(403, b'{"error":"Reload the page and try again."}')
        self.reply(lambda: self.app.post(u.path.removeprefix("/api/").strip("/"), json.loads(raw or b"{}")))

    def picture(self, what, fid):
        app = self.app
        f = app.db.one("SELECT * FROM files WHERE id=?", (fid,))
        if not f:
            return self.send(404)
        rel = f["rel"]
        if f["state"] == "trashed":
            t = app.db.one("SELECT trash_rel FROM trash WHERE file=? AND status='moved'", (fid,))
            rel = t["trash_rel"] if t else rel
        src = app.db.one("SELECT * FROM sources WHERE id=?", (f["source"],))
        root = src and drives.root(src)
        path = os.path.join(root, rel) if root else None
        if what == "media" or (what == "preview" and f["ext"] in (".jpg", ".jpeg", ".png")):
            if path and os.path.isfile(path):
                return self.stream(path, TYPES.get(f["ext"], "application/octet-stream"))
            what = "thumb"
        px = 2048 if what == "preview" else 480
        key = f["quick"]
        p = app.thumbs.cached(key, px)
        if not p and path and os.path.isfile(path):
            p = app.thumbs.get(key, px, path, f["kind"])
        p = p or app.thumbs.cached(key, 480)
        if not p:
            return self.send(404)
        self.send(200, p.read_bytes(), "image/jpeg", [("Cache-Control", "private, max-age=3600")])

    def stream(self, path, kind):
        size = os.path.getsize(path)
        start, end, code = 0, size - 1, 200
        m = re.fullmatch(r"bytes=(\d*)-(\d*)", self.headers.get("Range", ""))
        if m and (m[1] or m[2]):
            if m[1]:
                start, end = int(m[1]), min(int(m[2] or size - 1), size - 1)
            else:
                start = max(0, size - int(m[2]))
            code = 206
            if start > end:
                return self.send(416, extra=[("Content-Range", f"bytes */{size}")])
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(end - start + 1))
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Cache-Control", "private, max-age=600")
        if code == 206:
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
        self.end_headers()
        with open(path, "rb") as f:
            f.seek(start)
            left = end - start + 1
            while left > 0 and (b := f.read(min(1 << 18, left))):
                self.wfile.write(b)
                left -= len(b)


class Server(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def handle_error(self, request, client_address):
        pass


def serve(app, port):
    handler = type("H", (Handler,), {"app": app})
    return Server(("127.0.0.1", port), handler)


def main(home, port, sample, open_browser):
    app = App(home, sample)
    try:
        server = serve(app, port)
    except OSError:
        raise SystemExit(f"Port {port} is in use. The app may already be open at http://localhost:{port}")
    if sample:
        for s in app.sources():
            if s["scan_state"] == "new":
                app.scan(s["id"])
    threading.Thread(target=app.watch, daemon=True).start()
    threading.Thread(target=app.warm, daemon=True).start()
    app.indexer.start()
    url = f"http://localhost:{port}"
    print(f"Photo cleanup is running at {url}\nClose this window or press Control-C to stop it.", flush=True)
    if open_browser:
        threading.Timer(0.5, lambda: subprocess.run(["open", url])).start()
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        for sid in list(app.scanner.jobs):
            app.scanner.pause(sid)
