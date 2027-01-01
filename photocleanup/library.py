"""Everything about the index that isn't scanning or moving: grouping files into items,
finding which copy to keep, the piles, and keep/delete decisions."""
import os
import re
from collections import Counter, defaultdict

from . import drives, media

EDIT = re.compile(r"^(IMG_)E(\d+)$", re.I)
LIVE_MAX_SECONDS = 6
ITEM = "state='ok' AND parent IS NULL AND kind!='sidecar'"
# A similar group is photos that look alike. Exact extras stay in Duplicates.
ALIKE = ("similar IS NOT NULL AND similar IN (SELECT similar FROM files WHERE "
         f"{ITEM} AND is_extra=0 AND similar IS NOT NULL GROUP BY similar HAVING COUNT(*)>1)")
# Screenshots stay in Screenshots even when they look like another picture.
# Similar is for review of lookalikes; hiding a screenshot from Screenshots
# made JPG twins disappear from the pile people use to clear them.
PILES = {"dup": "is_extra=1", "sim": f"is_extra=0 AND {ALIKE}",
         "shot": "is_extra=0 AND shot=1",
         "rest": f"is_extra=0 AND shot=0 AND NOT ({ALIKE})"}
OPEN = f"{ITEM} AND protected=0 AND decision IS NULL"
SORTS = {"big": "item_size DESC, id", "new": "taken DESC, id DESC", "old": "taken, id"}


# ---- items ----------------------------------------------------------------

def bundle(db, source, folder):
    """Tie Live Photo videos, edited versions and sidecars to their photo."""
    rows = [dict(r) for r in db.all(
        "SELECT * FROM files WHERE source=? AND dir=? AND state='ok'", (source, folder))]
    by_stem = defaultdict(list)
    for r in rows:
        r["stem"] = os.path.splitext(r["name"])[0].upper()
        by_stem[r["stem"]].append(r)
    parent, live, edited = {}, set(), set()

    def only(stem, kinds):
        found = [r for r in by_stem.get(stem, []) if r["kind"] in kinds]
        return found[0] if len(found) == 1 else None

    for r in rows:
        if r["kind"] == "photo" and (m := EDIT.match(r["stem"])):
            orig = only(f"IMG_{m[2]}", ("photo",))
            if orig and orig["taken"] == r["taken"]:
                parent[r["id"]] = orig["id"]
                edited.add(orig["id"])
        elif r["kind"] == "video" and r["duration"] and r["duration"] <= LIVE_MAX_SECONDS:
            still = only(r["stem"], ("photo",))
            if still and still["ext"] != ".png" and only(r["stem"], ("video",)):
                parent[r["id"]] = still["id"]
                live.add(still["id"])
        elif r["kind"] == "sidecar":
            owner = only(r["stem"], ("photo",)) or only(r["stem"], ("video",))
            if owner:
                parent[r["id"]] = owner["id"]
    for k in list(parent):  # an edited photo's own companions belong to the original
        while parent[k] in parent:
            parent[k] = parent[parent[k]]
    kids = defaultdict(list)
    for r in rows:
        if r["id"] in parent:
            kids[parent[r["id"]]].append(r)
    with db:
        for r in rows:
            p = parent.get(r["id"])
            group = [] if p else [r, *kids[r["id"]]]
            members = ",".join(str(i) for i in sorted(x["id"] for x in group))
            # A decision made about a different set of files no longer applies.
            decision = r["decision"] if not p and r["members"] in ("", members) else None
            db.con.execute(
                "UPDATE files SET parent=?, live=?, edited=?, item_size=?, members=?, decision=? WHERE id=?",
                (p, r["id"] in live or any(k["id"] in live for k in kids[r["id"]]),
                 r["id"] in edited, sum(x["size"] for x in group), members, decision, r["id"]))


