"""Apple Vision, on this Mac only. A small Swift helper is compiled with swiftc on first run."""
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

SRC = Path(__file__).parent / "native" / "vision.swift"
MIN_LABEL = 0.1


class VisionError(Exception):
    pass


def helper_path(home):
    return Path(home) / "vision-helper"


def _stamp(home):
    return Path(home) / "vision-helper.sha"


def source_hash():
    return hashlib.sha256(SRC.read_bytes()).hexdigest()


def available():
    return bool(shutil.which("swiftc") or shutil.which("xcrun"))


def ensure_helper(home):
    """Compile the helper if needed. Returns the binary path."""
    home = Path(home)
    home.mkdir(parents=True, exist_ok=True)
    binary, stamp, digest = helper_path(home), _stamp(home), source_hash()
    if binary.exists() and stamp.exists() and stamp.read_text().strip() == digest:
        return binary
    swiftc = shutil.which("swiftc")
    cmd = [swiftc, "-O", "-o", str(binary), str(SRC)] if swiftc else None
    if not cmd:
        xcrun = shutil.which("xcrun")
        if not xcrun:
            raise VisionError("Apple Vision needs the Swift compiler. Install Xcode Command Line Tools.")
        cmd = [xcrun, "swiftc", "-O", "-o", str(binary), str(SRC)]
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=180)
    if r.returncode or not binary.exists():
        raise VisionError((r.stderr or r.stdout or "swiftc failed").strip()[:400])
    binary.chmod(0o755)
    stamp.write_text(digest)
    return binary


def analyze(home, path, timeout=60):
    """Classify and OCR one image. Returns {labels: [{name, confidence}], ocr: str}."""
    binary = ensure_helper(home)
    r = subprocess.run([str(binary), str(path)], capture_output=True, text=True, timeout=timeout)
    if r.returncode:
        raise VisionError((r.stderr or "Vision helper failed").strip()[:400])
    line = next((ln for ln in r.stdout.splitlines() if ln.startswith("{")), "")
    if not line:
        raise VisionError("Vision helper returned nothing.")
    data = json.loads(line)
    if data.get("error"):
        raise VisionError(data["error"])
    labels = [{"name": x["name"], "confidence": float(x["confidence"])}
              for x in data.get("labels") or [] if float(x.get("confidence") or 0) >= MIN_LABEL]
    return {"labels": labels, "ocr": (data.get("ocr") or "").strip()}


def analyze_many(home, paths, timeout=300):
    """Run the helper once for a batch. paths is a list of filesystem paths."""
    if not paths:
        return []
    binary = ensure_helper(home)
    r = subprocess.run([str(binary), *map(str, paths)], capture_output=True, text=True, timeout=timeout)
    if r.returncode:
        raise VisionError((r.stderr or "Vision helper failed").strip()[:400])
    out = []
    for line in r.stdout.splitlines():
        if not line.startswith("{"):
            continue
        data = json.loads(line)
        labels = [{"name": x["name"], "confidence": float(x["confidence"])}
                  for x in data.get("labels") or [] if float(x.get("confidence") or 0) >= MIN_LABEL]
        out.append({"path": data.get("path"), "labels": labels, "ocr": (data.get("ocr") or "").strip(),
                    "error": data.get("error")})
    return out


def keyframe(video_path, dest):
    """Write a JPEG keyframe next to dest. The original video is never modified."""
    dest = Path(dest)
    dest.parent.mkdir(parents=True, exist_ok=True)
    for t in ("0.5", "0"):
        try:
            subprocess.run(["ffmpeg", "-v", "error", "-y", "-ss", t, "-i", str(video_path),
                            "-frames:v", "1", "-q:v", "3", str(dest)],
                           capture_output=True, timeout=60)
        except (OSError, subprocess.TimeoutExpired):
            continue
        if dest.exists() and dest.stat().st_size:
            return dest
    return None


def prepare_image(path, kind, work):
    """Path Vision can read. Videos become a temporary keyframe; photos are used as-is."""
    if kind != "video":
        return path, False
    fd, tmp = tempfile.mkstemp(suffix=".jpg", dir=work)
    os.close(fd)
    if keyframe(path, tmp):
        return tmp, True
    Path(tmp).unlink(missing_ok=True)
    return None, False
