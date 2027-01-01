"""One search across filename, date, camera, place, Vision labels, OCR text and optional CLIP."""
import json
import re

from . import clipsearch, library

ITEM = library.ITEM
FTS_SAFE = re.compile(r"[^\w\s]+", re.UNICODE)


def _tokens(q):
    return [t for t in re.split(r"\s+", q.strip()) if t]


def _fts_query(q):
    parts = []
    for t in _tokens(q):
        t = FTS_SAFE.sub(" ", t).strip()
        if t:
            parts.append('"' + t.replace('"', "") + '"')
    return " AND ".join(parts)


def _why_text(ocr, q):
    low, needle = (ocr or "").lower(), q.lower()
    if needle in low:
        i = low.index(needle)
        snippet = " ".join(ocr[max(0, i - 12):i + len(q) + 12].split())
        return f"text: '{snippet}'"
    for t in _tokens(q):
        if t.lower() in low:
            return f"text: '{t}'"
    return "text match"


def clip_ids(db, q, limit=120, clip_on=False, other_hits=False):
    """File ids whose CLIP embedding looks like the query. Empty when CLIP is off."""
    if not clip_on or not clipsearch.ready(db.home):
        return [], None
    try:
        limit = int(limit)
    except (TypeError, ValueError):
        limit = 120
    try:
        qv = clipsearch.embed_text(db.home, q)
        scored = []
        for r in db.all("SELECT file, embedding FROM clip"):
            sim = clipsearch.cosine(qv, clipsearch.unpack(r["embedding"]))
            scored.append((sim, r["file"]))
        scored.sort(reverse=True)
        kept = [(s, i) for s, i in scored if s >= 0.27][: max(limit, 40)]
        if not kept and not other_hits:
            kept = scored[: min(12, len(scored))]
        return kept, None
    except Exception as e:
        return [], str(e) or type(e).__name__


def why_for(db, q, clip_on=False):
    """Map of file id → match reasons for the current query."""
    found = search(db, q, 2000, clip_on)
    return {i["id"]: i.get("why") or [] for i in found["items"]}, found.get("clip_error")


def search(db, q, limit=120, clip_on=False):
    q = (q or "").strip()
    if not q:
        return {"items": [], "total": 0, "query": q}
    try:
        limit = int(limit)
    except (TypeError, ValueError):
        limit = 120
    like = f"%{q}%"
    hits = {}

    def add(fid, score, why):
        cur = hits.get(fid)
        if not cur:
            hits[fid] = {"score": score, "why": [why]}
        else:
            cur["score"] = max(cur["score"], score) + score * 0.15
            if why not in cur["why"]:
                cur["why"].append(why)

    rows = db.all(
        f"SELECT f.*, p.city AS place_city, p.region AS place_region, p.country AS place_country, "
        f"v.labels AS vision_labels, v.ocr AS vision_ocr FROM files f "
        f"LEFT JOIN places p ON p.file=f.id LEFT JOIN vision v ON v.file=f.id WHERE {ITEM}")
    by_id = {r["id"]: r for r in rows}
    ql = q.lower()

    for r in rows:
        name = r["name"] or ""
        if ql in name.lower():
            add(r["id"], 80, f"filename: {name}")
        cam = r["camera"] or ""
        if cam and ql in cam.lower():
            add(r["id"], 55, f"camera: {cam}")
        taken = r["taken"] or ""
        if taken and ql in taken.lower():
            add(r["id"], 50, f"date: {taken[:10]}")
        city, region, country = r["place_city"] or r["city"], r["place_region"] or r["region"], r["place_country"] or r["country"]
        place_bits = [x for x in (city, region, country) if x]
        place = ", ".join(place_bits)
        if place and any(ql in (x or "").lower() for x in place_bits):
            add(r["id"], 90, f"place: {place}")
        labels = []
        try:
            labels = json.loads(r["vision_labels"] or "[]")
        except (TypeError, ValueError):
            labels = []
        if not labels and r["labels"]:
            labels = [{"name": n, "confidence": 0} for n in str(r["labels"]).split()]
        for lab in labels:
            raw = lab.get("name") if isinstance(lab, dict) else str(lab)
            pretty = (raw or "").replace("_", " ")
            if pretty and (ql in pretty.lower() or ql in (raw or "").lower()):
                conf = float(lab.get("confidence") or 0) if isinstance(lab, dict) else 0
                add(r["id"], 70 + conf * 10, f"label: {pretty}")
                break
        ocr = r["vision_ocr"] or r["ocr"] or ""
        if ocr and ql in ocr.lower():
            add(r["id"], 85, _why_text(ocr, q))

    fts = _fts_query(q)
    if fts:
        try:
            for r in db.all("SELECT rowid FROM smart_fts WHERE smart_fts MATCH ?", (fts,)):
                fid = r["rowid"]
                if fid in by_id and fid not in hits:
                    row = by_id[fid]
                    ocr = row["vision_ocr"] or row["ocr"] or ""
                    add(fid, 60, _why_text(ocr, q) if ocr else "text match")
        except Exception:
            pass

    kept, clip_error = clip_ids(db, q, limit, clip_on, other_hits=bool(hits))
    for sim, fid in kept:
        if fid in by_id:
            add(fid, 30 + sim * 50, f"looks like this ({sim:.2f})")

    ranked = sorted(hits.items(), key=lambda kv: (-kv[1]["score"], kv[0]))
    items = []
    for fid, meta in ranked[: min(int(limit), 2000)]:
        r = by_id.get(fid)
        if not r:
            continue
        item = library.public(r)
        item["why"] = meta["why"]
        item["score"] = round(meta["score"], 3)
        city, region, country = r["place_city"] or r["city"], r["place_region"] or r["region"], r["place_country"] or r["country"]
        if city or country:
            item["place"] = ", ".join(x for x in (city, region, country) if x)
        items.append(item)
    out = {"items": items, "total": len(ranked), "query": q}
    if clip_error:
        out["clip_error"] = clip_error
    return out
