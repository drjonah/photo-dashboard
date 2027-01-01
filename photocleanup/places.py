"""Offline reverse geocoding. GPS stays on this Mac; lookup uses a bundled GeoNames extract."""
import gzip
import math
from functools import lru_cache
from pathlib import Path

DATA = Path(__file__).parent / "data" / "cities15000.tsv.gz"
# Beyond this, a nearest city is more misleading than useful (open ocean, remote ice).
MAX_KM = 80


def _haversine(lat1, lon1, lat2, lon2):
    r = 6371.0
    p1, p2 = math.radians(lat1), math.radians(lat2)
    dp = math.radians(lat2 - lat1)
    dl = math.radians(lon2 - lon1)
    a = math.sin(dp / 2) ** 2 + math.cos(p1) * math.cos(p2) * math.sin(dl / 2) ** 2
    return 2 * r * math.asin(min(1.0, math.sqrt(a)))


@lru_cache(maxsize=1)
def _cities():
    rows = []
    with gzip.open(DATA, "rt", encoding="utf-8") as f:
        next(f)
        for line in f:
            name, lat, lon, region, country, cc, pop = line.rstrip("\n").split("\t")
            rows.append((name, float(lat), float(lon), region, country, cc, int(pop or 0)))
    rows.sort(key=lambda r: r[1])
    return rows


def lookup(lat, lon):
    """Nearest city, or None if the coordinates are missing or far from any city."""
    if lat is None or lon is None:
        return None
    cities = _cities()
    # Latitude band first: 1 degree is about 111 km, so ±1.2° covers MAX_KM with margin.
    lo, hi = lat - 1.2, lat + 1.2
    # Binary search the sorted latitudes.
    a, b = 0, len(cities)
    while a < b:
        m = (a + b) // 2
        if cities[m][1] < lo:
            a = m + 1
        else:
            b = m
    nearby = []
    for row in cities[a:]:
        name, clat, clon, region, country, cc, pop = row
        if clat > hi:
            break
        d = _haversine(lat, lon, clat, clon)
        if d <= MAX_KM:
            nearby.append((d, pop, row))
    if not nearby:
        return None
    nearby.sort()
    nearest_d, _, nearest = nearby[0]
    # Neighbourhoods such as Chinatown sit inside a larger city people actually search for.
    big = [x for x in nearby if x[0] <= 6 and x[1] >= 100_000]
    chosen_d, _, chosen = max(big, key=lambda x: x[1]) if big else (nearest_d, nearest[6], nearest)
    return {"city": chosen[0], "region": chosen[3], "country": chosen[4], "cc": chosen[5],
            "km": round(chosen_d, 2)}


def label(place):
    if not place:
        return ""
    parts = [place.get("city"), place.get("region"), place.get("country")]
    return ", ".join(p for p in parts if p)
