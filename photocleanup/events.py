"""Auto-group photos into trips and events by time gaps and place.

A trip is a run of photos away from the most common home area, lasting hours
to days. An event is a dense cluster in a short window. Names come from place
and date, such as "San Diego, Jul 2022". Grouping uses the index only.
"""
import hashlib
import math
from collections import Counter
from datetime import datetime, timedelta

from . import library

ITEM = library.ITEM
EVENT_GAP = timedelta(hours=4)
TRIP_GAP = timedelta(hours=36)
TRIP_MIN = timedelta(hours=3)
HOME_KM = 50
PLACE_KM = 80
EVENT_MIN = 2
TRIP_MIN_PHOTOS = 3
MONTHS = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split()


def parse_taken(value):
    if not value:
        return None
    text = str(value).replace("Z", "")
    for fmt in ("%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d"):
        try:
            return datetime.strptime(text[:19] if "T" in fmt or " " in fmt else text[:10], fmt)
        except ValueError:
            continue
    try:
        return datetime.fromisoformat(text[:19])
    except ValueError:
        return None


def haversine(lat1, lon1, lat2, lon2):
    r = 6371.0
    p1, p2 = math.radians(lat1), math.radians(lat2)
    dp = math.radians(lat2 - lat1)
    dl = math.radians(lon2 - lon1)
    a = math.sin(dp / 2) ** 2 + math.cos(p1) * math.cos(p2) * math.sin(dl / 2) ** 2
    return 2 * r * math.asin(min(1.0, math.sqrt(a)))


def _city_key(p):
    if p.get("city"):
        return (p["city"], p.get("region") or "", p.get("country") or "")
    return None