def apply_rules(db, source):
    """Refresh the protected flag, and drop skipped folders from the index."""
    rules = db.all("SELECT dir, rule FROM rules WHERE source=?", (source,))
    skip = [r["dir"] for r in rules if r["rule"] == "skip"]
    keep = [r["dir"] for r in rules if r["rule"] == "protect"]
    with db:
        for d in db.all("SELECT DISTINCT dir FROM files WHERE source=? AND state='ok'", (source,)):
            d = d["dir"]
            if any(drives.inside(d, s) for s in skip):
                db.con.execute("DELETE FROM files WHERE source=? AND dir=? AND state='ok'", (source, d))
                continue
            p = any(drives.inside(d, k) for k in keep)
            db.con.execute(
                "UPDATE files SET protected=?, decision=CASE WHEN ? AND decision='delete' THEN NULL "
                "ELSE decision END WHERE source=? AND dir=? AND state='ok'", (p, p, source, d))


# ---- duplicates -----------------------------------------------------------

def regroup(db, keys=None):
    """Work out, for each set of identical photos, which copy is kept."""
    with db:
        where, args = "", ()
        if keys is not None:
            keys = [k for k in set(keys) if k]
            if not keys:
                return
            if len(keys) > 5000:  # past this, redoing everything is quicker
                return regroup(db)
            if len(keys) > 500:
                for i in range(0, len(keys), 500):
                    regroup(db, keys[i:i + 500])
                return
            where, args = f" AND full IN ({','.join('?' * len(keys))})", keys
        db.con.execute(
            f"UPDATE files SET copies=1, is_extra=0, safe_extra=0, keeper=NULL WHERE {ITEM}{where}", args)
        dupes = f"SELECT full FROM files WHERE {ITEM}{where} AND full IS NOT NULL GROUP BY full HAVING COUNT(*)>1"
        members = db.all(f"SELECT * FROM files WHERE {ITEM} AND full IN ({dupes})", args)
        if members:
            _pick_keepers(db, members)
        db.rev += 1


def _pick_keepers(db, members):
    position = {r["id"]: r["position"] for r in db.all("SELECT id, position FROM sources")}
    chosen = {r["full"]: r["file"] for r in db.all("SELECT * FROM keepers")}
    ids = [m["id"] for m in members]
    content = {m["id"]: {m["full"]} for m in members}
    for i in range(0, len(ids), 500):
        part = ids[i:i + 500]
        for r in db.all(f"SELECT id, parent, full FROM files WHERE state='ok' AND parent IN "
                        f"({','.join('?' * len(part))})", part):
            content[r["parent"]].add(r["full"] or f"unread:{r['id']}")
    groups = defaultdict(list)
    for m in members:
        groups[m["full"]].append(m)
    out = []
    for full, g in groups.items():
        def rank(m):
            covers = sum(content[o["id"]] <= content[m["id"]] for o in g)
            return (m["decision"] == "delete", m["id"] != chosen.get(full), -covers,
                    not m["protected"], position.get(m["source"], 999), len(m["rel"]), m["rel"])
        keeper = min(g, key=rank)
        for m in g:
            extra = m["id"] != keeper["id"] and not m["protected"]
            safe = extra and keeper["decision"] != "delete" and content[m["id"]] <= content[keeper["id"]]
            out.append((len(g), extra, safe, keeper["id"], m["id"]))
    db.con.executemany("UPDATE files SET copies=?, is_extra=?, safe_extra=?, keeper=? WHERE id=?", out)


def regroup_similar(db):
    """Group photos whose pHashes are close. Never marks them as exact copies."""
    rows = [dict(r) for r in db.all(
        f"SELECT id, phash FROM files WHERE {ITEM} AND kind='photo' AND phash IS NOT NULL")]
    parent = {r["id"]: r["id"] for r in rows}

    def find(x):
        while parent[x] != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x

    for i, a in enumerate(rows):
        for b in rows[i + 1:]:
            if media.alike(a["phash"], b["phash"]):
                ra, rb = find(a["id"]), find(b["id"])
                if ra != rb:
                    parent[rb] = ra
    groups = defaultdict(list)
    for i in parent:
        groups[find(i)].append(i)
    with db:
        db.con.execute(f"UPDATE files SET similar=NULL WHERE {ITEM}")
        for members in groups.values():
            if len(members) < 2:
                continue
            gid = min(members)
            db.con.executemany("UPDATE files SET similar=? WHERE id=?", [(gid, i) for i in members])
        db.rev += 1


# ---- piles and filters ----------------------------------------------------

