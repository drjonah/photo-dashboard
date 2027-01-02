//! A model that puts pictures and words in one space, so a description lands near the pictures
//! it fits. CLIP ViT-B/32, trained on DataComp by LAION and shared under the MIT licence.
//!
//! Only the arithmetic this one model needs is here. It runs on the processor, using Apple's
//! Accelerate on a Mac, so the app doesn't have to carry a machine learning framework.

use half::f16;
use half::slice::HalfFloatSliceExt;
use regex::Regex;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::OnceLock;

use crate::decode::RgbImage;
use crate::error::{Error, Result};

/// How many numbers describe a picture or a phrase.
pub const DIM: usize = 512;
/// Pictures are looked at in this size.
const SIDE: usize = 224;
const PATCH: usize = 32;
const LAYERS: usize = 12;
const LONGEST: usize = 77;
const MEAN: [f32; 3] = [0.48145466, 0.4578275, 0.40821073];
const STD: [f32; 3] = [0.26862954, 0.261_302_6, 0.275_777_1];

pub type Vector = [f32; DIM];

// ---- weights ----

/// Numbers read from a safetensors file as they are needed.
pub struct Weights {
    file: File,
    start: u64,
    at: serde_json::Map<String, serde_json::Value>,
}

impl Weights {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let mut n = [0; 8];
        file.read_exact(&mut n)?;
        let n = u64::from_le_bytes(n);
        if n > 10_000_000 {
            return Err(Error::msg("The search model is damaged."));
        }
        let mut head = vec![0; n as usize];
        file.read_exact(&mut head)?;
        let at = serde_json::from_slice(&head)?;
        Ok(Self { file, start: 8 + n, at })
    }

    /// `part` picks rows of a table, so one line of a large one can be read alone.
    fn read(&mut self, name: &str, part: Option<(usize, usize)>) -> Result<Vec<f32>> {
        let bad = || Error::msg(format!("The search model is damaged: {name}"));
        let info = self.at.get(name).ok_or_else(bad)?;
        let wide = match info["dtype"].as_str() {
            Some("F16") => 2,
            Some("F32") => 4,
            _ => return Err(bad()),
        };
        let (mut from, mut to) = info["data_offsets"][0].as_u64().zip(info["data_offsets"][1].as_u64()).ok_or_else(bad)?;
        if let Some((row, cols)) = part {
            from += (row * cols * wide) as u64;
            to = to.min(from + (cols * wide) as u64);
        }
        let mut bytes = vec![0; to.checked_sub(from).ok_or_else(bad)? as usize];
        self.file.seek(SeekFrom::Start(self.start + from))?;
        self.file.read_exact(&mut bytes)?;
        Ok(if wide == 4 {
            bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
        } else {
            let half: Vec<f16> = bytes.chunks_exact(2).map(|b| f16::from_le_bytes([b[0], b[1]])).collect();
            let mut out = vec![0.0; half.len()];
            half.convert_to_f32_slice(&mut out);
            out
        })
    }

    fn all(&mut self, name: &str) -> Result<Vec<f32>> {
        self.read(name, None)
    }
}

/// Write the same weights with half the digits. They take half the room, and results don't change
/// in any way that matters.
pub fn halve(from: &Path, to: &Path) -> Result<()> {
    let mut src = Weights::open(from)?;
    let names: Vec<String> = src.at.keys().filter(|k| *k != "__metadata__").cloned().collect();
    let (mut head, mut end) = (serde_json::Map::new(), 0u64);
    for name in &names {
        let shape = src.at[name]["shape"].clone();
        let n: u64 = shape.as_array().into_iter().flatten().filter_map(|d| d.as_u64()).product();
        head.insert(name.clone(), serde_json::json!({"dtype": "F16", "shape": shape, "data_offsets": [end, end + n * 2]}));
        end += n * 2;
    }
    let head = serde_json::to_vec(&head)?;
    let mut out = std::io::BufWriter::new(File::create(to)?);
    out.write_all(&(head.len() as u64).to_le_bytes())?;
    out.write_all(&head)?;
    for name in &names {
        for v in src.all(name)? {
            out.write_all(&f16::from_f32(v).to_le_bytes())?;
        }
    }
    out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    Ok(())
}