def home_of(photos):
    """Most common city, or the most common GPS cell when cities are missing."""
    cities = Counter(_city_key(p) for p in photos if _city_key(p))
    if cities:
        city, region, country = cities.most_common(1)[0][0]
        pts = [p for p in photos if _city_key(p) == (city, region, country)
               and p.get("lat") is not None and p.get("lon") is not None]
        lat = lon = None
        if pts:
            lat = sorted(p["lat"] for p in pts)[len(pts) // 2]
            lon = sorted(p["lon"] for p in pts)[len(pts) // 2]
        return {"city": city, "region": region, "country": country, "lat": lat, "lon": lon}
    cells = Counter()
    pts = {}
    for p in photos:
        if p.get("lat") is None or p.get("lon") is None:
            continue
        cell = (round(p["lat"] * 2) / 2, round(p["lon"] * 2) / 2)
        cells[cell] += 1
        pts.setdefault(cell, []).append(p)
    if not cells:
        return None
    cell = cells.most_common(1)[0][0]
    group = pts[cell]
    return {"city": None, "region": None, "country": None,
            "lat": sorted(p["lat"] for p in group)[len(group) // 2],
            "lon": sorted(p["lon"] for p in group)[len(group) // 2]}


def is_away(photo, home):
    if not home:
        return False
    key, home_key = _city_key(photo), (home.get("city"), home.get("region") or "", home.get("country") or "")
    if key and home.get("city"):
        return key != home_key
    if photo.get("lat") is not None and home.get("lat") is not None:
        return haversine(photo["lat"], photo["lon"], home["lat"], home["lon"]) > HOME_KM
    return False


def same_place(a, b):
    ka, kb = _city_key(a), _city_key(b)
    if ka and kb:
        return ka == kb
    if a.get("lat") is not None and b.get("lat") is not None:
        return haversine(a["lat"], a["lon"], b["lat"], b["lon"]) <= PLACE_KM
    return True


def place_name(photos):
    cities = Counter(p["city"] for p in photos if p.get("city"))
    if cities:
        return cities.most_common(1)[0][0]
    return None


def name_for(place, start, end):
    """Place plus date, e.g. 'San Diego, Jul 2022' or 'San Diego, Jul 12, 2022'."""
    if start.date() == end.date():
        when = f"{MONTHS[start.month - 1]} {start.day}, {start.year}"
    elif start.year == end.year and start.month == end.month:
        when = f"{MONTHS[start.month - 1]} {start.year}"
    elif start.year == end.year:
        when = f"{MONTHS[start.month - 1]}–{MONTHS[end.month - 1]} {start.year}"
    else:
        when = f"{MONTHS[start.month - 1]} {start.year}–{MONTHS[end.month - 1]} {end.year}"
    return f"{place}, {when}" if place else when


def _load(db):
    rows = db.all(
        f"SELECT id, taken, city, region, country, lat, lon, kind, name FROM files "
        f"WHERE {ITEM} ORDER BY taken, id")
    photos = []
    for r in rows:
        when = parse_taken(r["taken"])
        if not when:
            continue
        photos.append({"id": r["id"], "taken": r["taken"], "when": when, "city": r["city"],
                       "region": r["region"], "country": r["country"], "lat": r["lat"],
                       "lon": r["lon"], "kind": r["kind"], "name": r["name"]})
    return photos


def cluster_events(photos):
    if not photos:
        return []
    groups, current = [], [photos[0]]
    for p in photos[1:]:
        gap = p["when"] - current[-1]["when"]
        if gap > EVENT_GAP or not same_place(current[-1], p):
            groups.append(current)
            current = [p]
        else:
            current.append(p)
    groups.append(current)
    return [g for g in groups if len(g) >= EVENT_MIN]


def cluster_trips(photos, home):
    trips, current, last_away = [], [], None
    for p in photos:
        if is_away(p, home):
            if current and last_away and p["when"] - last_away > TRIP_GAP:
                trips.append(current)
                current = [p]
            else:
                current.append(p)
            last_away = p["when"]
        elif current:
            trips.append(current)
            current, last_away = [], None
    if current:
        trips.append(current)
    out = []
    for g in trips:
        span = g[-1]["when"] - g[0]["when"]
        if len(g) >= TRIP_MIN_PHOTOS and (span >= TRIP_MIN or g[0]["when"].date() != g[-1]["when"].date()):
            out.append(g)
    return out


def _cover(group):
    photos = [p for p in group if p["kind"] == "photo"] or group
    return photos[len(photos) // 2]["id"]


def _record(kind, group):
    start, end = group[0]["when"], group[-1]["when"]
    place = place_name(group)
    city = place
    region = next((p["region"] for p in group if p.get("city") == place and p.get("region")), None)
    country = next((p["country"] for p in group if p.get("city") == place and p.get("country")), None)
    return {"kind": kind, "name": name_for(place, start, end),
            "start": group[0]["taken"], "end": group[-1]["taken"],
            "place": place, "city": city, "region": region, "country": country,
            "cover": _cover(group), "count": len(group), "ids": [p["id"] for p in group]}


def group(photos):
    """Return trip and event records for a list of photo dicts. Used by tests."""
    photos = sorted(photos, key=lambda p: (p["when"], p["id"]))
    home = home_of(photos)
    trips = [_record("trip", g) for g in cluster_trips(photos, home)]
    events = [_record("event", g) for g in cluster_events(photos)]
    return {"home": home, "trips": trips, "events": events}


def signature(db):
    h = hashlib.sha256()
    for r in db.all(f"SELECT id, taken, city, lat, lon, state FROM files WHERE {ITEM} ORDER BY id"):
        h.update(f"{r['id']}|{r['taken']}|{r['city']}|{r['lat']}|{r['lon']}|{r['state']}\n".encode())
    return h.hexdigest()


def recompute(db, force=False):
    """Rebuild trips and events when the indexed photos or places changed."""
    sig = signature(db)
    if not force and db.setting("events_sig") == sig:
        return False
    built = group(_load(db))
    with db:
        db.con.execute("DELETE FROM event_items")
        db.con.execute("DELETE FROM events")
        for rec in [*built["trips"], *built["events"]]:
            eid = db.con.execute(
                "INSERT INTO events(kind,name,start,end,place,city,region,country,cover,count) "
                "VALUES(?,?,?,?,?,?,?,?,?,?)",
                (rec["kind"], rec["name"], rec["start"], rec["end"], rec["place"], rec["city"],
                 rec["region"], rec["country"], rec["cover"], rec["count"])).lastrowid
            db.con.executemany("INSERT INTO event_items(event,file) VALUES(?,?)",
                               [(eid, i) for i in rec["ids"]])
        db.con.execute(
            "INSERT INTO settings(key,value) VALUES('events_sig',?) "
            "ON CONFLICT(key) DO UPDATE SET value=excluded.value", (sig,))
        db.rev += 1
    return True


def listing(db, kind=None):
    recompute(db)
    sql = "SELECT * FROM events"
    args = ()
    if kind in ("trip", "event"):
        sql += " WHERE kind=?"
        args = (kind,)
    sql += " ORDER BY start DESC, id DESC"
    online_covers = []
    out = []
    for r in db.all(sql, args):
        item = dict(r)
        item["ids"] = [x["file"] for x in db.all(
            "SELECT file FROM event_items WHERE event=? ORDER BY file", (r["id"],))]
        # Drop members that left the library (moved to To Delete, drive removed).
        live = [i for i in item["ids"] if db.one(f"SELECT 1 FROM files WHERE id=? AND {ITEM}", (i,))]
        item["count"] = len(live)
        item["ids"] = live
        if item["cover"] not in live and live:
            item["cover"] = live[0]
        if live:
            online_covers.append(item)
            out.append(item)
    return out


def one(db, eid):
    recompute(db)
    r = db.one("SELECT * FROM events WHERE id=?", (int(eid),))
    if not r:
        raise ValueError("That trip or event is gone.")
    item = dict(r)
    item["ids"] = [x["file"] for x in db.all(
        f"SELECT e.file FROM event_items e JOIN files f ON f.id=e.file "
        f"WHERE e.event=? AND {ITEM} ORDER BY f.taken, f.id", (int(eid),))]
    item["count"] = len(item["ids"])
    return item


def ids_for(db, eid):
    return one(db, eid)["ids"]
