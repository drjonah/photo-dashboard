//! A model that turns a face into a short list of numbers, close together for the same person.
//! SFace, a MobileFaceNet shared by OpenCV under the Apache 2.0 licence.
//!
//! Like `clip`, only the arithmetic this one model needs, so there is no framework to carry.

use std::collections::HashMap;
use std::path::Path;

use crate::clip::{multiply, Table};
use crate::decode::RgbImage;
use crate::error::{Error, Result};

/// How many numbers describe a face.
pub const DIM: usize = 128;
pub type Face = [f32; DIM];
pub type Point = [f32; 2];

/// Faces are looked at in this size, with the eyes and mouth always in the same place.
const SIDE: usize = 112;
/// Where they go: the eyes, the tip of the nose, and the corners of the mouth. Left is the left
/// of the picture.
const PLACES: [Point; 5] = [[38.2946, 51.6963], [73.5318, 51.5014], [56.0252, 71.7366], [41.5493, 92.3655], [70.7299, 92.2041]];

/// Each pair of layers after the first one: how many numbers come out, and how far it steps.
const LAYERS: [(usize, usize); 13] = [
    (64, 1), (128, 2), (128, 1), (256, 2), (256, 1), (512, 2), (512, 1), (512, 1), (512, 1), (512, 1), (512, 1), (1024, 2), (1024, 1),
];
/// What is left of the picture's side at the end.
const LAST: usize = SIDE / 16;

// ---- the file ----

/// The numbers in an ONNX file, by name. Reads just enough of the format to find them.
struct Weights(HashMap<String, Vec<f32>>);

fn number(from: &mut &[u8]) -> Option<u64> {
    let mut out = 0;
    for shift in (0..64).step_by(7) {
        let (b, rest) = from.split_first()?;
        *from = rest;
        out |= u64::from(b & 127) << shift;
        if b & 128 == 0 {
            return Some(out);
        }
    }
    None
}

/// Every field of a message: its number and its bytes. Plain numbers aren't needed, so they come
/// as no bytes at all. None when the file is cut short or isn't such a file.
fn fields<'a>(mut from: &'a [u8], mut each: impl FnMut(u64, &'a [u8]) -> Option<()>) -> Option<()> {
    while !from.is_empty() {
        let key = number(&mut from)?;
        let long = match key & 7 {
            0 => number(&mut from).map(|_| 0)?,
            1 => 8,
            2 => usize::try_from(number(&mut from)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (bytes, rest) = from.split_at_checked(long)?;
        from = rest;
        each(key >> 3, bytes)?;
    }
    Some(())
}

impl Weights {
    fn open(path: &Path) -> Result<Self> {
        let file = std::fs::read(path)?;
        let mut all = HashMap::new();
        let mut table = |bytes| {
            let (mut name, mut numbers) = (String::new(), vec![]);
            fields(bytes, |n, b| {
                match n {
                    8 => name = String::from_utf8_lossy(b).into(),
                    4 | 9 => numbers.extend(b.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))),
                    _ => {}
                }
                Some(())
            })?;
            all.insert(name, numbers);
            Some(())
        };
        fields(&file, |n, graph| if n == 7 { fields(graph, |n, bytes| if n == 5 { table(bytes) } else { Some(()) }) } else { Some(()) })
            .ok_or_else(|| Error::msg("The face model is damaged."))?;
        Ok(Self(all))
    }

    fn take(&mut self, name: &str, long: usize) -> Result<Vec<f32>> {
        self.0.remove(name).filter(|v| v.len() == long).ok_or_else(|| Error::msg(format!("The face model is damaged: {name}")))
    }

    /// The step that evens out what a layer gives, as one factor and one shift for each channel.
    fn even(&mut self, name: &str, channels: usize, least: f32) -> Result<(Vec<f32>, Vec<f32>)> {
        let mut part = |p: &str| self.take(&format!("{name}_{p}"), channels);
        let (gamma, beta, mean, var) = (part("gamma")?, part("beta")?, part("moving_mean")?, part("moving_var")?);
        let scale: Vec<f32> = gamma.iter().zip(&var).map(|(g, v)| g / (v + least).sqrt()).collect();
        let shift = beta.iter().zip(&mean).zip(&scale).map(|((b, m), s)| b - m * s).collect();
        Ok((scale, shift))
    }
}