// ---- arithmetic ----

/// A table of numbers inside a longer list. `step` is the distance from one row to the next.
#[derive(Clone, Copy)]
pub(crate) struct Table<'a> {
    data: &'a [f32],
    rows: usize,
    cols: usize,
    step: usize,
    turned: bool,
}

impl<'a> Table<'a> {
    pub(crate) fn new(data: &'a [f32], rows: usize, cols: usize, step: usize) -> Self {
        assert!(cols <= step && rows > 0 && data.len() >= (rows - 1) * step + cols);
        Self { data, rows, cols, step, turned: false }
    }

    pub(crate) fn turned(self) -> Self {
        Self { turned: !self.turned, ..self }
    }

    fn shape(&self) -> (usize, usize) {
        if self.turned { (self.cols, self.rows) } else { (self.rows, self.cols) }
    }
}

/// `out = scale * a * b`, with rows of `out` `step` apart.
pub(crate) fn multiply(scale: f32, a: Table, b: Table, out: &mut [f32], step: usize) {
    let ((m, k), (k2, n)) = (a.shape(), b.shape());
    assert!(k == k2 && n <= step && out.len() >= (m - 1) * step + n);
    #[cfg(target_os = "macos")]
    {
        #[link(name = "Accelerate", kind = "framework")]
        extern "C" {
            #[allow(clippy::too_many_arguments)]
            fn cblas_sgemm(
                order: i32, turn_a: i32, turn_b: i32, m: i32, n: i32, k: i32, alpha: f32, a: *const f32, lda: i32,
                b: *const f32, ldb: i32, beta: f32, c: *mut f32, ldc: i32,
            );
        }
        let turn = |t: &Table| if t.turned { 112 } else { 111 };
        // The checks above and in `Table::new` keep every read and write inside its list.
        unsafe {
            cblas_sgemm(
                101, turn(&a), turn(&b), m as i32, n as i32, k as i32, scale, a.data.as_ptr(), a.step as i32,
                b.data.as_ptr(), b.step as i32, 0.0, out.as_mut_ptr(), step as i32,
            );
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let steps = |t: &Table| if t.turned { (1, t.step as isize) } else { (t.step as isize, 1) };
        let ((ar, ac), (br, bc)) = (steps(&a), steps(&b));
        // As above.
        unsafe {
            matrixmultiply::sgemm(m, k, n, scale, a.data.as_ptr(), ar, ac, b.data.as_ptr(), br, bc, 0.0, out.as_mut_ptr(), step as isize, 1);
        }
    }
}

struct Linear {
    weight: Vec<f32>,
    bias: Vec<f32>,
    from: usize,
    to: usize,
}

impl Linear {
    fn load(w: &mut Weights, weight: &str, bias: Option<&str>, from: usize, to: usize) -> Result<Self> {
        let out = Self {
            weight: w.all(weight)?,
            bias: bias.map(|b| w.all(b)).transpose()?.unwrap_or_default(),
            from,
            to,
        };
        if out.weight.len() != from * to || !(out.bias.is_empty() || out.bias.len() == to) {
            return Err(Error::msg(format!("The search model is damaged: {weight}")));
        }
        Ok(out)
    }

    fn run(&self, x: &[f32]) -> Vec<f32> {
        let rows = x.len() / self.from;
        let mut out = vec![0.0; rows * self.to];
        multiply(1.0, Table::new(x, rows, self.from, self.from), Table::new(&self.weight, self.to, self.from, self.from).turned(), &mut out, self.to);
        if !self.bias.is_empty() {
            for row in out.chunks_exact_mut(self.to) {
                row.iter_mut().zip(&self.bias).for_each(|(v, b)| *v += b);
            }
        }
        out
    }
}

struct Norm {
    scale: Vec<f32>,
    shift: Vec<f32>,
}

impl Norm {
    fn load(w: &mut Weights, name: &str) -> Result<Self> {
        Ok(Self { scale: w.all(&format!("{name}.weight"))?, shift: w.all(&format!("{name}.bias"))? })
    }

    fn run(&self, x: &[f32]) -> Vec<f32> {
        let n = self.scale.len();
        let mut out = x.to_vec();
        for row in out.chunks_exact_mut(n) {
            let mean = row.iter().sum::<f32>() / n as f32;
            let spread = row.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n as f32;
            let by = 1.0 / (spread + 1e-5).sqrt();
            for ((v, s), b) in row.iter_mut().zip(&self.scale).zip(&self.shift) {
                *v = (*v - mean) * by * s + b;
            }
        }
        out
    }
}

/// The smooth on-off curve between layers, read from a table because it is needed millions of
/// times for each picture.
fn gelu(x: &mut [f32]) {
    const EDGE: f32 = 6.0;
    const STEPS: f32 = 1024.0;
    static CURVE: OnceLock<Vec<f32>> = OnceLock::new();
    let curve = CURVE.get_or_init(|| {
        (0..=(2.0 * EDGE * STEPS) as usize + 1)
            .map(|i| {
                let x = i as f64 / STEPS as f64 - EDGE as f64;
                (x * 0.5 * (1.0 + libm::erf(x / std::f64::consts::SQRT_2))) as f32
            })
            .collect()
    });
    for v in x {
        if *v >= EDGE {
            continue;
        }
        let at = (v.max(-EDGE) + EDGE) * STEPS;
        let i = at as usize;
        *v = curve[i] + (curve[i + 1] - curve[i]) * (at - i as f32);
    }
}

struct Layer {
    before: Norm,
    look: Linear,
    gather: Linear,
    between: Norm,
    widen: Linear,
    narrow: Linear,
}

/// The stack of layers both halves of the model are built from.
struct Stack {
    layers: Vec<Layer>,
    width: usize,
    /// Words only look back at earlier words. Parts of a picture look at all others.
    back_only: bool,
}

/// How many numbers of each row one head works on.
const HEAD: usize = 64;

impl Stack {
    fn load(w: &mut Weights, name: &str, width: usize, back_only: bool) -> Result<Self> {
        let layers = (0..LAYERS)
            .map(|i| {
                let p = format!("{name}.resblocks.{i}");
                let mut linear = |part: &str, sep: &str, from, to| {
                    Linear::load(w, &format!("{p}.{part}{sep}weight"), Some(&format!("{p}.{part}{sep}bias")), from, to)
                };
                let (look, gather) = (linear("attn.in_proj", "_", width, 3 * width)?, linear("attn.out_proj", ".", width, width)?);
                let (widen, narrow) = (linear("mlp.c_fc", ".", width, 4 * width)?, linear("mlp.c_proj", ".", 4 * width, width)?);
                let (before, between) = (Norm::load(w, &format!("{p}.ln_1"))?, Norm::load(w, &format!("{p}.ln_2"))?);
                Ok(Layer { before, look, gather, between, widen, narrow })
            })
            .collect::<Result<_>>()?;
        Ok(Self { layers, width, back_only })
    }

    /// `x` holds sequences of `len` rows, one after another.
    fn run(&self, mut x: Vec<f32>, len: usize) -> Vec<f32> {
        for l in &self.layers {
            let seen = l.gather.run(&self.attend(&l.look.run(&l.before.run(&x)), len));
            x.iter_mut().zip(seen).for_each(|(a, b)| *a += b);
            let mut wide = l.widen.run(&l.between.run(&x));
            gelu(&mut wide);
            x.iter_mut().zip(l.narrow.run(&wide)).for_each(|(a, b)| *a += b);
        }
        x
    }

    /// Each row of `qkv` holds what it asks, what it offers and what it says, side by side.
    fn attend(&self, qkv: &[f32], len: usize) -> Vec<f32> {
        let w = self.width;
        let mut out = vec![0.0; qkv.len() / 3];
        let mut weights = vec![0.0; len * len];
        for (qkv, out) in qkv.chunks_exact(3 * w * len).zip(out.chunks_exact_mut(w * len)) {
            for h in (0..w).step_by(HEAD) {
                let part = |i: usize| Table::new(&qkv[i * w + h..], len, HEAD, 3 * w);
                multiply(1.0 / (HEAD as f32).sqrt(), part(0), part(1).turned(), &mut weights, len);
                for (i, row) in weights.chunks_exact_mut(len).enumerate() {
                    let (seen, hidden) = row.split_at_mut(if self.back_only { i + 1 } else { len });
                    hidden.fill(0.0);
                    let top = seen.iter().copied().fold(f32::MIN, f32::max);
                    seen.iter_mut().for_each(|v| *v = (*v - top).exp());
                    let sum: f32 = seen.iter().sum();
                    seen.iter_mut().for_each(|v| *v /= sum);
                }
                multiply(1.0, Table::new(&weights, len, len, len), part(2), &mut out[h..], w);
            }
        }
        out
    }
}

/// Into the shared space, at length one.
fn finish(rows: &[f32], into: &[f32], width: usize) -> Vec<Vector> {
    let n = rows.len() / width;
    let mut out = vec![0.0; n * DIM];
    multiply(1.0, Table::new(rows, n, width, width), Table::new(into, width, DIM, DIM), &mut out, DIM);
    out.chunks_exact(DIM)
        .map(|v| {
            let long = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
            std::array::from_fn(|i| v[i] / long)
        })
        .collect()
}

// ---- pictures ----

pub struct Pictures {
    patches: Linear,
    class: Vec<f32>,
    place: Vec<f32>,
    before: Norm,
    stack: Stack,
    after: Norm,
    into: Vec<f32>,
}

const PICTURE_WIDTH: usize = 768;

impl Pictures {
    pub fn load(path: &Path) -> Result<Self> {
        let w = &mut Weights::open(path)?;
        Ok(Self {
            patches: Linear::load(w, "visual.conv1.weight", None, 3 * PATCH * PATCH, PICTURE_WIDTH)?,
            class: w.all("visual.class_embedding")?,
            place: w.all("visual.positional_embedding")?,
            before: Norm::load(w, "visual.ln_pre")?,
            stack: Stack::load(w, "visual.transformer", PICTURE_WIDTH, false)?,
            after: Norm::load(w, "visual.ln_post")?,
            into: w.all("visual.proj")?,
        })
    }

    /// Several at once is faster than one at a time.
    pub fn read(&self, images: &[RgbImage]) -> Vec<Vector> {
        if images.is_empty() {
            return Vec::new();
        }
        let patches: Vec<f32> = images.iter().flat_map(|i| cut(&fit(i))).collect();
        let len = (SIDE / PATCH).pow(2) + 1;
        let mut x = Vec::with_capacity(images.len() * len * PICTURE_WIDTH);
        for rows in self.patches.run(&patches).chunks_exact((len - 1) * PICTURE_WIDTH) {
            let at = x.len();
            x.extend_from_slice(&self.class);
            x.extend_from_slice(rows);
            x[at..].iter_mut().zip(&self.place).for_each(|(v, p)| *v += p);
        }
        let x = self.stack.run(self.before.run(&x), len);
        // The first row of each picture sums it up.
        let first: Vec<f32> = x.chunks_exact(len * PICTURE_WIDTH).flat_map(|p| &p[..PICTURE_WIDTH]).copied().collect();
        finish(&self.after.run(&first), &self.into, PICTURE_WIDTH)
    }
}

/// The middle of the picture, in the size the model knows.
fn fit(img: &RgbImage) -> Vec<u8> {
    use image::imageops::{crop_imm, resize, FilterType};
    let (w, h) = (img.width.max(1), img.height.max(1));
    let Some(whole) = image::ImageBuffer::<image::Rgb<u8>, _>::from_raw(w, h, img.pixels.as_slice()) else {
        return vec![0; SIDE * SIDE * 3];
    };
    let side = SIDE as u32;
    let other = |long: u32, short: u32| (side as u64 * long as u64 / short as u64) as u32;
    let (nw, nh) = if w <= h { (side, other(h, w)) } else { (other(w, h), side) };
    let small = resize(&whole, nw, nh, FilterType::CatmullRom);
    let middle = |n: u32| ((n - side) as f32 / 2.0).round_ties_even() as u32;
    crop_imm(&small, middle(nw), middle(nh), side, side).to_image().into_raw()
}

/// Square patches, each as all its red, then all its green, then all its blue.
fn cut(px: &[u8]) -> Vec<f32> {
    let mut out = Vec::with_capacity(px.len());
    for top in (0..SIDE).step_by(PATCH) {
        for left in (0..SIDE).step_by(PATCH) {
            for c in 0..3 {
                for y in top..top + PATCH {
                    out.extend((left..left + PATCH).map(|x| (px[(y * SIDE + x) * 3 + c] as f32 / 255.0 - MEAN[c]) / STD[c]));
                }
            }
        }
    }
    out
}

// ---- words ----

pub struct Words {
    weights: Weights,
    place: Vec<f32>,
    stack: Stack,
    after: Norm,
    into: Vec<f32>,
    spelling: Spelling,
}

const WORD_WIDTH: usize = 512;

impl Words {
    pub fn load(path: &Path, merges: &Path) -> Result<Self> {
        let mut w = Weights::open(path)?;
        Ok(Self {
            place: w.all("positional_embedding")?,
            stack: Stack::load(&mut w, "transformer", WORD_WIDTH, true)?,
            after: Norm::load(&mut w, "ln_final")?,
            into: w.all("text_projection")?,
            spelling: Spelling::new(&std::fs::read_to_string(merges)?),
            weights: w,
        })
    }

    pub fn read(&mut self, text: &str) -> Result<Vector> {
        let ids = self.spelling.ids(text);
        let mut x = Vec::with_capacity(ids.len() * WORD_WIDTH);
        for id in &ids {
            x.extend(self.weights.read("token_embedding.weight", Some((*id, WORD_WIDTH)))?);
        }
        x.iter_mut().zip(&self.place).for_each(|(v, p)| *v += p);
        // Later places can't change earlier ones, so the empty ones after the end are left out.
        let x = self.stack.run(x, ids.len());
        let last = self.after.run(&x[x.len() - WORD_WIDTH..]);
        Ok(finish(&last, &self.into, WORD_WIDTH)[0])
    }
}

/// Splits words into the pieces the model knows.
struct Spelling {
    ids: HashMap<String, usize>,
    /// Which two pieces are joined first.
    order: HashMap<(String, String), usize>,
    letters: Vec<char>,
    split: Regex,
}

impl Spelling {
    fn new(merges: &str) -> Self {
        // Every byte gets a visible letter. Those that print stand for themselves.
        let plain = |b: u32| matches!(b, 33..=126 | 161..=172 | 174..=255);
        let mut next = 256;
        let letters: Vec<char> = (0..256u32)
            .map(|b| {
                let c = if plain(b) { b } else { next += 1; next - 1 };
                char::from_u32(c).unwrap_or(' ')
            })
            .collect();
        let bytes = || (0..256).filter(|b| plain(*b)).chain((0..256).filter(|b| !plain(*b))).map(|b| letters[b as usize]);
        let pairs: Vec<(String, String)> = merges
            .lines()
            .skip(1)
            .filter_map(|l| l.split_once(' '))
            .map(|(a, b)| (a.to_string(), b.trim_end().to_string()))
            .take(49152 - 256 - 2)
            .collect();
        let names = bytes()
            .map(String::from)
            .chain(bytes().map(|c| format!("{c}</w>")))
            .chain(pairs.iter().map(|(a, b)| format!("{a}{b}")))
            .chain(["<start>".to_string(), "<end>".to_string()]);
        Self {
            ids: names.enumerate().map(|(i, s)| (s, i)).collect(),
            order: pairs.into_iter().enumerate().map(|(i, p)| (p, i)).collect(),
            letters,
            split: Regex::new(r"'s|'t|'re|'ve|'m|'ll|'d|\p{L}+|\p{N}|[^\s\p{L}\p{N}]+").expect("pattern"),
        }
    }

    fn pieces(&self, word: &str) -> Vec<String> {
        let mut parts: Vec<String> = word.bytes().map(|b| self.letters[b as usize].to_string()).collect();
        if let Some(last) = parts.last_mut() {
            last.push_str("</w>");
        }
        loop {
            let first = (1..parts.len())
                .filter_map(|i| Some((*self.order.get(&(parts[i - 1].clone(), parts[i].clone()))?, i)))
                .min();
            let Some((_, i)) = first else { return parts };
            let (a, b) = (parts[i - 1].clone(), parts[i].clone());
            let mut joined = Vec::with_capacity(parts.len());
            let mut it = parts.into_iter().peekable();
            while let Some(p) = it.next() {
                if p == a && it.peek() == Some(&b) {
                    it.next();
                    joined.push(format!("{a}{b}"));
                } else {
                    joined.push(p);
                }
            }
            parts = joined;
        }
    }

    fn ids(&self, text: &str) -> Vec<usize> {
        let text = text.to_lowercase();
        let end = self.ids.len() - 1;
        let mut out = vec![end - 1];
        out.extend(self.split.find_iter(&text).flat_map(|m| self.pieces(m.as_str())).filter_map(|p| self.ids.get(&p).copied()));
        out.truncate(LONGEST - 1);
        out.push(end);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_joined_in_the_learned_order() {
        let s = Spelling::new("#version\nd o\ng s</w>\ndo gs</w>\n");
        assert_eq!(s.pieces("dogs"), ["dogs</w>"]);
        assert_eq!(s.pieces("dodo"), ["do", "d", "o</w>"]);
        assert_eq!(s.pieces("é").len(), 2, "two bytes");
        let ids = s.ids("Dogs  dogs!");
        assert_eq!((ids.len(), ids[1], ids[1] == ids[2]), (5, 256 * 2 + 2, true));
        assert_eq!(s.ids(&"dog ".repeat(200)).len(), LONGEST);
    }

    #[test]
    fn multiplying_matches_doing_it_by_hand() {
        let (a, b): (Vec<f32>, Vec<f32>) = ((0..6).map(|i| i as f32).collect(), (0..6).map(|i| (i * i) as f32).collect());
        let mut out = vec![9.0; 6];
        // 2x3 by 3x2, written into rows that are 3 apart.
        multiply(2.0, Table::new(&a, 2, 3, 3), Table::new(&b, 2, 3, 3).turned(), &mut out, 3);
        assert_eq!(out, [18.0, 132.0, 9.0, 48.0, 432.0, 9.0]);
    }

    #[test]
    fn the_curve_is_close_to_the_formula() {
        let mut x: Vec<f32> = (-900..900).map(|i| i as f32 / 100.0 + 0.0031).collect();
        let want: Vec<f32> = x.iter().map(|x| x * 0.5 * (1.0 + libm::erf(*x as f64 / 2f64.sqrt()) as f32)).collect();
        gelu(&mut x);
        assert!(x.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-5));
    }
}
