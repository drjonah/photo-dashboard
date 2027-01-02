//! 64-bit pHash plus mean RGB. Same algorithm as the Python app so similar
//! groups match: Hamming <= 10 and mean RGB difference <= 48.

use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use crate::media::{ffmpeg_bin};

const N: usize = 32;
const K: usize = 8;
pub const SIMILAR: u32 = 10;

fn cos_table() -> &'static [[f64; N]; N] {
    static T: OnceLock<[[f64; N]; N]> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = [[0.0; N]; N];
        for k in 0..N {
            for i in 0..N {
                t[k][i] = (std::f64::consts::PI * k as f64 * (2 * i + 1) as f64 / (2.0 * N as f64)).cos();
            }
        }
        t
    })
}

fn dct(vec: &[f64]) -> [f64; N] {
    let cos = cos_table();
    let mut out = [0.0; N];
    for k in 0..N {
        let mut s = 0.0;
        for i in 0..N {
            s += vec[i] * cos[k][i];
        }
        out[k] = s;
    }
    out
}

pub fn rgb32(path: &Path, ext: &str) -> Option<Vec<u8>> {
    if !matches!(ext, ".heic" | ".heif" | ".dng" | ".cr2" | ".cr3" | ".nef" | ".arw" | ".raf" | ".orf" | ".rw2") {
        if let Some(pix) = ffmpeg_rgb(path) {
            return Some(pix);
        }
    }
    // ImageIO / fallback decode, then scale with ffmpeg via a temp jpeg if needed.
    if let Some(rgb) = crate::decode::decode_rgb(path, 64) {
        return scale_area(&rgb.pixels, rgb.width, rgb.height, N, N);
    }
    None
}

fn ffmpeg_rgb(path: &Path) -> Option<Vec<u8>> {
    let out = Command::new(ffmpeg_bin())
        .args([
            "-v", "error", "-i",
        ])
        .arg(path)
        .args([
            "-vf",
            &format!("scale={N}:{N}:flags=area,format=rgb24"),
            "-frames:v", "1", "-f", "rawvideo", "-",
        ])
        .output()
        .ok()?;
    if out.stdout.len() == N * N * 3 {
        Some(out.stdout)
    } else {
        None
    }
}

fn scale_area(src: &[u8], sw: u32, sh: u32, dw: usize, dh: usize) -> Option<Vec<u8>> {
    if sw == 0 || sh == 0 || src.len() < (sw * sh * 3) as usize {
        return None;
    }
    let mut out = vec![0u8; dw * dh * 3];
    for y in 0..dh {
        let y0 = y * sh as usize / dh;
        let y1 = ((y + 1) * sh as usize / dh).max(y0 + 1).min(sh as usize);
        for x in 0..dw {
            let x0 = x * sw as usize / dw;
            let x1 = ((x + 1) * sw as usize / dw).max(x0 + 1).min(sw as usize);
            let mut acc = [0u64; 3];
            let mut n = 0u64;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = (yy * sw as usize + xx) * 3;
                    acc[0] += src[i] as u64;
                    acc[1] += src[i + 1] as u64;
                    acc[2] += src[i + 2] as u64;
                    n += 1;
                }
            }
            let o = (y * dw + x) * 3;
            out[o] = (acc[0] / n) as u8;
            out[o + 1] = (acc[1] / n) as u8;
            out[o + 2] = (acc[2] / n) as u8;
        }
    }
    Some(out)
}

pub fn phash(path: &Path, ext: &str) -> Option<String> {
    let rgb = rgb32(path, ext)?;
    let pix: Vec<f64> = (0..N * N)
        .map(|i| {
            let o = i * 3;
            ((rgb[o] as u32 * 77 + rgb[o + 1] as u32 * 150 + rgb[o + 2] as u32 * 29) / 256) as f64
        })
        .collect();
    let rows: Vec<[f64; N]> = (0..N).map(|y| dct(&pix[y * N..(y + 1) * N])).collect();
    let mut cols = vec![[0.0; N]; N];
    for x in 0..N {
        let col: Vec<f64> = (0..N).map(|y| rows[y][x]).collect();
        cols[x] = dct(&col);
    }
    let mut low = Vec::with_capacity(K * K);
    for y in 0..K {
        for x in 0..K {
            low.push(cols[x][y]);
        }
    }
    let mut rest = low[1..].to_vec();
    rest.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mid = rest[rest.len() / 2];
    let mut bits: u64 = 0;
    for v in &low {
        bits = (bits << 1) | u64::from(*v > mid);
    }
    let n = (N * N) as u32;
    let mean: String = (0..3)
        .map(|c| format!("{:02x}", rgb.iter().skip(c).step_by(3).map(|v| *v as u32).sum::<u32>() / n))
        .collect();
    Some(format!("{bits:016x}{mean}"))
}

pub fn hamming(a: &str, b: &str) -> u32 {
    if a.len() < 16 || b.len() < 16 {
        return 64;
    }
    let xa = u64::from_str_radix(&a[..16], 16).unwrap_or(0);
    let xb = u64::from_str_radix(&b[..16], 16).unwrap_or(0);
    (xa ^ xb).count_ones()
}

pub fn alike(a: &str, b: &str) -> bool {
    if hamming(a, b) > SIMILAR {
        return false;
    }
    if a.len() < 22 || b.len() < 22 {
        return true;
    }
    let mut diff = 0i32;
    for i in [0, 2, 4] {
        let va = i32::from_str_radix(&a[16 + i..18 + i], 16).unwrap_or(0);
        let vb = i32::from_str_radix(&b[16 + i..18 + i], 16).unwrap_or(0);
        diff += (va - vb).abs();
    }
    diff <= 48
}

pub fn mean_color(path: &Path) -> Option<String> {
    let rgb = crate::decode::decode_rgb(path, 32)?;
    if rgb.pixels.is_empty() {
        return None;
    }
    let n = (rgb.pixels.len() / 3) as u32;
    let mut acc = [0u32; 3];
    for px in rgb.pixels.chunks(3) {
        acc[0] += px[0] as u32;
        acc[1] += px[1] as u32;
        acc[2] += px[2] as u32;
    }
    Some(format!("#{:02x}{:02x}{:02x}", acc[0] / n, acc[1] / n, acc[2] / n))
}
