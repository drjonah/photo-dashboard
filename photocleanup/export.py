"""Copy a photo out, reveal it, or share it. Never moves or overwrites."""
import os
import shutil
import subprocess
from pathlib import Path

from . import browse


def desktop():
    return Path.home() / "Desktop"


def unique_path(folder, name):
    """A path in folder that does not exist yet. Adds ' (2)', ' (3)', …"""
    folder = Path(folder)
    dest = folder / name
    if not dest.exists():
        return dest
    stem, ext = os.path.splitext(name)
    n = 2
    while True:
        dest = folder / f"{stem} ({n}){ext}"
        if not dest.exists():
            return dest
        n += 1


def copy_file(src, dest):
    """Copy bytes to dest. Fails if dest already exists."""
    dest = Path(dest)
    dest.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(dest, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o644)
    try:
        with os.fdopen(fd, "wb") as out, open(src, "rb") as inf:
            shutil.copyfileobj(inf, out)
        shutil.copystat(src, dest)
    except Exception:
        Path(dest).unlink(missing_ok=True)
        raise
    return dest


def copy_unique(src, folder, name):
    """Copy src into folder under name, adding a suffix rather than overwriting."""
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    for _ in range(1000):
        dest = unique_path(folder, name)
        try:
            return copy_file(src, dest)
        except FileExistsError:
            continue
    raise OSError("Could not find a free name to copy to.")


def copy_out(db, fid, dest_dir=None):
    """Copy the original (and Live Photo / edit companions) to dest_dir. Never overwrites."""
    dest_dir = Path(dest_dir or desktop())
    r, src, path = browse.original_path(db, fid)
    written = [copy_unique(path, dest_dir, r["name"])]
    drive_root = path[:len(path) - len(r["rel"])].rstrip("/") or "/"
    for kid in db.all("SELECT * FROM files WHERE parent=? AND state='ok'", (r["id"],)):
        kid_path = os.path.join(drive_root, kid["rel"])
        if os.path.isfile(kid_path):
            written.append(copy_unique(kid_path, dest_dir, kid["name"]))
    return {"copied": [str(p) for p in written], "name": written[0].name}


def reveal(db, fid):
    r, src, path = browse.original_path(db, fid)
    subprocess.run(["open", "-R", path], check=False)
    return {"ok": True, "path": path}
