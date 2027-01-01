"""Reading photos and videos: fingerprints, dates, sizes, screenshots, thumbnails.
Nothing here ever writes to a source file."""
import hashlib
import json
import os
import re
import struct
import subprocess
import threading
from datetime import datetime
from pathlib import Path

PHOTO = {".heic", ".heif", ".jpg", ".jpeg", ".png"}
VIDEO = {".mov", ".mp4", ".m4v"}
SIDECAR = {".aae"}
KNOWN = PHOTO | VIDEO | SIDECAR
CHUNK = 64 * 1024
META = 1  # raise when more details are read, so rescans fill them in for known files

# Native iPhone and iPad screen sizes, short side first.
SCREENS = {
    (640, 960), (640, 1136), (750, 1334), (828, 1792), (1080, 1920), (1125, 2436),
    (1242, 2208), (1242, 2688), (1080, 2340), (1170, 2532), (1284, 2778), (1179, 2556),
    (1290, 2796), (1206, 2622), (1320, 2868), (1260, 2736), (768, 1024), (1536, 2048),
    (1620, 2160), (1640, 2360), (1668, 2224), (1668, 2388), (2048, 2732), (1488, 2266),
}
SHOT_NAME = re.compile(r"screen[ _-]?shot|screen[ _-]?recording|^rpreplay", re.I)


