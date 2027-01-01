"""CLIP byte-pair tokenizer. Stdlib only so tests can run without MLX."""
import json
import re
from pathlib import Path

PAT = re.compile(
    r"""<\|startoftext\|>|<\|endoftext\|>|'s|'t|'re|'ve|'m|'ll|'d|[^\W\d_]+|\d|[^\s\w]+|_+""",
    re.IGNORECASE,
)


class CLIPTokenizer:
    def __init__(self, bpe_ranks, vocab):
        self.bpe_ranks = bpe_ranks
        self.vocab = vocab
        self.cache = {self.bos: self.bos, self.eos: self.eos}

    @property
    def bos(self):
        return "<|startoftext|>"

    @property
    def eos(self):
        return "<|endoftext|>"

    def bpe(self, text):
        if text in self.cache:
            return self.cache[text]
        if not text:
            return []
        unigrams = list(text[:-1]) + [text[-1] + "</w>"]
        unique = set(zip(unigrams, unigrams[1:]))
        while unique:
            bigram = min(unique, key=lambda pair: self.bpe_ranks.get(pair, float("inf")))
            if bigram not in self.bpe_ranks:
                break
            merged, skip = [], False
            for a, b in zip(unigrams, unigrams[1:]):
                if skip:
                    skip = False
                    continue
                if (a, b) == bigram:
                    merged.append(a + b)
                    skip = True
                else:
                    merged.append(a)
            if not skip:
                merged.append(unigrams[-1])
            unigrams = merged
            unique = set(zip(unigrams, unigrams[1:]))
        self.cache[text] = unigrams
        return unigrams

    def encode(self, text, length=77):
        clean = re.sub(r"\s+", " ", text.lower()).strip()
        pieces = [tok for t in PAT.findall(clean) for tok in self.bpe(t)]
        ids = [self.vocab[self.bos]]
        ids += [self.vocab[p] for p in pieces if p in self.vocab]
        ids.append(self.vocab[self.eos])
        ids = ids[:length]
        ids += [0] * (length - len(ids))
        return ids

    def __call__(self, texts, length=77):
        if isinstance(texts, str):
            texts = [texts]
        return [self.encode(t, length) for t in texts]

    @staticmethod
    def from_pretrained(path):
        path = Path(path)
        vocab = json.loads((path / "vocab.json").read_text(encoding="utf-8"))
        merges = (path / "merges.txt").read_text(encoding="utf-8").strip().split("\n")[1:49152 - 256 - 2 + 1]
        ranks = {tuple(m.split()): i for i, m in enumerate(merges)}
        return CLIPTokenizer(ranks, vocab)
