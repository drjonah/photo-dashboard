"""Favorites and user albums. Stored in the index only, keyed by content hash
so a rescan or a move by this app still finds the same photo."""
from datetime import datetime

from . import library

ITEM = library.ITEM


def now():
    return datetime.now().isoformat()[:19]


def content_key(row):
    """Stable id for a photo: full hash when we have it, otherwise the quick hash."""
    if not row:
        return None
    full, quick = row["full"], row["quick"]
    if full:
        return "f:" + full
    if quick:
        return "q:" + quick
    return None


def _row(db, fid):
    r = db.one(f"SELECT * FROM files WHERE id=? AND {ITEM}", (int(fid),))
    if not r:
        raise ValueError("That photo is no longer in the library.")
    if not content_key(r):
        raise ValueError("That photo has not been fingerprinted yet.")
    return r


def matches(row, stored):
    """True when this file is the same content as a stored favorite or album item."""
    if not row or not stored:
        return False
    if stored["full"] and row["full"]:
        return stored["full"] == row["full"]
    return bool(stored["quick"] and row["quick"] and stored["quick"] == row["quick"])


def _find_stored(rows, file_row):
    for s in rows:
        if matches(file_row, s):
            return s
    return None


def is_fav(db, row):
    if not row or not row["quick"]:
        return False
    stored = db.all("SELECT * FROM favorites")
    return _find_stored(stored, row) is not None


def album_names(db, row):
    if not row or not row["quick"]:
        return []
    names = []
    for a in db.all("SELECT * FROM albums ORDER BY name"):
        items = db.all("SELECT * FROM album_items WHERE album=?", (a["id"],))
        if _find_stored(items, row):
            names.append(a["name"])
    return names


def albums_for(db, row):
    if not row or not row["quick"]:
        return []
    out = []
    for a in db.all("SELECT * FROM albums ORDER BY name"):
        items = db.all("SELECT * FROM album_items WHERE album=?", (a["id"],))
        if _find_stored(items, row):
            out.append({"id": a["id"], "name": a["name"]})
    return out


def sync(db):
    """Copy favorite and album flags onto files so search can read them."""
    favs = db.all("SELECT * FROM favorites")
    albums = db.all("SELECT * FROM albums")
    members = {a["id"]: db.all("SELECT * FROM album_items WHERE album=?", (a["id"],)) for a in albums}
    with db:
        db.con.execute(f"UPDATE files SET fav=0, albums='' WHERE {ITEM}")
        for r in db.con.execute(f"SELECT id, quick, full FROM files WHERE {ITEM}"):
            fav = 1 if _find_stored(favs, r) else 0
            names = [a["name"] for a in albums if _find_stored(members[a["id"]], r)]
            if fav or names:
                db.con.execute("UPDATE files SET fav=?, albums=? WHERE id=?",
                               (fav, " ".join(names), r["id"]))
        db.rev += 1


def set_fav(db, ids, on=True):
    rows = [_row(db, i) for i in ids]
    with db:
        for r in rows:
            key = content_key(r)
            if on:
                db.con.execute(
                    "INSERT INTO favorites(hash,quick,full,at) VALUES(?,?,?,?) "
                    "ON CONFLICT(hash) DO UPDATE SET quick=excluded.quick, full=excluded.full",
                    (key, r["quick"], r["full"], now()))
            else:
                stored = _find_stored(db.all("SELECT * FROM favorites"), r)
                if stored:
                    db.con.execute("DELETE FROM favorites WHERE hash=?", (stored["hash"],))
    sync(db)
    return {"changed": len(rows), "fav": bool(on)}


def toggle_fav(db, fid):
    r = _row(db, fid)
    return set_fav(db, [fid], on=not is_fav(db, r))


