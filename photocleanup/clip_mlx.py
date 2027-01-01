"""CLIP ViT-B/32 on Apple MLX. Weight names match mlx-community/clip-vit-base-patch32."""
# Architecture follows OpenAI CLIP and Apple's MLX example (MIT / Apache-2.0).
import json
import math
from pathlib import Path

import mlx.core as mx
import mlx.nn as nn
import numpy as np
from PIL import Image

from .clip_tokenizer import CLIPTokenizer

MEAN = np.array([0.48145466, 0.4578275, 0.40821073], dtype=np.float32)
STD = np.array([0.26862954, 0.26130258, 0.27577711], dtype=np.float32)


def quick_gelu(x):
    return x * mx.sigmoid(1.702 * x)


class Attention(nn.Module):
    def __init__(self, dims, heads):
        super().__init__()
        self.heads = heads
        self.query_proj = nn.Linear(dims, dims, bias=True)
        self.key_proj = nn.Linear(dims, dims, bias=True)
        self.value_proj = nn.Linear(dims, dims, bias=True)
        self.out_proj = nn.Linear(dims, dims, bias=True)

    def __call__(self, x, mask=None):
        q, k, v = self.query_proj(x), self.key_proj(x), self.value_proj(x)
        b, n, d = q.shape
        h = self.heads
        q = q.reshape(b, n, h, d // h).transpose(0, 2, 1, 3)
        k = k.reshape(b, n, h, d // h).transpose(0, 2, 3, 1)
        v = v.reshape(b, n, h, d // h).transpose(0, 2, 1, 3)
        scores = (q * math.sqrt(1 / q.shape[-1])) @ k
        if mask is not None:
            scores = scores + mask.astype(scores.dtype)
        w = mx.softmax(scores, axis=-1)
        out = (w @ v).transpose(0, 2, 1, 3).reshape(b, n, d)
        return self.out_proj(out)


class Layer(nn.Module):
    def __init__(self, dims, heads, hidden):
        super().__init__()
        self.ln1 = nn.LayerNorm(dims, eps=1e-5)
        self.attention = Attention(dims, heads)
        self.ln2 = nn.LayerNorm(dims, eps=1e-5)
        self.linear1 = nn.Linear(dims, hidden)
        self.linear2 = nn.Linear(hidden, dims)

    def __call__(self, x, mask=None):
        x = x + self.attention(self.ln1(x), mask)
        y = self.ln2(x)
        y = self.linear2(quick_gelu(self.linear1(y)))
        return x + y


class TextModel(nn.Module):
    def __init__(self):
        super().__init__()
        self.token_embedding = nn.Embedding(49408, 512)
        self.position_embedding = mx.zeros((77, 512))
        self.layers = [Layer(512, 8, 2048) for _ in range(12)]
        self.final_layer_norm = nn.LayerNorm(512, eps=1e-5)

    def __call__(self, tokens):
        x = self.token_embedding(tokens) + self.position_embedding
        n = tokens.shape[1]
        mask = nn.MultiHeadAttention.create_additive_causal_mask(n, x.dtype)
        for layer in self.layers:
            x = layer(x, mask)
        x = self.final_layer_norm(x)
        eot = mx.argmax(tokens, axis=-1)
        return x[mx.arange(tokens.shape[0]), eot]


class VisionModel(nn.Module):
    def __init__(self):
        super().__init__()
        self.class_embedding = mx.zeros((768,))
        self.patch_embedding = nn.Conv2d(3, 768, 32, stride=32, bias=False)
        self.position_embedding = mx.zeros((50, 768))
        self.pre_layernorm = nn.LayerNorm(768, eps=1e-5)
        self.layers = [Layer(768, 12, 3072) for _ in range(12)]
        self.post_layernorm = nn.LayerNorm(768, eps=1e-5)

    def __call__(self, pixels):
        x = self.patch_embedding(pixels)
        b = x.shape[0]
        x = mx.flatten(x, 1, 2)
        cls = mx.broadcast_to(self.class_embedding, (b, 1, 768))
        x = mx.concatenate([cls, x], axis=1) + self.position_embedding
        x = self.pre_layernorm(x)
        for layer in self.layers:
            x = layer(x)
        return self.post_layernorm(x[:, 0, :])


class Model(nn.Module):
    def __init__(self):
        super().__init__()
        self.text_model = TextModel()
        self.vision_model = VisionModel()
        self.text_projection = nn.Linear(512, 512, bias=False)
        self.visual_projection = nn.Linear(768, 512, bias=False)
        self.logit_scale = mx.array(0.0)

    def get_text_features(self, tokens):
        return self.text_projection(self.text_model(tokens))

    def get_image_features(self, pixels):
        return self.visual_projection(self.vision_model(pixels))


class Processor:
    def __call__(self, images):
        arrays = [_preprocess(im) for im in images]
        return mx.array(np.stack(arrays))


def _preprocess(image):
    if not isinstance(image, Image.Image):
        image = Image.open(image)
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
    return (arr - MEAN) / STD


def load(model_dir):
    path = Path(model_dir)
    model = Model()
    weights = dict(np.load(path / "weights.npz"))
    items = []
    for k, v in weights.items():
        items.append((k, mx.array(v)))
    model.load_weights(items)
    mx.eval(model.parameters())
    tokenizer = CLIPTokenizer.from_pretrained(path)
    return model, _Tok(tokenizer), Processor()


class _Tok:
    def __init__(self, tok):
        self.tok = tok

    def __call__(self, texts):
        return mx.array(self.tok(texts))

    def encode(self, text):
        return self.tok.encode(text)
