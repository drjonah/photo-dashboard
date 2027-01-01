"""Finding drives. A drive is remembered by its volume ID, not its name or mount path,
so renaming it or plugging in another drive with the same name can't confuse the app."""
import os
import plistlib
import subprocess
import threading
import time

INTERNAL = "internal"
TRASH = "To Delete (Photo Cleanup)"

_lock = threading.Lock()
_info = {}
_mounts = (0.0, {})


class DriveError(Exception):
    pass


def _volume_id(mount):
    st, vfs = os.stat(mount), os.statvfs(mount)
    key = (mount, st.st_dev, st.st_ino, vfs.f_blocks, getattr(st, "st_birthtime", 0))
    if key not in _info:
        try:
            r = subprocess.run(["diskutil", "info", "-plist", mount], capture_output=True, timeout=20)
            d = plistlib.loads(r.stdout)
        except Exception:
            d = {}
        uid = d.get("VolumeUUID") or f"name:{os.path.basename(mount)}:{vfs.f_blocks * vfs.f_frsize}"
        _info[key] = uid
    return _info[key]


def mounts(fresh=False):
    """{volume id: mount path} for every plugged-in external volume."""
    global _mounts
    with _lock:
        if not fresh and time.monotonic() - _mounts[0] < 2:
            return _mounts[1]
        found = {}
        try:
            names = sorted(os.listdir("/Volumes"))
        except OSError:
            names = []
        for name in names:
            p = os.path.join("/Volumes", name)
            try:
                if not os.path.islink(p) and os.path.ismount(p):
                    found.setdefault(_volume_id(p), p)
            except OSError:
                continue
        _mounts = (time.monotonic(), found)
        return found


def locate(path):
    """Split a folder path into (volume id, path inside that volume)."""
    path = os.path.realpath(os.path.expanduser(path))
    if path.startswith("/System/Volumes/Data/"):
        path = path[len("/System/Volumes/Data"):]
    if not os.path.isdir(path):
        raise DriveError("That folder doesn't exist.")
    top = path
    while not os.path.ismount(top):
        top = os.path.dirname(top)
    if top.startswith("/Volumes/"):
        rel = os.path.relpath(path, top)
        return _volume_id(top), "" if rel == "." else rel
    if path == "/":
        raise DriveError("Choose a folder, not the whole Mac.")
    return INTERNAL, path.lstrip("/")


def present(path):
    """True if this folder is still on a plugged-in drive.

    After a volume is ejected, macOS can leave an empty folder at the old mount
    point. That leftover is not the drive.
    """
    if not path or not os.path.isdir(path):
        return False
    if not path.startswith("/Volumes/"):
        return True
    top = path
    while os.path.dirname(top) not in ("/Volumes", top):
        top = os.path.dirname(top)
    return os.path.ismount(top)


def root(source, fresh=False):
    """Where a source is right now, or None if it isn't plugged in."""
    base = "/" if source["volume"] == INTERNAL else mounts(fresh).get(source["volume"])
    if not base:
        return None
    p = os.path.join(base, source["rel"]) if source["rel"] else base
    return p if present(p) else None


def writable(path):
    return not (os.statvfs(path).f_flag & os.ST_RDONLY) and os.access(path, os.W_OK)


def usage(path):
    v = os.statvfs(path)
    total = v.f_blocks * v.f_frsize
    return total, total - v.f_bavail * v.f_frsize


def inside(rel, folder):
    """True if rel is folder or sits under it. '' is the whole drive."""
    return not folder or rel == folder or rel.startswith(folder + "/")


def overlaps(a, b):
    if a["volume"] != b["volume"]:
        return False
    x, y = a["rel"].casefold(), b["rel"].casefold()
    return inside(x, y) or inside(y, x)
