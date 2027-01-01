"""Made-up photos on two pretend drives, for trying the app without any risk."""
import os
import shutil
import struct
import subprocess
from datetime import datetime, timedelta
from pathlib import Path

from .db import DB

SCENES = [
    "gradients=s=1600x1200:c0=0x{a}:c1=0x{b}:x0=0:y0=0:x1=0:y1=1200:seed={i}:d=1",
    "mandelbrot=s=1600x1200:start_scale={z}:end_scale={z}:inner=convergence",
    "gradients=s=1600x1200:type=radial:c0=0x{b}:c1=0x{a}:nb_colors=2:seed={i}:d=1",
    "gradients=s=1600x1200:type=spiral:c0=0x{a}:c1=0x{b}:nb_colors=2:seed={i}:d=1",
    "color=0x{a}:s=1600x1200,drawbox=x={x}:y=300:w=500:h=500:c=0x{b}:t=fill,drawbox=x=0:y=900:w=1600:h=300:c=white@0.5:t=fill",
]
COLORS = ["e76f51", "f4a261", "2a9d8f", "264653", "e9c46a", "3a86ff", "8338ec", "ff006e", "588157", "bc6c25"]


def _ff(*args):
    subprocess.run(["ffmpeg", "-v", "error", "-y", *map(str, args)], check=True)


PLACES = [(45.5231, -122.6765), (37.8021, -122.4488), (35.6595, 139.7005), (48.8606, 2.3376), (45.3736, -121.6960)]
PHONES = ["iPhone 11", "iPhone 13 Pro", None]


def _exif(model, when, lat, lon):
    """A small EXIF block with camera, date and position, as a phone would write."""
    text = lambda s: s.encode() + b"\0"
    def dms(v):
        v = abs(v)
        d, m = int(v), int(v * 60 % 60)
        return struct.pack(">6I", d, 1, m, 1, round((v * 3600 % 60) * 1000), 1000)
    def ifd(at, tags):
        """Tags are (id, type, count, bytes). Returns the directory followed by its long values."""
        head, tail, free = struct.pack(">H", len(tags)), b"", at + 2 + 12 * len(tags) + 4
        for tag, typ, n, val in tags:
            if len(val) <= 4:
                head += struct.pack(">HHI", tag, typ, n) + val.ljust(4, b"\0")
            else:
                head += struct.pack(">HHII", tag, typ, n, free + len(tail))
                tail += val + b"\0" * (len(val) % 2)
        return head + b"\0\0\0\0" + tail
    stamp = text(when.strftime("%Y:%m:%d %H:%M:%S"))
    first = lambda sub, gps: ifd(8, [(0x010F, 2, 6, text("Apple")), (0x0110, 2, len(model) + 1, text(model)),
                                     (0x8769, 4, 1, struct.pack(">I", sub)), (0x8825, 4, 1, struct.pack(">I", gps))])
    sub_at = 8 + len(first(0, 0))
    sub = ifd(sub_at, [(0x9003, 2, 20, stamp)])
    gps_at = sub_at + len(sub)
    gps = ifd(gps_at, [(1, 2, 2, b"N\0" if lat >= 0 else b"S\0"), (2, 5, 3, dms(lat)),
                       (3, 2, 2, b"E\0" if lon >= 0 else b"W\0"), (4, 5, 3, dms(lon))])
    body = b"Exif\0\0MM\0*\0\0\0\x08" + first(sub_at, gps_at) + sub + gps
    return b"\xff\xe1" + struct.pack(">H", len(body) + 2) + body