def pile_sql(pile, f, db=None):
    where, args = [f"{ITEM} AND decision='delete'" if pile == "marked" else OPEN], []
    if pile in PILES:
        where.append(PILES[pile])
    if f.get("sources") is not None:
        ids = [int(i) for i in f["sources"]]
        where.append(f"source IN ({','.join('?' * len(ids))})" if ids else "0")
        args += ids
    if f.get("folder"):
        where.append("instr(lower(dir), lower(?))>0")
        args.append(f["folder"])
    if f.get("from"):
        where.append("taken>=?")
        args.append(f["from"])
    if f.get("to"):
        where.append("substr(taken,1,10)<=?")
        args.append(f["to"])
    if f.get("kind") in ("photo", "video"):
        where.append("kind=?")
        args.append(f["kind"])
    if f.get("min_size"):
        where.append("item_size>=?")
        args.append(int(f["min_size"]))
    if f.get("camera") == "-":
        where.append("camera IS NULL")
    elif f.get("camera"):
        where.append("camera=?")
        args.append(f["camera"])
    if f.get("place") in ("yes", "no"):
        where.append(f"lat IS {'NOT ' if f['place'] == 'yes' else ''}NULL")
    if f.get("box"):
        west, south, east, north = (float(x) for x in f["box"])
        where.append("lat BETWEEN ? AND ? AND lon BETWEEN ? AND ?")
        args += [south, north, west, east]
    if f.get("safe"):
        where.append("safe_extra=1")
    if f.get("q"):
        from . import search
        extra_ids = None
        if db is not None:
            from . import smartsearch
            clip_on = db.setting("clip_enabled", "0") == "1"
            kept, _err = smartsearch.clip_ids(db, f["q"], 200, clip_on, other_hits=True)
            extra_ids = [fid for _sim, fid in kept]
        extra, extra_args = search.clause(f["q"], extra_ids=extra_ids)
        if extra:
            where.append(extra)
            args += extra_args
    return " AND ".join(where), args


def counts(db, f):
    out = {}
    for p in PILES:
        w, a = pile_sql(p, f, db)
        r = db.one(f"SELECT COUNT(*) n, COALESCE(SUM(item_size),0) b FROM files WHERE {w}", a)
        out[p] = {"count": r["n"], "bytes": r["b"]}
    r = db.one(f"SELECT COUNT(*) n, COALESCE(SUM(item_size),0) b FROM files WHERE {ITEM} AND decision='delete'")
    out["marked"] = {"count": r["n"], "bytes": r["b"]}
    return out


def public(r):
    keys = ("id", "source", "dir", "name", "kind", "taken", "width", "height", "duration", "live",
            "edited", "shot", "camera", "lat", "lon", "copies", "is_extra", "safe_extra", "keeper", "decision",
            "protected", "similar")
    return {k: r[k] for k in keys} | {"size": r["item_size"]}


def items(db, pile, f, sort="big", offset=0, limit=120):
    w, a = pile_sql(pile, f, db)
    rows = db.all(f"SELECT * FROM files WHERE {w} ORDER BY {SORTS.get(sort, SORTS['big'])} "
                  "LIMIT ? OFFSET ?", [*a, max(1, int(limit)), int(offset)])
    out = [public(r) for r in rows]
    q = (f.get("q") or "").strip()
    if q:
        from . import smartsearch
        why, _err = smartsearch.why_for(db, q, db.setting("clip_enabled", "0") == "1")
        for o in out:
            o["why"] = why.get(o["id"], [])
    where = {r["id"]: (r["source"], r["dir"]) for r in _by_ids(db, [r["keeper"] for r in rows])}
    for o in out:
        if o["keeper"] in where:
            o["keeper_source"], o["keeper_dir"] = where[o["keeper"]]
    return {"items": out, "total": db.one(f"SELECT COUNT(*) n FROM files WHERE {w}", a)["n"]}


def cameras(db, pile):
    w, a = pile_sql(pile, {})
    return [dict(r) for r in db.all(
        f"SELECT camera, COUNT(*) n FROM files WHERE {w} GROUP BY camera ORDER BY n DESC LIMIT 40", a)]


