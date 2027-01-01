"""Library timeline, search results and one-item lookup. Reads the index only."""
from datetime import date

from . import albums, drives, events, library, search

# Capture date, falling back to the file's modified time (already stored in `taken` at scan).
WHEN = "COALESCE(NULLIF(taken,''), strftime('%Y-%m-%dT%H:%M:%S', mtime/1000000000, 'unixepoch'))"
DAY = f"substr({WHEN},1,10)"


def where(f, db=None):
    """All indexed photos and videos, including ones already kept or marked."""
    sql, args = [library.ITEM], []
    if f.get("sources") is not None:
        ids = [int(i) for i in f["sources"]]
        sql.append(f"source IN ({','.join('?' * len(ids))})" if ids else "0")
        args += ids
    if f.get("folder"):
        sql.append("instr(lower(dir), lower(?))>0")
        args.append(f["folder"])
    if f.get("from"):
        sql.append(f"{DAY}>=?")
        args.append(f["from"])
    if f.get("to"):
        sql.append(f"{DAY}<=?")
        args.append(f["to"])
    if f.get("kind") in ("photo", "video"):
        sql.append("kind=?")
        args.append(f["kind"])
    if f.get("min_size"):
        sql.append("item_size>=?")
        args.append(int(f["min_size"]))
    if f.get("camera") == "-":
        sql.append("camera IS NULL")
    elif f.get("camera"):
        sql.append("camera=?")
        args.append(f["camera"])
    if f.get("place") in ("yes", "no"):
        sql.append(f"lat IS {'NOT ' if f['place'] == 'yes' else ''}NULL")
    if f.get("similar") == "yes":
        sql.append(f"is_extra=0 AND {library.ALIKE}")
    elif f.get("similar") == "no":
        sql.append(f"NOT (is_extra=0 AND {library.ALIKE})")
    if f.get("box"):
        west, south, east, north = (float(x) for x in f["box"])
        sql.append("lat BETWEEN ? AND ? AND lon BETWEEN ? AND ?")
        args += [south, north, west, east]
    if f.get("fav") in (True, "yes", "1", 1):
        sql.append("fav=1")
    if f.get("album"):
        ids = albums.album_ids(db, f["album"]) if db is not None else []
        sql.append(f"id IN ({','.join('?' * len(ids))})" if ids else "0")
        args += ids
    if f.get("event"):
        ids = events.ids_for(db, f["event"]) if db is not None else []
        sql.append(f"id IN ({','.join('?' * len(ids))})" if ids else "0")
        args += ids
    if f.get("onthisday"):
        days = on_this_day_keys(f.get("today"))
        bits = " OR ".join([f"(substr({DAY},6,2)=? AND substr({DAY},9,2)=? AND substr({DAY},1,4)<?)"] * len(days))
        sql.append(f"({bits})")
        year = str((f.get("today") or date.today().isoformat())[:4])
        for month, day in days:
            args += [f"{month:02d}", f"{day:02d}", year]
    q = (f.get("q") or "").strip()
    if q:
        extra_ids = None
        if db is not None:
            from . import smartsearch
            clip_on = db.setting("clip_enabled", "0") == "1"
            kept, _err = smartsearch.clip_ids(db, q, 200, clip_on, other_hits=True)
            extra_ids = [fid for _sim, fid in kept]
        extra, extra_args = search.clause(q, extra_ids=extra_ids)
        if extra:
            sql.append(extra)
            args += extra_args
    return " AND ".join(sql), args


def leap(year):
    return year % 4 == 0 and (year % 100 != 0 or year % 400 == 0)


def on_this_day_keys(today=None):
    """Month/day pairs that count as 'this day'. Feb 29 photos also show on Feb 28 in a non-leap year."""
    if isinstance(today, date):
        d = today
    elif today:
        d = date.fromisoformat(str(today)[:10])
    else:
        d = date.today()
    keys = [(d.month, d.day)]
    if d.month == 2 and d.day == 28 and not leap(d.year):
        keys.append((2, 29))
    return keys


def on_this_day(db, today=None, f=None):
    """Photos from this calendar date in past years, grouped by year."""
    today = today or date.today()
    if not isinstance(today, date):
        today = date.fromisoformat(str(today)[:10])
    filt = dict(f or {})
    filt["onthisday"] = True
    filt["today"] = today.isoformat()
    w, a = where(filt, db)
    rows = db.all(f"SELECT * FROM files WHERE {w} ORDER BY {WHEN} DESC, id DESC", a)
    online = online_ids(db)
    names = {s["id"]: s["name"] for s in db.all("SELECT id, name FROM sources")}
    years, index = [], {}
    for r in rows:
        y = (r["taken"] or "")[:4]
        bucket = index.get(y)
        if not bucket:
            bucket = index[y] = {"year": y, "count": 0, "items": []}
            years.append(bucket)
        item = public(r, online)
        item["drive"] = names.get(r["source"], "Removed drive")
        bucket["items"].append(item)
        bucket["count"] += 1
    return {"today": today.isoformat(), "years": years, "total": sum(y["count"] for y in years)}


def public(r, online):
    item = library.public(r)
    item["offline"] = r["source"] not in online
    item["rel"] = r["rel"]
    item["drive"] = None
    item["alike"] = bool(r["similar"] and not r["is_extra"])
    item["fav"] = bool(r["fav"]) if "fav" in r.keys() else False
    item["albums"] = r["albums"] if "albums" in r.keys() else ""
    return item


def online_ids(db):
    return {s["id"] for s in db.all("SELECT * FROM sources") if drives.root(s)}


