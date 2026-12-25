"""Made-up photos on two pretend drives, for trying the app without any risk."""
import os
import shutil
import subprocess
from datetime import datetime, timedelta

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
        src = SCENES[i % len(SCENES)].format(a=a, b=b, i=i + 1, x=100 + i * 30, z=round(3 / (i + 1), 3))
        heic = i % 3 == 0
        jpg = photos / f"IMG_{3300 + i}.JPG"
        _ff("-f", "lavfi", "-i", src, "-frames:v", 1, "-q:v", 2 + i % 6, jpg)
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
            "-pix_fmt", "yuv420p", "-b:v", "6M", clips / name)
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
    db = DB(home)
    for i, d in enumerate((main_, old)):
        db.run("INSERT INTO sources(name,volume,rel,position) VALUES(?,?,?,?)",
               (d.name, "internal", str(d.resolve()).lstrip("/"), i + 1))
    db.con.close()
    (root / "ready").touch()