def points(db, pile, f, cell):
    """Photos on the map, grouped into squares `cell` degrees wide."""
    w, a = pile_sql(pile, f, db)
    cell = max(float(cell), 1e-5)
    rows = db.all(f"SELECT AVG(lat) lat, AVG(lon) lon, COUNT(*) n, MAX(id) id FROM files WHERE {w} AND lat IS NOT NULL "
                  "GROUP BY CAST((lat+90)/? AS INT), CAST((lon+180)/? AS INT) ORDER BY n DESC LIMIT 400",
                  [*a, cell * 0.7, cell])
    return [dict(r) for r in rows]


def extent(db, pile, f):
    w, a = pile_sql(pile, f, db)
    r = db.one(f"SELECT COUNT(*) total, COUNT(lat) n, MIN(lon) west, MIN(lat) south, MAX(lon) east, MAX(lat) north "
               f"FROM files WHERE {w}", a)
    return dict(r)


def storage(db):
    """Bytes on each drive by what the photos are."""
    out = defaultdict(lambda: {"dup": 0, "shot": 0, "rest": 0})
    for r in db.all(f"SELECT source, is_extra, shot, SUM(item_size) b FROM files WHERE {ITEM} GROUP BY 1,2,3"):
        out[r["source"]]["dup" if r["is_extra"] else "shot" if r["shot"] else "rest"] += r["b"]
    return out


def _by_ids(db, ids):
    ids = [i for i in set(ids) if i]
    out = []
    for i in range(0, len(ids), 500):
        part = ids[i:i + 500]
        out += db.all(f"SELECT * FROM files WHERE id IN ({','.join('?' * len(part))})", part)
    return out


def groups(db, f, sort="big", offset=0, limit=20):
    """Sets of identical photos that still have an extra copy to decide on."""
    w, a = pile_sql("dup", f, db)
    order = {"big": "MAX(item_size)*COUNT(*) DESC", "new": "MAX(taken) DESC", "old": "MIN(taken)"}[
        sort if sort in SORTS else "big"]
    keys = [r["full"] for r in db.all(
        f"SELECT full FROM files WHERE {w} GROUP BY full ORDER BY {order}, full LIMIT ? OFFSET ?",
        [*a, min(int(limit), 200), int(offset)])]
    total = db.one(f"SELECT COUNT(DISTINCT full) n FROM files WHERE {w}", a)["n"]
    return {"total": total, "groups": [group(db, k) for k in keys]}


def group(db, full):
    rows = db.all(f"SELECT f.* FROM files f JOIN sources s ON s.id=f.source WHERE f.state='ok' "
                  "AND f.parent IS NULL AND f.kind!='sidecar' AND f.full=? "
                  "ORDER BY f.id!=f.keeper, s.position, f.rel", (full,))
    return {"key": full, "items": [public(r) for r in rows]}


def _similar_rank(m, chosen, position):
    """Default keep: not marked, user's pick, largest picture, Live Photo, original."""
    px = (m["width"] or 0) * (m["height"] or 0)
    return (m["decision"] == "delete", m["id"] != chosen, -px, not m["live"], bool(m["edited"]),
            position.get(m["source"], 999), len(m["rel"]), m["rel"])


def similar_group(db, gid):
    gid = int(gid)
    rows = [dict(r) for r in db.all(
        "SELECT f.* FROM files f JOIN sources s ON s.id=f.source WHERE f.state='ok' "
        "AND f.parent IS NULL AND f.kind!='sidecar' AND f.is_extra=0 AND f.similar=? "
        "ORDER BY s.position, f.rel", (gid,))]
    if not rows:
        return {"key": f"s:{gid}", "items": [], "similar": True}
    position = {r["id"]: r["position"] for r in db.all("SELECT id, position FROM sources")}
    pick = db.one("SELECT file FROM similar_keepers WHERE grp=?", (gid,))
    chosen = pick["file"] if pick else None
    keep = min(rows, key=lambda m: _similar_rank(m, chosen, position))
    items = []
    for r in sorted(rows, key=lambda m: (m["id"] != keep["id"], m["rel"])):
        o = public(r)
        o["keeper"] = keep["id"]
        o["is_extra"] = r["id"] != keep["id"]
        o["safe_extra"] = 0  # never an exact extra: moving still needs last-copy approval
        items.append(o)
    return {"key": f"s:{gid}", "items": items, "similar": True}