// ---- the model ----

/// A layer that looks at neighbouring points, with the evening out worked into its weights.
struct Layer {
    weight: Vec<f32>,
    shift: Vec<f32>,
    /// What is left of the numbers below zero.
    below: Vec<f32>,
}

impl Layer {
    fn load(w: &mut Weights, name: &str, each: usize, to: usize) -> Result<Self> {
        let mut weight = w.take(&format!("{name}_conv2d_weight"), each * to)?;
        let (scale, shift) = w.even(&format!("{name}_batchnorm"), to, 1e-3)?;
        weight.chunks_exact_mut(each).zip(&scale).for_each(|(row, s)| row.iter_mut().for_each(|v| *v *= s));
        Ok(Self { weight, shift, below: w.take(&format!("{name}_relu_gamma"), to)? })
    }

    fn finish(&self, out: &mut [f32]) {
        let long = out.len() / self.shift.len();
        for ((row, shift), below) in out.chunks_exact_mut(long).zip(&self.shift).zip(&self.below) {
            row.iter_mut().for_each(|v| {
                *v += shift;
                *v *= if *v < 0.0 { *below } else { 1.0 };
            });
        }
    }

    /// Mix the channels of each point, or whatever else `x` has in its rows.
    fn mix(&self, x: &[f32], points: usize) -> Vec<f32> {
        let (from, to) = (x.len() / points, self.shift.len());
        let mut out = vec![0.0; to * points];
        multiply(1.0, Table::new(&self.weight, to, from, from), Table::new(x, from, points, points), &mut out, points);
        self.finish(&mut out);
        out
    }

    /// Look at the 3 x 3 points around each one, in every channel by itself.
    fn around(&self, x: &[f32], side: usize, step: usize) -> Vec<f32> {
        let small = side.div_ceil(step);
        let mut out = vec![0.0; self.shift.len() * small * small];
        let wide = side + 2;
        // An empty edge all around, so the corners need no special care.
        let mut room = vec![0.0; wide * wide];
        for ((x, out), k) in x.chunks_exact(side * side).zip(out.chunks_exact_mut(small * small)).zip(self.weight.chunks_exact(9)) {
            for (row, x) in room[wide..].chunks_exact_mut(wide).zip(x.chunks_exact(side)) {
                row[1..=side].copy_from_slice(x);
            }
            for (y, out) in out.chunks_exact_mut(small).enumerate() {
                let rows: [&[f32]; 3] = std::array::from_fn(|i| &room[(y * step + i) * wide..][..wide]);
                for (x, out) in out.iter_mut().enumerate() {
                    let at = x * step;
                    *out = (0..3).map(|i| rows[i][at] * k[i * 3] + rows[i][at + 1] * k[i * 3 + 1] + rows[i][at + 2] * k[i * 3 + 2]).sum();
                }
            }
        }
        self.finish(&mut out);
        out
    }
}

pub struct Faces {
    first: Layer,
    pairs: Vec<(Layer, Layer)>,
    before: (Vec<f32>, Vec<f32>),
    weight: Vec<f32>,
    bias: Vec<f32>,
    after: (Vec<f32>, Vec<f32>),
}

