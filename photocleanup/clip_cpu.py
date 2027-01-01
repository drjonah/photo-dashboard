"""CPU CLIP fallback using numpy. Same weights as the MLX model, slower but local."""
import math
from pathlib import Path

import numpy as np
from PIL import Image

from .clip_tokenizer import CLIPTokenizer

MEAN = np.array([0.48145466, 0.4578275, 0.40821073], dtype=np.float32)
STD = np.array([0.26862954, 0.26130258, 0.27577711], dtype=np.float32)


def _ln(x, w, b, eps=1e-5):
    mu = x.mean(axis=-1, keepdims=True)
    var = x.var(axis=-1, keepdims=True)
    return (x - mu) / np.sqrt(var + eps) * w + b


def _gelu(x):
    z = np.clip(-1.702 * x, -60, 60)
    return x * (1 / (1 + np.exp(z)))


def _softmax(x):
    x = x - x.max(axis=-1, keepdims=True)
    e = np.exp(x)
    return e / e.sum(axis=-1, keepdims=True)


def _attn(x, w, prefix, heads, mask=None):
    b, n, d = x.shape
    q = x @ w[f"{prefix}.query_proj.weight"].T + w[f"{prefix}.query_proj.bias"]
    k = x @ w[f"{prefix}.key_proj.weight"].T + w[f"{prefix}.key_proj.bias"]
    v = x @ w[f"{prefix}.value_proj.weight"].T + w[f"{prefix}.value_proj.bias"]
    hd = d // heads
    q = q.reshape(b, n, heads, hd).transpose(0, 2, 1, 3)
    k = k.reshape(b, n, heads, hd).transpose(0, 2, 1, 3)
    v = v.reshape(b, n, heads, hd).transpose(0, 2, 1, 3)
    scores = (q @ k.transpose(0, 1, 3, 2)) / math.sqrt(hd)
    if mask is not None:
        scores = scores + mask
    out = (_softmax(scores) @ v).transpose(0, 2, 1, 3).reshape(b, n, d)
    return out @ w[f"{prefix}.out_proj.weight"].T + w[f"{prefix}.out_proj.bias"]


def _layer(x, w, prefix, heads, mask=None):
    y = _ln(x, w[f"{prefix}.ln1.weight"], w[f"{prefix}.ln1.bias"])
    x = x + _attn(y, w, f"{prefix}.attention", heads, mask)
    y = _ln(x, w[f"{prefix}.ln2.weight"], w[f"{prefix}.ln2.bias"])
    y = _gelu(y @ w[f"{prefix}.linear1.weight"].T + w[f"{prefix}.linear1.bias"])
    y = y @ w[f"{prefix}.linear2.weight"].T + w[f"{prefix}.linear2.bias"]
    return x + y


def _causal(n):
    m = np.triu(np.full((n, n), -1e9, dtype=np.float32), 1)
    return m[None, None, :, :]


class Processor:
    def __call__(self, paths):
        arrays = []
        for p in paths:
            image = p if isinstance(p, Image.Image) else Image.open(p)
            image = image.convert("RGB")
            w, h = image.size
            short = min(w, h)
            if short != 224:
                scale = 224 / short
                image = image.resize((max(224, int(w * scale)), max(224, int(h * scale))), Image.BICUBIC)
                w, h = image.size
            left, top = (w - 224) // 2, (h - 224) // 2
            image = image.crop((left, top, left + 224, top + 224))
            arr = np.asarray(image).astype(np.float32) / 255.0
            arrays.append((arr - MEAN) / STD)
        return np.stack(arrays)


class Model:
    def __init__(self, weights):
        self.w = {k: np.array(v, dtype=np.float32) for k, v in weights.items()}

    def embed_text(self, token_ids):
        ids = np.array(token_ids, dtype=np.int32)
        x = self.w["text_model.token_embedding.weight"][ids] + self.w["text_model.position_embedding"]
        mask = _causal(ids.shape[1])
        for i in range(12):
            x = _layer(x, self.w, f"text_model.layers.{i}", 8, mask)
        x = _ln(x, self.w["text_model.final_layer_norm.weight"], self.w["text_model.final_layer_norm.bias"])
        eot = ids.argmax(axis=-1)
        pooled = x[np.arange(ids.shape[0]), eot]
        feat = pooled @ self.w["text_projection.weight"].T
        feat = feat / np.linalg.norm(feat, axis=-1, keepdims=True)
        return feat[0].astype(np.float32).tolist()

    def embed_image(self, pixels):
        # pixels: NHWC
        w = self.w["vision_model.patch_embedding.weight"]  # out, kh, kw, in
        n, h, ww, c = pixels.shape
        patches = pixels.reshape(n, 7, 32, 7, 32, 3).transpose(0, 1, 3, 2, 4, 5).reshape(n, 49, 32 * 32 * 3)
        kernel = w.transpose(1, 2, 3, 0).reshape(32 * 32 * 3, 768)
        x = patches @ kernel
        cls = np.broadcast_to(self.w["vision_model.class_embedding"], (n, 1, 768))
        x = np.concatenate([cls, x], axis=1) + self.w["vision_model.position_embedding"]
        x = _ln(x, self.w["vision_model.pre_layernorm.weight"], self.w["vision_model.pre_layernorm.bias"])
        for i in range(12):
            x = _layer(x, self.w, f"vision_model.layers.{i}", 12)
        pooled = _ln(x[:, 0, :], self.w["vision_model.post_layernorm.weight"],
                     self.w["vision_model.post_layernorm.bias"])
        feat = pooled @ self.w["visual_projection.weight"].T
        feat = feat / np.linalg.norm(feat, axis=-1, keepdims=True)
        return feat[0].astype(np.float32).tolist()


def load(model_dir):
    path = Path(model_dir)
    weights = dict(np.load(path / "weights.npz"))
    return Model(weights), CLIPTokenizer.from_pretrained(path), Processor()