def similar_groups(db, f, sort="big", offset=0, limit=20):
    """Sets of photos that look alike but are not byte-identical."""
    w, a = pile_sql("sim", f, db)
    order = {"big": "MAX(item_size)*COUNT(*) DESC", "new": "MAX(taken) DESC", "old": "MIN(taken)"}[
        sort if sort in SORTS else "big"]
    keys = [r["similar"] for r in db.all(
        f"SELECT similar FROM files WHERE {w} GROUP BY similar ORDER BY {order}, similar LIMIT ? OFFSET ?",
        [*a, min(int(limit), 200), int(offset)])]
    total = db.one(f"SELECT COUNT(DISTINCT similar) n FROM files WHERE {w}", a)["n"]
    return {"total": total, "groups": [similar_group(db, k) for k in keys]}


# ---- decisions ------------------------------------------------------------

def decide(db, ids, decision, all_copies=False):
    """Set keep, delete or None on items. Returns how many changed; undo() reverses it."""
    if decision not in ("keep", "delete", None):
        raise ValueError("decision")
    with db:
        rows = [r for r in _by_ids(db, ids) if r["state"] == "ok" and r["parent"] is None]
        if all_copies:
            keys = {r["full"] for r in rows if r["full"] and r["copies"] > 1}
            seen = {r["id"] for r in rows}
            for k in keys:
                rows += [r for r in db.all(f"SELECT * FROM files WHERE {ITEM} AND full=?", (k,))
                         if r["id"] not in seen and r["decision"] != decision]
        rows = [r for r in rows if r["decision"] != decision
                and not (r["protected"] and decision == "delete")]
        if not rows:
            return 0
        batch = (db.one("SELECT MAX(batch) b FROM history")["b"] or 0) + 1
        db.con.executemany("INSERT INTO history VALUES(?,?,?)", [(batch, r["id"], r["decision"]) for r in rows])
        db.con.executemany("UPDATE files SET decision=? WHERE id=?", [(decision, r["id"]) for r in rows])
        regroup(db, [r["full"] for r in rows])
        db.rev += 1
        return len(rows)


def undo(db):
    with db:
        b = db.one("SELECT MAX(batch) b FROM history")["b"]
        if b is None:
            return 0
        rows = db.all("SELECT h.file, h.prev, f.full, f.protected FROM history h JOIN files f ON f.id=h.file "
                      "WHERE h.batch=? AND f.state='ok' AND f.parent IS NULL", (b,))
        for r in rows:
            prev = None if r["protected"] and r["prev"] == "delete" else r["prev"]
            db.con.execute("UPDATE files SET decision=? WHERE id=?", (prev, r["file"]))
        db.con.execute("DELETE FROM history WHERE batch=?", (b,))
        regroup(db, [r["full"] for r in rows])
        db.rev += 1
        return len(rows)


def set_keeper(db, file_id):
    with db:
        r = db.one(f"SELECT * FROM files WHERE id=? AND {ITEM}", (file_id,))
        if not r or not r["full"]:
            raise ValueError("That copy is no longer in the library.")
        db.con.execute("INSERT OR REPLACE INTO keepers VALUES(?,?)", (r["full"], file_id))
        db.con.execute("UPDATE files SET decision=NULL WHERE id=? AND decision='delete'", (file_id,))
        regroup(db, [r["full"]])


def set_similar_keep(db, file_id):
    with db:
        r = db.one(f"SELECT * FROM files WHERE id=? AND {ITEM}", (file_id,))
        if not r or not r["similar"] or r["is_extra"]:
            raise ValueError("That photo is no longer in a similar group.")
        db.con.execute("INSERT OR REPLACE INTO similar_keepers VALUES(?,?)", (r["similar"], file_id))
        db.con.execute("UPDATE files SET decision=NULL WHERE id=? AND decision='delete'", (file_id,))
        db.rev += 1