impl Faces {
    pub fn load(path: &Path) -> Result<Self> {
        let w = &mut Weights::open(path)?;
        let mut from = 32;
        let first = Layer::load(w, "conv_1", 27, from)?;
        let pairs = LAYERS
            .iter()
            .enumerate()
            .map(|(i, (to, _))| {
                let n = i + 2;
                let pair = (Layer::load(w, &format!("conv_{n}_dw"), 9, from)?, Layer::load(w, &format!("conv_{n}"), from, *to)?);
                from = *to;
                Ok(pair)
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            first,
            pairs,
            before: w.even("bn1", from, 2e-5)?,
            weight: w.take("pre_fc1_weight", from * LAST * LAST * DIM)?,
            bias: w.take("pre_fc1_bias", DIM)?,
            after: w.even("fc1", DIM, 2e-5)?,
        })
    }

    /// The numbers for the face with these five points, at length one. The points are the eyes,
    /// the nose and the corners of the mouth, from the left of the picture to the right.
    pub fn read(&self, img: &RgbImage, points: &[Point; 5]) -> Option<Face> {
        Some(self.run(&straighten(img, points)?))
    }

    /// `x` is a straightened face: all its red, then all its green, then all its blue.
    fn run(&self, x: &[f32]) -> Face {
        // For each point, the 27 numbers in and around it.
        let mut around = vec![0.0; 27 * SIDE * SIDE];
        for (n, out) in around.chunks_exact_mut(SIDE * SIDE).enumerate() {
            let (x, dy, dx) = (&x[n / 9 * SIDE * SIDE..][..SIDE * SIDE], n % 9 / 3, n % 3);
            for (i, v) in out.iter_mut().enumerate() {
                let (yy, xx) = ((i / SIDE + dy).wrapping_sub(1), (i % SIDE + dx).wrapping_sub(1));
                if yy < SIDE && xx < SIDE {
                    *v = x[yy * SIDE + xx];
                }
            }
        }
        let mut x = self.first.mix(&around, SIDE * SIDE);
        let mut side = SIDE;
        for ((around, mix), (_, step)) in self.pairs.iter().zip(LAYERS) {
            x = around.around(&x, side, step);
            side /= step;
            x = mix.mix(&x, side * side);
        }
        for ((row, scale), shift) in x.chunks_exact_mut(side * side).zip(&self.before.0).zip(&self.before.1) {
            row.iter_mut().for_each(|v| *v = *v * scale + shift);
        }
        let mut out = [0.0; DIM];
        multiply(1.0, Table::new(&self.weight, DIM, x.len(), x.len()), Table::new(&x, x.len(), 1, 1), &mut out, 1);
        for (i, v) in out.iter_mut().enumerate() {
            *v = (*v + self.bias[i]) * self.after.0[i] + self.after.1[i];
        }
        unit(out)
    }
}

pub(crate) fn unit(v: Face) -> Face {
    let long = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.map(|x| x / long)
}

// ---- straightening ----

