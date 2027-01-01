"""One search over the photo index.

Later fields (content labels, OCR text, city names) plug in by adding a column
to `files` and listing it in FIELDS. `clause()` is the only matcher the rest of
the app calls."""
import re
import unicodedata
from datetime import date, timedelta

# Text columns. `place` still matches lat/lon; city, labels and OCR are columns on files.
# `albums` holds the names of user albums this photo is in.
FIELDS = ("name", "dir", "camera", "place", "city", "region", "country", "labels", "ocr", "albums")

MONTHS = {m: i for i, names in enumerate((
    ("january", "jan"), ("february", "feb"), ("march", "mar"), ("april", "apr"),
    ("may",), ("june", "jun"), ("july", "jul"), ("august", "aug"),
    ("september", "sep", "sept"), ("october", "oct"), ("november", "nov"),
    ("december", "dec")), 1) for m in names}

ISO = re.compile(r"^(\d{4})-(\d{2})-(\d{2})$")
YEAR = re.compile(r"^(\d{4})$")
YM = re.compile(r"^(\d{4})-(\d{2})$")
PLACE_SQL = "CASE WHEN lat IS NULL THEN '' ELSE (CAST(lat AS TEXT) || ',' || CAST(lon AS TEXT)) END"


def _month_end(y, m):
    return date(y + (m == 12), 1 if m == 12 else m + 1, 1) - timedelta(days=1)


def _summer(year):
    return date(year, 6, 1), date(year, 8, 31)


def _winter(january_year):
    """Winter named by its January: Dec of the year before through Feb."""
    end = 29 if january_year % 4 == 0 and (january_year % 100 != 0 or january_year % 400 == 0) else 28
    return date(january_year - 1, 12, 1), date(january_year, 2, end)


def _last_summer(today):
    return today.year - 1 if today.month < 9 else today.year


def _this_summer(today):
    return today.year


def _last_winter_january(today):
    # In Jan–Feb we are still in this winter, so last winter ended a year ago.
    return today.year - 1 if today.month <= 2 else today.year


def _this_winter_january(today):
    return today.year + 1 if today.month == 12 else today.year


def parse(q, today=None):
    """Split a query into date ranges and leftover text tokens.

    Understands 2024, june 2024, 2024-06, 2023-07-04, last summer, last winter,
    last year, last month, yesterday and today. Unknown words stay as text.
    """
    today = today or date.today()
    raw = (q or "").strip()
    if not raw:
        return {"dates": [], "text": []}
    parts = re.findall(r'"[^"]+"|\S+', raw)
    tokens = [p[1:-1] if len(p) >= 2 and p[0] == p[-1] == '"' else p for p in parts]
    used, dates, text = set(), [], []
    low = [t.casefold() for t in tokens]

    i = 0
    while i < len(tokens):
        if i in used:
            i += 1
            continue
        a, b = low[i], low[i + 1] if i + 1 < len(tokens) else ""
        pair = f"{a} {b}".strip()
        if pair in ("last summer", "this summer", "last winter", "this winter",
                    "last year", "this year", "last month", "this month"):
            if pair == "last summer":
                dates.append(_summer(_last_summer(today)))
            elif pair == "this summer":
                dates.append(_summer(_this_summer(today)))
            elif pair == "last winter":
                dates.append(_winter(_last_winter_january(today)))
            elif pair == "this winter":
                dates.append(_winter(_this_winter_january(today)))
            elif pair.endswith("year"):
                y = today.year - pair.startswith("last")
                dates.append((date(y, 1, 1), date(y, 12, 31)))
            else:
                first = today.replace(day=1)
                if pair.startswith("last"):
                    first = (first - timedelta(days=1)).replace(day=1)
                dates.append((first, _month_end(first.year, first.month)))
            used.update((i, i + 1))
            i += 2
            continue
        if a in ("yesterday", "today"):
            d = today - timedelta(days=a == "yesterday")
            dates.append((d, d))
            i += 1
            continue
        if m := ISO.match(tokens[i]):
            try:
                d = date(int(m[1]), int(m[2]), int(m[3]))
                dates.append((d, d))
            except ValueError:
                text.append(tokens[i])
            i += 1
            continue
        if m := YM.match(tokens[i]):
            y, mo = int(m[1]), int(m[2])
            if 1 <= mo <= 12:
                dates.append((date(y, mo, 1), _month_end(y, mo)))
                i += 1
                continue
        if a in MONTHS and YEAR.match(b or ""):
            y, mo = int(b), MONTHS[a]
            dates.append((date(y, mo, 1), _month_end(y, mo)))
            i += 2
            continue
        if YEAR.match(a) and b in MONTHS:
            y, mo = int(a), MONTHS[b]
            dates.append((date(y, mo, 1), _month_end(y, mo)))
            i += 2
            continue
        if a in MONTHS:
            mo = MONTHS[a]
            y = today.year - (mo > today.month)
            dates.append((date(y, mo, 1), _month_end(y, mo)))
            i += 1
            continue
        if YEAR.match(a) and 1800 <= int(a) <= 2100:
            y = int(a)
            dates.append((date(y, 1, 1), date(y, 12, 31)))
            i += 1
            continue
        text.append(tokens[i])
        i += 1
    return {"dates": dates, "text": text}


FAV_WORDS = {"fav", "favorite", "favorites", "favourite", "favourites"}


def _album_name(token):
    low = token.casefold()
    if low.startswith("album:"):
        return token[6:].strip()
    return None


def clause(q, today=None, fields=FIELDS, extra_ids=None):
    """SQL AND-fragment and args. Empty query matches everything.

    extra_ids are photos that matched another source, such as CLIP similarity.
    They are OR-ed with the text match so a phrase like "kid on a beach at sunset"
    can still find a picture that does not contain those words.
    """
    parsed = parse(q, today)
    where, args = [], []
    for start, end in parsed["dates"]:
        where.append("substr(taken,1,10)>=? AND substr(taken,1,10)<=?")
        args += [start.isoformat(), end.isoformat()]
    cols = [PLACE_SQL if f == "place" else f"ifnull({f},'')" for f in fields]
    text_where, text_args = [], []
    for token in parsed["text"]:
        if token.casefold() in FAV_WORDS:
            text_where.append("fav=1")
            continue
        album = _album_name(token)
        if album is not None:
            if album:
                text_where.append("instr(lower(ifnull(albums,'')), lower(?))>0")
                text_args.append(album)
            else:
                text_where.append("ifnull(albums,'')!=''")
            continue
        forms = []
        for form in (token, unicodedata.normalize("NFC", token), unicodedata.normalize("NFD", token)):
            if form not in forms:
                forms.append(form)
        bits = [f"instr(lower({c}), lower(?))>0" for c in cols for _ in forms]
        bits.append("source IN (SELECT id FROM sources WHERE instr(lower(name), lower(?))>0)")
        text_where.append(f"({' OR '.join(bits)})")
        for _c in cols:
            text_args += forms
        text_args.append(token)
    ids = [int(i) for i in (extra_ids or [])]
    if text_where and ids:
        marks = ",".join("?" * len(ids))
        where.append(f"(({' AND '.join(text_where)}) OR id IN ({marks}))")
        args += text_args + ids
    elif text_where:
        where += text_where
        args += text_args
    elif ids:
        marks = ",".join("?" * len(ids))
        where.append(f"id IN ({marks})")
        args += ids
    return (" AND ".join(where), args) if where else ("", [])