def _tag(jpg, i, when):
    """Give a made-up photo a camera and a place. Every third one has neither, like a saved picture."""
    if PHONES[i % 3]:
        lat, lon = PLACES[i // 6 % 5]
        b = jpg.read_bytes()
        jpg.write_bytes(b[:2] + _exif(PHONES[i % 3], when, lat + i % 7 * 0.004, lon + i % 5 * 0.006) + b[2:])


def _stamp(path, when):
    t = when.timestamp()
    os.utime(path, (t, t))


def build(root, home):
    if (root / "ready").exists():
        return
    print("Making sample photos, about a minute...", flush=True)
    shutil.rmtree(root, ignore_errors=True)
    shutil.rmtree(home, ignore_errors=True)
    main_, old = root / "Main library", root / "Old Seagate"
    photos, day = main_ / "Photos/2022/July", datetime(2022, 7, 1, 9)
    photos.mkdir(parents=True)
    made = []
    for i in range(30):
        a, b = COLORS[i % 10], COLORS[(i * 3 + 4) % 10]
        src = (SCENES[i % len(SCENES)].format(a=a, b=b, i=i + 1, x=100 + i * 30, z=round(3 / (i + 1), 3))
               + f",drawbox=x={40 + i * 35}:y={60 + i * 20}:w=220:h=220:c=0x{COLORS[(i + 5) % 10]}:t=fill")
        heic = i % 3 == 0
        jpg = photos / f"IMG_{3300 + i}.JPG"
        _ff("-f", "lavfi", "-i", src, "-frames:v", 1, "-q:v", 2 + i % 6, jpg)
        _tag(jpg, i, day + timedelta(days=i, hours=i % 7))
        out = jpg
        if heic:
            out = jpg.with_suffix(".HEIC")
            subprocess.run(["sips", "-s", "format", "heic", str(jpg), "--out", str(out)],
                           check=True, capture_output=True)
            jpg.unlink()
        _stamp(out, day + timedelta(days=i, hours=i % 7))
        made.append(out)
    for i in (0, 6, 12):  # Live Photos
        mov = made[i].with_suffix(".MOV")
        _ff("-f", "lavfi", "-i", f"testsrc2=s=960x720:d=2:r=15,hue=h={i * 30}", "-c:v", "libx264",
            "-pix_fmt", "yuv420p", mov)
        _stamp(mov, day + timedelta(days=i, hours=i % 7))
    shots = main_ / "Photos/Screenshots"
    shots.mkdir()
    for i in range(10):
        p = shots / f"IMG_{4100 + i}.PNG"
        _ff("-f", "lavfi", "-i",
            f"color=0x{COLORS[i]}:s=1170x2532,drawgrid=w=1170:h={180 + i * 20}:t=14:c=white@0.7,"
            f"drawbox=x=60:y={200 + i * 90}:w=1050:h=420:c=white@0.85:t=fill", "-frames:v", 1, p)
        _stamp(p, datetime(2023, 1 + i, 5))
    clips = main_ / "Videos"
    clips.mkdir()
    for i, (secs, name) in enumerate([(14, "IMG_5001.MOV"), (9, "IMG_5002.MP4"), (12, "RPReplay_Final1690000000.MP4")]):
        _ff("-f", "lavfi", "-i", f"testsrc2=s=1280x720:d={secs}:r=30,hue=h={i * 100}", "-c:v", "libx264",
            "-pix_fmt", "yuv420p", "-b:v", "6M",
            *([] if "RPR" in name else ["-metadata", f"location={PLACES[i][0]:+.4f}{PLACES[i][1]:+.4f}/"]), clips / name)
        _stamp(clips / name, datetime(2023, 3, 10 + i))
    backup = old / "iPhone Backup 2022/DCIM"  # mostly copies, plus photos found only here
    backup.mkdir(parents=True)
    for p in made[:22]:
        shutil.copy2(p, backup)
        if p.with_suffix(".MOV").exists():
            shutil.copy2(p.with_suffix(".MOV"), backup)
    for i in range(5):
        p = backup / f"IMG_{3900 + i}.JPG"
        _ff("-f", "lavfi", "-i", f"gradients=s=1600x1200:type=spiral:c0=0x{COLORS[i]}:c1=0x{COLORS[i + 4]}:seed={i + 90}:d=1",
            "-frames:v", 1, "-q:v", 3, p)
        _stamp(p, datetime(2022, 9, 1 + i))
    misc = old / "phone dump"
    misc.mkdir()
    for p in made[2:5]:
        shutil.copy2(p, misc / f"copy of {p.name}")
    for p in sorted(shots.iterdir())[:4]:
        shutil.copy2(p, misc)
    alike = old / "resized copies"  # same pictures, not the same bytes
    alike.mkdir()
    jpgs = [p for p in made if p.suffix.lower() in {".jpg", ".jpeg"}]
    if jpgs:
        _ff("-i", jpgs[0], "-vf", "scale=800:600", "-q:v", "8", alike / "resized copy.JPG")
        _stamp(alike / "resized copy.JPG", datetime(2022, 8, 2))
        src = jpgs[1] if len(jpgs) > 1 else jpgs[0]
        _ff("-i", src, "-q:v", "18", alike / "saved from Messages.JPG")
        _stamp(alike / "saved from Messages.JPG", datetime(2022, 8, 3))
    jpg_shot = shots / "IMG_4200.JPG"
    _ff("-f", "lavfi", "-i",
        "color=0xe76f51:s=1170x2532,drawbox=x=80:y=180:w=1010:h=160:c=white:t=fill,"
        "drawbox=x=80:y=420:w=1010:h=700:c=0x264653:t=fill,"
        "drawbox=x=80:y=1200:w=480:h=480:c=0xf4a261:t=fill", "-frames:v", 1, "-q:v", "4", jpg_shot)
    _stamp(jpg_shot, datetime(2023, 11, 5))
    # Distinct subjects and readable text, so Vision, places and CLIP search can be tried.
    demo = main_ / "Photos/Search"
    demo.mkdir(parents=True)
    media_dir = Path(__file__).parent / "sample_media"
    tagged = [
        ("boarding_pass.jpg", "BOARDING_PASS.JPG", "iPhone 13 Pro", datetime(2024, 5, 24, 8, 15), 32.7157, -117.1647),
        ("beach_sunset_child.jpg", "BEACH_SUNSET.JPG", "iPhone 13 Pro", datetime(2023, 8, 12, 19, 40), 32.7157, -117.1611),
        ("golden_dog.jpg", "GOLDEN_DOG.JPG", "iPhone 11", datetime(2022, 7, 4, 11, 0), 45.5231, -122.6765),
        ("red_apple.jpg", "RED_APPLE.JPG", "iPhone 11", datetime(2022, 9, 18, 16, 20), 48.8606, 2.3376),
    ]
    for src_name, dest_name, camera, when, lat, lon in tagged:
        src, dest = media_dir / src_name, demo / dest_name
        shutil.copy2(src, dest)
        b = dest.read_bytes()
        dest.write_bytes(b[:2] + _exif(camera, when, lat, lon) + b[2:])
        _stamp(dest, when)
    # Home photos, a San Diego trip, a short evening event, and On this day dates.
    def shot(path, when, camera, lat, lon, color, label):
        path.parent.mkdir(parents=True, exist_ok=True)
        _ff("-f", "lavfi", "-i",
            f"color=0x{color}:s=1200x900,drawbox=x=80:y=80:w=400:h=240:c=white@0.7:t=fill",
            "-frames:v", 1, "-q:v", 4, path)
        b = path.read_bytes()
        path.write_bytes(b[:2] + _exif(camera, when, lat, lon) + b[2:])
        _stamp(path, when)
        return path
    home_dir = main_ / "Photos/Home"
    portland = (45.5231, -122.6765)
    for i in range(12):
        shot(home_dir / f"HOME_{i:02d}.JPG", datetime(2021, 3, 2 + i, 10 + i % 5),
             "iPhone 11", portland[0] + i * 0.002, portland[1] - i * 0.002, COLORS[i % 10], "home")
    trip = main_ / "Photos/San Diego 2022"
    sd = (32.7157, -117.1611)
    trip_files = []
    for d in range(3):
        for h in range(4):
            p = shot(trip / f"SD_{d}_{h}.JPG", datetime(2022, 11, 10 + d, 9 + h * 2),
                     "iPhone 13 Pro", sd[0] + h * 0.003, sd[1] + d * 0.002, COLORS[(d + h) % 10], "sd")
            trip_files.append(p)
    shutil.copy2(trip_files[0], backup / "SD_from_backup.JPG")
    party = main_ / "Photos/Party"
    for i in range(8):
        shot(party / f"PARTY_{i}.JPG", datetime(2022, 10, 8, 18, 5 + i * 8),
             "iPhone 13 Pro", portland[0], portland[1], COLORS[(i + 3) % 10], "party")
    memory = main_ / "Photos/On this day"
    for year in (2022, 2023, 2024, 2025):
        shot(memory / f"NYE_{year}.JPG", datetime(year, 12, 31, 21, 0),
             "iPhone 11", portland[0], portland[1], COLORS[year % 10], "nye")
    shot(memory / "LEAP_2024.JPG", datetime(2024, 2, 29, 12, 0),
         "iPhone 11", portland[0], portland[1], "264653", "leap")
    db = DB(home)
    for i, d in enumerate((main_, old)):
        db.run("INSERT INTO sources(name,volume,rel,position) VALUES(?,?,?,?)",
               (d.name, "internal", str(d.resolve()).lstrip("/"), i + 1))
    db.con.close()
    (root / "ready").touch()