/// Turn, move and size the picture so that the eyes, nose and mouth land where the model expects
/// them. None when the points make no sense.
fn straighten(img: &RgbImage, points: &[Point; 5]) -> Option<Vec<f32>> {
    let middle = |p: &[Point; 5]| -> Point { std::array::from_fn(|i| p.iter().map(|p| p[i]).sum::<f32>() / 5.0) };
    let (from, to) = (middle(&PLACES), middle(points));
    // The turn and size that fit best, from the model's places to the picture.
    let (mut along, mut across, mut size) = (0.0, 0.0, 0.0);
    for (a, b) in PLACES.iter().zip(points) {
        let (ax, ay, bx, by) = (a[0] - from[0], a[1] - from[1], b[0] - to[0], b[1] - to[1]);
        along += ax * bx + ay * by;
        across += ax * by - ay * bx;
        size += ax * ax + ay * ay;
    }
    let (cos, sin) = (along / size, across / size);
    let scale = cos.hypot(sin);
    if !scale.is_finite() || scale < 0.05 {
        return None;
    }
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 || img.pixels.len() < w * h * 3 {
        return None;
    }
    // Large faces are averaged down, or fine detail would turn into noise.
    let fine = (scale.ceil() as usize).clamp(1, 16);
    let mut out = vec![0.0; 3 * SIDE * SIDE];
    for i in 0..SIDE * SIDE {
        let mut sum = [0.0; 3];
        for n in 0..fine * fine {
            let part = |n: usize| (n as f32 + 0.5) / fine as f32 - 0.5;
            let (x, y) = ((i % SIDE) as f32 + part(n % fine) - from[0], (i / SIDE) as f32 + part(n / fine) - from[1]);
            let (x, y) = (cos * x - sin * y + to[0], sin * x + cos * y + to[1]);
            // Beside the picture there is nothing, and the model was taught with black there.
            if x < 0.0 || y < 0.0 || x > (w - 1) as f32 || y > (h - 1) as f32 {
                continue;
            }
            let (x0, y0) = (x as usize, y as usize);
            let (fx, fy) = (x - x0 as f32, y - y0 as f32);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            for (c, sum) in sum.iter_mut().enumerate() {
                let at = |x: usize, y: usize| f32::from(img.pixels[(y * w + x) * 3 + c]);
                *sum += (at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx) * (1.0 - fy) + (at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx) * fy;
            }
        }
        for c in 0..3 {
            out[c * SIDE * SIDE + i] = (sum[c] / (fine * fine) as f32 - 127.5) / 128.0;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_and_enlarged_face_is_put_straight() {
        // A smooth picture, seen turned by 0.4 and three times as large.
        let (sin, cos) = 0.4f32.sin_cos();
        let color = |x: f32, y: f32| [x * 2.0, y * 2.0, 100.0];
        let place = |p: &Point| [(p[0] * cos - p[1] * sin) * 3.0 + 150.0, (p[0] * sin + p[1] * cos) * 3.0 + 10.0];
        let (w, h) = (500, 500);
        let pixels = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (((i % w) as f32 - 150.0) / 3.0, ((i / w) as f32 - 10.0) / 3.0);
                color(x * cos + y * sin, y * cos - x * sin).map(|v| v.clamp(0.0, 255.0) as u8)
            })
            .collect();
        let img = RgbImage { width: w as u32, height: h as u32, pixels };
        let out = straighten(&img, &PLACES.map(|p| place(&p))).unwrap();
        for (x, y) in [(10, 10), (56, 56), (100, 20), (30, 100)] {
            let want = color(x as f32, y as f32);
            for c in 0..3 {
                let got = out[(c * SIDE + y) * SIDE + x] * 128.0 + 127.5;
                assert!((got - want[c]).abs() < 2.0, "{got} instead of {} at {x}, {y}", want[c]);
            }
        }
        assert!(straighten(&img, &[[5.0, 5.0]; 5]).is_none());
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        for bytes in [&b""[..], b"\x3a\xff", b"not a model at all"] {
            let path = tmp.path().join("m");
            std::fs::write(&path, bytes).unwrap();
            assert!(Faces::load(&path).is_err());
        }
    }

    /// Needs the model, and a face with the numbers another program got from it:
    /// LUMEN_FACES=<model> LUMEN_FACE=<112 x 112 raw RGB> LUMEN_FACE_IS=<128 floats>
    #[test]
    fn the_numbers_are_the_models_own() {
        let var = |k: &str| std::env::var(k).ok();
        let (Some(model), Some(face), Some(want)) = (var("LUMEN_FACES"), var("LUMEN_FACE"), var("LUMEN_FACE_IS")) else {
            eprintln!("skipped: no model");
            return;
        };
        let m = Faces::load(Path::new(&model)).unwrap();
        let img = RgbImage { width: 112, height: 112, pixels: std::fs::read(face).unwrap() };
        let t = std::time::Instant::now();
        let got = m.read(&img, &PLACES).unwrap();
        println!("{:?} a face", t.elapsed());
        let want: Vec<f32> = std::fs::read(want).unwrap().chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
        let close: f32 = got.iter().zip(&want).map(|(a, b)| a * b).sum();
        assert!(close > 0.9999, "{close}");
    }
}