def quick_hash(path, size):
    """Cheap fingerprint: size plus the start, middle and end. Only narrows the search;
    files are never called identical until full_hash agrees."""
    h = hashlib.sha256(str(size).encode())
    with open(path, "rb") as f:
        for off in sorted({0, max(0, size // 2 - CHUNK // 2), max(0, size - CHUNK)}):
            f.seek(off)
            h.update(f.read(CHUNK))
    return h.hexdigest()


def full_hash(path, tick=None):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while block := f.read(1 << 20):
            h.update(block)
            if tick:
                tick(len(block))
    return h.hexdigest()


# ---- metadata -------------------------------------------------------------

def _tiff(b):
    """Pull camera, dates, user comment and GPS position out of an EXIF block."""
    out = {}
    try:
        e = "<" if b[:2] == b"II" else ">"
        sizes = {1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 7: 1, 9: 4, 10: 8}

        def ratios(at, n):
            v = struct.unpack_from(e + "II" * n, b, at)
            return [v[k] / v[k + 1] if v[k + 1] else 0 for k in range(0, 2 * n, 2)]

        def ifd(off, depth=0):
            for i in range(struct.unpack_from(e + "H", b, off)[0]):
                p = off + 2 + i * 12
                tag, typ, n = struct.unpack_from(e + "HHI", b, p)
                ln = sizes.get(typ, 1) * n
                at = p + 8 if ln <= 4 else struct.unpack_from(e + "I", b, p + 8)[0]
                if depth == 2:
                    if tag in (1, 3):
                        out["ns" if tag == 1 else "ew"] = b[at:at + 1].decode("latin1").upper()
                    elif tag in (2, 4) and typ == 5 and n == 3:
                        d, m, s = ratios(at, 3)
                        out["lat" if tag == 2 else "lon"] = d + m / 60 + s / 3600
                elif tag == 0x8825 and depth == 0:
                    ifd(struct.unpack_from(e + "I", b, p + 8)[0], 2)
                elif tag == 0x8769 and depth == 0:
                    ifd(struct.unpack_from(e + "I", b, p + 8)[0], 1)
                elif tag in (0x010F, 0x0110, 0x0132, 0x9003, 0x9286):
                    out[tag] = b[at:at + min(ln, 200)].replace(b"\0", b"").decode("latin1").strip()
        ifd(struct.unpack_from(e + "I", b, 4)[0])
    except (struct.error, IndexError):
        pass
    return out


def _place(lat, lon):
    """A usable position, or nothing. Cameras without a fix often write 0, 0."""
    if lat is None or lon is None or not (abs(lat) <= 90 and abs(lon) <= 180) or (lat == 0 and lon == 0):
        return {"lat": None, "lon": None}
    return {"lat": round(lat, 6), "lon": round(lon, 6)}


def _exif_date(s):
    try:
        return datetime.strptime(s[:19], "%Y:%m:%d %H:%M:%S").isoformat()
    except (ValueError, TypeError):
        return None


def _jpeg_size(b):
    i = 2
    while i + 9 < len(b) and b[i] == 0xFF:
        m = b[i + 1]
        if m in (0xC0, 0xC1, 0xC2):
            h, w = struct.unpack_from(">HH", b, i + 5)
            return w, h
        i += 2 + struct.unpack_from(">H", b, i + 2)[0]
    return None, None


def photo_info(path, ext):
    with open(path, "rb") as f:
        b = f.read(256 * 1024)
        w = h = None
        if b[:8] == b"\x89PNG\r\n\x1a\n":
            w, h = struct.unpack_from(">II", b, 16)
            k = b.find(b"eXIf")
            tiff = b[k + 4:] if k > 0 else b""
        else:
            pat = re.compile(rb"Exif\0\0(?=II\*\0|MM\0\*)")
            m = pat.search(b)
            if not m and ext in (".heic", ".heif"):
                b += f.read(4 * 1024 * 1024)
                m = pat.search(b)
            tiff = b[m.end():m.end() + 65536] if m else b""
            if b[:2] == b"\xff\xd8":
                w, h = _jpeg_size(b)
            else:
                dims = [struct.unpack_from(">II", b, x.end() + 4)
                        for x in re.finditer(rb"ispe", b[:CHUNK]) if x.end() + 12 <= len(b)]
                if dims:
                    w, h = max(dims, key=lambda d: d[0] * d[1])
    ex = _tiff(tiff) if tiff else {}
    tagged = "screenshot" in ex.get(0x9286, "").lower() or b"<exif:UserComment>" in b and b"Screenshot" in b
    screen = bool(w and h and tuple(sorted((w, h))) in SCREENS)
    shot = bool(SHOT_NAME.search(os.path.basename(path)) or tagged
                or (screen and not ex.get(0x010F)
                    and (ext == ".png" or not _exif_date(ex.get(0x9003)))
                    and ext in (".png", ".heic")))
    lat, lon = ex.get("lat"), ex.get("lon")
    if lat is not None and ex.get("ns") == "S":
        lat = -lat
    if lon is not None and ex.get("ew") == "W":
        lon = -lon
    return {"width": w, "height": h, "shot": shot, "duration": None,
            "camera": ex.get(0x0110) or ex.get(0x010F) or None, **_place(lat, lon),
            "taken": _exif_date(ex.get(0x9003)) or _exif_date(ex.get(0x0132))}


BLANK = {"width": None, "height": None, "duration": None, "taken": None, "shot": False,
         "camera": None, "lat": None, "lon": None}


def video_info(path):
    out = dict(BLANK)
    try:
        r = subprocess.run(
            ["ffprobe", "-v", "error", "-show_entries",
             "format=duration:format_tags:stream=codec_type,width,height",
             "-of", "json", path], capture_output=True, timeout=60)
        d = json.loads(r.stdout or b"{}")
    except (OSError, ValueError, subprocess.TimeoutExpired):
        d = {}
    fmt = d.get("format", {})
    tags = {k.lower(): v for k, v in fmt.get("tags", {}).items()}
    for s in d.get("streams", []):
        if s.get("codec_type") == "video" and s.get("width"):
            out["width"], out["height"] = s["width"], s["height"]
            break
    try:
        out["duration"] = float(fmt["duration"])
    except (KeyError, ValueError):
        pass
    out["camera"] = tags.get("com.apple.quicktime.model") or tags.get("model") or None
    where = tags.get("com.apple.quicktime.location.iso6709") or tags.get("location") or ""
    if m := re.match(r"([+-]\d+(?:\.\d+)?)([+-]\d+(?:\.\d+)?)", where):
        out.update(_place(float(m[1]), float(m[2])))
    when = tags.get("com.apple.quicktime.creationdate") or tags.get("creation_time")
    if when and not when.startswith(("1904", "1970")):
        out["taken"] = when[:19]
    out["shot"] = bool(SHOT_NAME.search(os.path.basename(path))
                       or "replaykit" in json.dumps(tags).lower())
    return out


def info(path, ext, mtime_ns):
    if ext in SIDECAR:
        d = dict(BLANK)
    elif ext in VIDEO:
        d = video_info(path)
    else:
        d = photo_info(path, ext)
    d["taken"] = d["taken"] or datetime.fromtimestamp(mtime_ns / 1e9).isoformat()[:19]
    return d


# ---- thumbnails -----------------------------------------------------------

class Thumbs:
    """JPEG cache keyed by content, so identical files share one picture and photos on an
    unplugged drive can still be shown. Oldest pictures are dropped past the size cap."""

    def __init__(self, home, cap=1_000_000_000):
        self.dir = Path(home) / "thumbs"
        self.dir.mkdir(parents=True, exist_ok=True)
        self.cap = cap
        self.slots = threading.Semaphore(4)
        self.made = 0

    def cached(self, key, px):
        p = self.dir / f"{key[:40]}-{px}.jpg"
        if p.exists():
            os.utime(p)
            return p
        return None

    def get(self, key, px, path, kind):
        if p := self.cached(key, px):
            return p
        out = self.dir / f"{key[:40]}-{px}.jpg"
        tmp = self.dir / f"{key[:40]}-{px}-{threading.get_ident()}.tmp.jpg"
        with self.slots:
            if out.exists():
                return out
            if kind == "video":
                scale = f"scale='min({px},iw)':'min({px},ih)':force_original_aspect_ratio=decrease"
                cmds = [["ffmpeg", "-v", "error", "-y", "-ss", t, "-i", path, "-frames:v", "1",
                         "-vf", scale, "-q:v", "4", str(tmp)] for t in ("0.5", "0")]
            else:
                cmds = [["sips", "-s", "format", "jpeg", "-s", "formatOptions", "75",
                         "-Z", str(px), path, "--out", str(tmp)]]
            for c in cmds:
                try:
                    subprocess.run(c, capture_output=True, timeout=60)
                except (OSError, subprocess.TimeoutExpired):
                    continue
                if tmp.exists() and tmp.stat().st_size:
                    os.replace(tmp, out)
                    break
            tmp.unlink(missing_ok=True)
        self.made += 1
        if self.made % 200 == 1:
            self.prune()
        return out if out.exists() else None

    def prune(self):
        files = []
        for p in self.dir.glob("*.jpg"):
            try:
                s = p.stat()
                files.append((s.st_mtime, s.st_size, p))
            except OSError:
                pass
        total = sum(f[1] for f in files)
        for _, size, p in sorted(files):
            if total <= self.cap:
                break
            p.unlink(missing_ok=True)
            total -= size