def mark_similar_others(db, key):
    """Mark the other pictures in a similar group. They still need last-copy approval to move."""
    gid = int(str(key).removeprefix("s:"))
    g = similar_group(db, gid)
    keep = next((i["id"] for i in g["items"] if i["id"] == i["keeper"]), None)
    ids = [i["id"] for i in g["items"] if i["id"] != keep and not i["decision"] and not i["protected"]]
    return decide(db, ids, "delete")


def mark_extras(db, keys):
    """Mark the extra copies whose whole content is also in the kept copy."""
    with db:
        ids = []
        for k in keys:
            ids += [r["id"] for r in db.all(
                f"SELECT id FROM files WHERE {OPEN} AND full=? AND is_extra=1 AND safe_extra=1", (k,))]
        return decide(db, ids, "delete")


# ---- folders that are mostly copies ---------------------------------------

def _ancestors(folder):
    while folder:
        yield folder
        folder = os.path.dirname(folder)
    yield ""


class FolderMatches:
    """Folders where at least half the photos are kept somewhere else."""

    def __init__(self, db):
        self.db, self.rev, self.found = db, None, []

    def get(self):
        with self.db.lock:
            if self.rev != self.db.rev:
                self.found = self._find()
                self.rev = self.db.rev
            return self.found

    def _find(self):
        rows = self.db.all(f"SELECT id, source, dir, keeper, safe_extra, item_size, decision FROM files "
                           f"WHERE {ITEM} AND decision IS NOT 'delete'")
        at = {r["id"]: (r["source"], r["dir"]) for r in rows}
        total, clear, size, partner = Counter(), Counter(), Counter(), defaultdict(Counter)
        for r in rows:
            k = at.get(r["keeper"]) if r["safe_extra"] and r["decision"] is None else None
            for a in _ancestors(r["dir"]):
                f = (r["source"], a)
                total[f] += 1
                if k and not (k[0] == r["source"] and drives.inside(k[1], a)):
                    clear[f] += 1
                    size[f] += r["item_size"]
                    partner[f][k] += 1
        out = []
        for f, n in sorted(clear.items(), key=lambda x: (-x[1], -len(x[0][1]))):
            if n < 3 or n * 2 < total[f]:
                continue
            if any(o["source"] == f[0] and (drives.inside(o["dir"], f[1]) or drives.inside(f[1], o["dir"]))
                   for o in out):
                continue
            (ks, kd), _ = partner[f].most_common(1)[0]
            out.append({"source": f[0], "dir": f[1], "total": total[f], "clear": n, "bytes": size[f],
                        "keeper_source": ks, "keeper_dir": kd, "keeper_folders": len(partner[f])})
        return out


def _folder_rows(db, source, folder):
    return [r for r in db.all(f"SELECT * FROM files WHERE {ITEM} AND source=? AND decision IS NOT 'delete' "
                              "ORDER BY taken, id", (source,)) if drives.inside(r["dir"], folder)]


def folder_detail(db, source, folder, limit=60):
    rows = _folder_rows(db, source, folder)
    kept = {r["id"]: r for r in _by_ids(db, [r["keeper"] for r in rows])}
    pairs, clear, size = [], 0, 0
    for r in rows:
        k = kept.get(r["keeper"])
        ok = (r["safe_extra"] and r["decision"] is None and k is not None
              and not (k["source"] == source and drives.inside(k["dir"], folder)))
        clear += bool(ok)
        size += r["item_size"] if ok else 0
        if len(pairs) < limit:
            why = "copy" if ok else "only" if r["copies"] == 1 else "protected" if r["protected"] else "kept"
            pairs.append({"item": public(r), "keeper": public(k) if ok else None, "why": why})
    return {"source": source, "dir": folder, "total": len(rows), "clear": clear, "bytes": size, "pairs": pairs}


def mark_folder(db, source, folder):
    with db:
        rows = _folder_rows(db, source, folder)
        kept = {r["id"]: r for r in _by_ids(db, [r["keeper"] for r in rows])}
        ids = [r["id"] for r in rows if r["safe_extra"] and r["decision"] is None and r["keeper"] in kept
               and not (kept[r["keeper"]]["source"] == source
                        and drives.inside(kept[r["keeper"]]["dir"], folder))]
        return decide(db, ids, "delete")