def items(db, f, offset=0, limit=120, day=None):
    w, a = where(f, db)
    if day:
        w, a = f"{w} AND {DAY}=?", [*a, day]
    limit, offset = max(1, min(int(limit), 500)), max(0, int(offset))
    rows = db.all(f"SELECT * FROM files WHERE {w} ORDER BY {WHEN} DESC, id DESC LIMIT ? OFFSET ?",
                  [*a, limit, offset])
    online = online_ids(db)
    names = {s["id"]: s["name"] for s in db.all("SELECT id, name FROM sources")}
    out = []
    why = {}
    q = (f.get("q") or "").strip()
    if q:
        from . import smartsearch
        why, _err = smartsearch.why_for(db, q, db.setting("clip_enabled", "0") == "1")
    for r in rows:
        item = public(r, online)
        item["drive"] = names.get(r["source"], "Removed drive")
        if q:
            item["why"] = why.get(r["id"], [])
        out.append(item)
    total = db.one(f"SELECT COUNT(*) n FROM files WHERE {w}", a)["n"]
    return {"items": out, "total": total, "offset": offset}


def count(db, f=None):
    w, a = where(f or {}, db)
    return db.one(f"SELECT COUNT(*) n FROM files WHERE {w}", a)["n"]


def timeline(db, f):
    """Year → month → day counts, newest first. Small even at 100k items."""
    w, a = where(f, db)
    rows = db.all(
        f"SELECT substr({WHEN},1,4) y, substr({WHEN},6,2) m, {DAY} d, COUNT(*) n "
        f"FROM files WHERE {w} GROUP BY 1,2,3 ORDER BY 1 DESC, 2 DESC, 3 DESC", a)
    years, index = [], {}
    for r in rows:
        y = index.get(r["y"])
        if not y:
            y = index[r["y"]] = {"year": r["y"], "count": 0, "months": [], "_m": {}}
            years.append(y)
        y["count"] += r["n"]
        mo = y["_m"].get(r["m"])
        if not mo:
            mo = y["_m"][r["m"]] = {"month": f"{r['y']}-{r['m']}", "count": 0, "days": []}
            y["months"].append(mo)
        mo["count"] += r["n"]
        mo["days"].append({"day": r["d"], "count": r["n"]})
    for y in years:
        y.pop("_m")
    total = sum(y["count"] for y in years)
    return {"years": years, "total": total}


def cameras(db, f):
    w, a = where({k: v for k, v in (f or {}).items() if k != "camera"}, db)
    return [dict(r) for r in db.all(
        f"SELECT camera, COUNT(*) n FROM files WHERE {w} GROUP BY camera ORDER BY n DESC LIMIT 40", a)]


def item(db, fid, f=None):
    r = db.one(f"SELECT * FROM files WHERE id=? AND {library.ITEM}", (int(fid),))
    if not r:
        raise ValueError("That photo is no longer in the library.")
    src = db.one("SELECT * FROM sources WHERE id=?", (r["source"],))
    online = online_ids(db)
    out = public(r, online)
    out["drive"] = src["name"] if src else "Removed drive"
    out["path"] = f"{out['drive']} / {r['rel']}"
    root = src and drives.root(src)
    out["original"] = bool(root)
    if not root and src:
        out["offline_message"] = f"Plug in {src['name']} to open the original."
    # Neighbours in the current search and filters, for ←/→ in the viewer.
    w, a = where(f or {}, db)
    nxt = db.one(f"SELECT id FROM files WHERE {w} AND ({WHEN} < ? OR ({WHEN} = ? AND id < ?)) "
                 f"ORDER BY {WHEN} DESC, id DESC LIMIT 1", [*a, r["taken"] or "", r["taken"] or "", r["id"]])
    prv = db.one(f"SELECT id FROM files WHERE {w} AND ({WHEN} > ? OR ({WHEN} = ? AND id > ?)) "
                 f"ORDER BY {WHEN}, id LIMIT 1", [*a, r["taken"] or "", r["taken"] or "", r["id"]])
    out["next"] = nxt["id"] if nxt else None
    out["prev"] = prv["id"] if prv else None
    kids = db.all("SELECT id, name, kind, rel, size FROM files WHERE parent=? AND state='ok'", (r["id"],))
    out["parts"] = [dict(k) for k in kids]
    out["alike_items"] = alike_items(db, r, online)
    out["fav"] = albums.is_fav(db, r)
    out["album_list"] = albums.albums_for(db, r)
    return out


def alike_items(db, r, online):
    """Lookalikes in the same similar group, including this photo."""
    if not r["similar"] or r["is_extra"]:
        return []
    names = {s["id"]: s["name"] for s in db.all("SELECT id, name FROM sources")}
    group = library.similar_group(db, r["similar"])
    out = []
    for it in group["items"]:
        row = db.one("SELECT * FROM files WHERE id=?", (it["id"],))
        if not row:
            continue
        item = public(row, online)
        item["drive"] = names.get(row["source"], "Removed drive")
        item["keep"] = it["id"] == it["keeper"]
        out.append(item)
    return out if len(out) > 1 else []


def original_path(db, fid):
    r = db.one("SELECT * FROM files WHERE id=?", (int(fid),))
    if not r:
        raise ValueError("That photo is no longer in the library.")
    src = db.one("SELECT * FROM sources WHERE id=?", (r["source"],))
    if not src:
        raise ValueError("That drive is no longer in the list.")
    root = drives.root(src)
    if not root:
        raise ValueError(f"Plug in {src['name']} to open the original.")
    import os
    path = os.path.join(root, r["rel"])
    if not os.path.isfile(path):
        raise ValueError(f"Plug in {src['name']} to open the original.")
    return r, src, path