def list_albums(db):
    sync_needed = False
    out = []
    for a in db.all("SELECT * FROM albums ORDER BY name COLLATE NOCASE, id"):
        items = matching_files(db, db.all("SELECT * FROM album_items WHERE album=?", (a["id"],)))
        cover = items[0]["id"] if items else None
        out.append({"id": a["id"], "name": a["name"], "count": len(items), "cover": cover,
                    "created": a["created"]})
    return out


def matching_files(db, stored_rows):
    if not stored_rows:
        return []
    files = db.all(f"SELECT * FROM files WHERE {ITEM} ORDER BY taken DESC, id DESC")
    found, seen = [], set()
    for f in files:
        if f["id"] in seen:
            continue
        if _find_stored(stored_rows, f):
            found.append(f)
            seen.add(f["id"])
    return found


def create_album(db, name):
    name = (name or "").strip()[:80]
    if not name:
        raise ValueError("Give the album a name.")
    if db.one("SELECT 1 FROM albums WHERE name=? COLLATE NOCASE", (name,)):
        raise ValueError("An album with that name already exists.")
    with db:
        aid = db.con.execute("INSERT INTO albums(name,created) VALUES(?,?)", (name, now())).lastrowid
        db.rev += 1
    return {"id": aid, "name": name}


def rename_album(db, aid, name):
    name = (name or "").strip()[:80]
    if not name:
        raise ValueError("Give the album a name.")
    a = db.one("SELECT * FROM albums WHERE id=?", (int(aid),))
    if not a:
        raise ValueError("That album is gone.")
    other = db.one("SELECT 1 FROM albums WHERE name=? COLLATE NOCASE AND id!=?", (name, int(aid)))
    if other:
        raise ValueError("An album with that name already exists.")
    db.run("UPDATE albums SET name=? WHERE id=?", (name, int(aid)))
    sync(db)
    return {"id": int(aid), "name": name}


def delete_album(db, aid):
    a = db.one("SELECT * FROM albums WHERE id=?", (int(aid),))
    if not a:
        raise ValueError("That album is gone.")
    with db:
        db.con.execute("DELETE FROM album_items WHERE album=?", (int(aid),))
        db.con.execute("DELETE FROM albums WHERE id=?", (int(aid),))
    sync(db)
    return {"deleted": int(aid)}


def add_to_album(db, aid, ids):
    a = db.one("SELECT * FROM albums WHERE id=?", (int(aid),))
    if not a:
        raise ValueError("That album is gone.")
    rows = [_row(db, i) for i in ids]
    with db:
        for r in rows:
            key = content_key(r)
            db.con.execute(
                "INSERT INTO album_items(album,hash,quick,full) VALUES(?,?,?,?) "
                "ON CONFLICT(album,hash) DO UPDATE SET quick=excluded.quick, full=excluded.full",
                (int(aid), key, r["quick"], r["full"]))
    sync(db)
    return {"changed": len(rows), "album": int(aid)}


def remove_from_album(db, aid, ids):
    a = db.one("SELECT * FROM albums WHERE id=?", (int(aid),))
    if not a:
        raise ValueError("That album is gone.")
    stored = db.all("SELECT * FROM album_items WHERE album=?", (int(aid),))
    n = 0
    with db:
        for i in ids:
            r = db.one(f"SELECT * FROM files WHERE id=? AND {ITEM}", (int(i),))
            hit = _find_stored(stored, r) if r else None
            if hit:
                db.con.execute("DELETE FROM album_items WHERE album=? AND hash=?", (int(aid), hit["hash"]))
                n += 1
    sync(db)
    return {"changed": n, "album": int(aid)}


def favorite_ids(db):
    return [r["id"] for r in matching_files(db, db.all("SELECT * FROM favorites"))]


def album_ids(db, aid):
    a = db.one("SELECT * FROM albums WHERE id=?", (int(aid),))
    if not a:
        raise ValueError("That album is gone.")
    return [r["id"] for r in matching_files(db, db.all("SELECT * FROM album_items WHERE album=?", (int(aid),)))]
