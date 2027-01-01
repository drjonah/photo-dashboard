"""Optional local CLIP search. Off until the user turns it on.

The base app never imports MLX, numpy or Pillow. Those packages and the model
weights are fetched only after the user confirms the download size.
"""
import json
import math
import os
import shutil
import struct
import subprocess
import sys
import threading
import urllib.request
from pathlib import Path

MODEL_ID = "clip-vit-base-patch32"
HF = "https://huggingface.co/mlx-community/clip-vit-base-patch32/resolve/main"
FILES = ("config.json", "merges.txt", "vocab.json", "preprocessor_config.json", "weights.npz")
# Shown before any download. Measured on this Mac: model files ~607 MB, packages ~312 MB.
WEIGHTS_BYTES = 607_000_000
PACKAGES_BYTES = 312_000_000
EMBED_DIM = 512

_lock = threading.Lock()
_engine = None


class ClipError(Exception):
    pass


def model_dir(home):
    return Path(home) / "clip" / MODEL_ID


def packages_dir(home):
    return Path(home) / "clip" / "packages"


def download_bytes():
    return WEIGHTS_BYTES + PACKAGES_BYTES


def size_label():
    n = download_bytes()
    return f"{n / 1e6:.0f} MB"


def mlx_available():
    try:
        import mlx.core  # noqa: F401
        return True
    except Exception:
        return _packages_have(None, "mlx")


def _packages_have(home, name):
    if home:
        p = packages_dir(home)
        if p.exists() and str(p) not in sys.path:
            sys.path.insert(0, str(p))
    try:
        __import__(name)
        return True
    except Exception:
        return False


def ready(home):
    d = model_dir(home)
    return all((d / f).exists() and (d / f).stat().st_size for f in FILES)


def status(home, enabled=False):
    return {
        "enabled": bool(enabled),
        "ready": ready(home),
        "download_bytes": download_bytes(),
        "download_label": size_label(),
        "backend": backend_name(home) if ready(home) else None,
        "model": MODEL_ID,
    }


def backend_name(home):
    _ensure_path(home)
    try:
        import mlx.core  # noqa: F401
        return "mlx"
    except Exception:
        return "cpu"


def _ensure_path(home):
    p = packages_dir(home)
    if p.exists() and str(p) not in sys.path:
        sys.path.insert(0, str(p))


def _pip_install(home):
    dest = packages_dir(home)
    dest.mkdir(parents=True, exist_ok=True)
    pkgs = ["numpy", "pillow"]
    # MLX is the preferred backend on Apple silicon. CPU fallback uses numpy only.
    try:
        import platform
        if platform.machine() == "arm64":
            pkgs = ["mlx", "numpy", "pillow"]
    except Exception:
        pass
    cmd = [sys.executable, "-m", "pip", "install", "--upgrade", "--target", str(dest), *pkgs]
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=600)
    if r.returncode:
        # Retry without MLX so a CPU-only Mac can still enable search.
        cmd = [sys.executable, "-m", "pip", "install", "--upgrade", "--target", str(dest),
               "numpy", "pillow"]
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=600)
        if r.returncode:
            raise ClipError((r.stderr or r.stdout or "Could not install CLIP packages.")[-400:])
    _ensure_path(home)


def _download_file(url, dest):
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_suffix(dest.suffix + ".part")
    urllib.request.urlretrieve(url, tmp)
    tmp.replace(dest)


def install(home, progress=None):
    """Download packages and model weights. Call only after the user confirms."""
    home = Path(home)
    if progress:
        progress("Installing local CLIP packages")
    _pip_install(home)
    d = model_dir(home)
    d.mkdir(parents=True, exist_ok=True)
    for i, name in enumerate(FILES, 1):
        if progress:
            progress(f"Downloading CLIP model {i} of {len(FILES)}")
        dest = d / name
        if dest.exists() and dest.stat().st_size:
            continue
        _download_file(f"{HF}/{name}", dest)
    if not ready(home):
        raise ClipError("The CLIP model download did not finish.")
    return status(home, True)


def _engine_for(home):
    global _engine
    with _lock:
        if _engine and _engine.home == Path(home) and _engine.ready:
            return _engine
        _engine = Engine(home)
        return _engine


def embed_image(home, path):
    return _engine_for(home).embed_image(path)


def embed_text(home, text):
    return _engine_for(home).embed_text(text)


def pack(vec):
    return struct.pack(f"{len(vec)}f", *vec)


def unpack(blob):
    n = len(blob) // 4
    return list(struct.unpack(f"{n}f", blob))


def cosine(a, b):
    if not a or not b or len(a) != len(b):
        return 0.0
    dot = sum(x * y for x, y in zip(a, b))
    na = math.sqrt(sum(x * x for x in a))
    nb = math.sqrt(sum(y * y for y in b))
    if not na or not nb:
        return 0.0
    return dot / (na * nb)


class Engine:
    def __init__(self, home):
        self.home = Path(home)
        self.ready = False
        _ensure_path(self.home)
        if not ready(self.home):
            raise ClipError("CLIP is not installed.")
        self.backend = backend_name(self.home)
        if self.backend == "mlx":
            self._init_mlx()
        else:
            self._init_cpu()
        self.ready = True

    def _init_mlx(self):
        import mlx.core as mx
        from .clip_mlx import load
        self.mx = mx
        self.model, self.tokenizer, self.processor = load(str(model_dir(self.home)))

    def _init_cpu(self):
        from .clip_cpu import load
        self.model, self.tokenizer, self.processor = load(str(model_dir(self.home)))

    def embed_image(self, path):
        pixels = self.processor([path] if self.backend == "cpu" else [_open_image(path)])
        if self.backend == "mlx":
            feats = self.model.get_image_features(pixels)
            feats = feats / self.mx.linalg.norm(feats, axis=-1, keepdims=True)
            self.mx.eval(feats)
            return [float(x) for x in feats[0].tolist()]
        return self.model.embed_image(pixels)

    def embed_text(self, text):
        tokens = self.tokenizer([text])
        if self.backend == "mlx":
            feats = self.model.get_text_features(tokens)
            feats = feats / self.mx.linalg.norm(feats, axis=-1, keepdims=True)
            self.mx.eval(feats)
            return [float(x) for x in feats[0].tolist()]
        return self.model.embed_text(tokens)


def _open_image(path):
    from PIL import Image
    return Image.open(path).convert("RGB")
