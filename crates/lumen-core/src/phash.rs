//! 64-bit pHash plus mean RGB. Same algorithm as the Python app so similar
//! groups match, unless the person asks for closer or looser ones: Hamming <= 10 and mean RGB
//! difference <= 48.

use std::path::Path;
use std::sync::OnceLock;

const N: usize = 32;
const K: usize = 8;
/// Seconds within which photos count as one moment.
const MOMENT: i64 = 3600;
const COLOR: i32 = 48;

/// How close two pictures have to be to count as alike.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Alike {
    Strict,
    #[default]
    Normal,
    Loose,
}

impl Alike {
    /// The most bits that may differ. Photos from other moments have to match more closely.
    /// Otherwise every dark sky with a bright spot is the same photo.
    fn bits(self, apart: bool) -> u32 {
        match (self, apart) {
            (Alike::Strict, false) => 6,
            (Alike::Normal, false) => 10,
            (Alike::Loose, false) => 14,
            (Alike::Strict, true) => 2,
            (Alike::Normal, true) => 4,
            (Alike::Loose, true) => 6,
        }
    }
}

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

/// Every format goes through the same decoder at the same size, so a HEIC and a JPEG of the
/// same photo come out alike.
pub const DECODE: u32 = 480;

pub fn phash(path: &Path) -> Option<String> {
    of(&crate::decode::decode_rgb(path, DECODE)?)
}

pub fn of(img: &crate::decode::RgbImage) -> Option<String> {
    let rgb = scale_area(&img.pixels, img.width, img.height, N, N)?;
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

/// The average colour stored in a fingerprint, shown while the real picture loads.
pub fn color_of(phash: &str) -> Option<String> {
    Some(format!("#{}", phash.get(16..22)?))
}

/// A fingerprint ready for comparing millions of pairs.
#[derive(Clone, Copy)]
pub struct Print {
    pub id: i64,
    bits: u64,
    rgb: Option<[i32; 3]>,
    /// When it was taken, in seconds.
    at: Option<i64>,
}

impl Print {
    pub fn parse(id: i64, s: &str, taken: Option<&str>) -> Option<Print> {
        let bits = u64::from_str_radix(s.get(..16)?, 16).ok()?;
        let byte = |i: usize| i32::from_str_radix(s.get(i..i + 2)?, 16).ok();
        let rgb = (|| Some([byte(16)?, byte(18)?, byte(20)?]))();
        let at = taken.and_then(crate::events::parse_taken).map(|t| t.and_utc().timestamp());
        Some(Print { id, bits, rgb, at })
    }

    /// A plain picture, such as a black frame, looks like every other one.
    pub(crate) fn blank(&self) -> bool {
        self.bits.count_ones() < 4
    }

    fn light(&self) -> i32 {
        self.rgb.map_or(0, |c| c.iter().sum())
    }

    pub fn alike(&self, o: &Print, how: Alike) -> bool {
        let apart = matches!((self.at, o.at), (Some(a), Some(b)) if (a - b).abs() > MOMENT);
        if (self.bits ^ o.bits).count_ones() > how.bits(apart) {
            return false;
        }
        match (self.rgb, o.rgb) {
            (Some(a), Some(b)) => (0..3).map(|i| (a[i] - b[i]).abs()).sum::<i32>() <= COLOR,
            _ => true,
        }
    }
}

/// Groups of two or more pictures that look alike.
///
/// Everything in a group looks like its first picture. Joining any chain of lookalikes would
/// let a large library run together into one huge group of unrelated photos.
pub fn groups(mut prints: Vec<Print>, how: Alike) -> Vec<Vec<i64>> {
    use rayon::prelude::*;
    // Two alike pictures differ by at most COLOR in total brightness, so after sorting by
    // brightness only a narrow window has to be compared.
    prints.sort_by_key(|p| (p.light(), p.id));
    let known = prints.iter().all(|p| p.rgb.is_some());
    let pairs: Vec<(u32, u32)> = (0..prints.len())
        .into_par_iter()
        .flat_map_iter(|i| {
            let a = prints[i];
            let prints = &prints;
            (i + 1..prints.len())
                .take_while(move |&j| !known || prints[j].light() - a.light() <= COLOR)
                .filter(move |&j| a.alike(&prints[j], how))
                .map(move |j| (i as u32, j as u32))
        })
        .collect();
    gather(&prints.iter().map(|p| p.id).collect::<Vec<_>>(), pairs)
}

/// Groups around the members with the most lookalikes. `pairs` are places in `ids`.
pub(crate) fn gather(ids: &[i64], pairs: Vec<(u32, u32)>) -> Vec<Vec<i64>> {
    let mut near: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for (a, b) in pairs {
        near.entry(a).or_default().push(b);
        near.entry(b).or_default().push(a);
    }
    // Start from the picture with the most lookalikes, so groups form around their centre.
    let mut order: Vec<u32> = near.keys().copied().collect();
    order.sort_by_key(|i| (std::cmp::Reverse(near[i].len()), ids[*i as usize]));
    let mut taken = vec![false; ids.len()];
    let mut out = Vec::new();
    for i in order {
        if taken[i as usize] {
            continue;
        }
        let mut group = vec![i];
        group.extend(near[&i].iter().copied().filter(|j| !taken[*j as usize]));
        if group.len() < 2 {
            continue;
        }
        for j in &group {
            taken[*j as usize] = true;
        }
        let mut ids: Vec<i64> = group.iter().map(|j| ids[*j as usize]).collect();
        ids.sort_unstable();
        out.push(ids);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print(id: i64, bits: u64, rgb: &str) -> Print {
        Print::parse(id, &format!("{bits:016x}{rgb}"), None).unwrap()
    }

    #[test]
    fn a_chain_of_lookalikes_is_not_one_group() {
        // Each is 8 bits from the next, so the ends are far apart.
        let chain: Vec<Print> = (0..6).map(|i| print(i, (1u64 << (i * 8)) - 1, "808080")).collect();
        let got = groups(chain.clone(), Alike::Normal);
        assert!(got.iter().all(|g| g.len() <= 3), "{got:?}");
        for g in &got {
            let centre = g.iter().any(|a| g.iter().all(|b| a == b || chain[*a as usize].alike(&chain[*b as usize], Alike::Normal)));
            assert!(centre);
        }
    }

    #[test]
    fn other_moments_have_to_match_closely() {
        let at = |id: i64, bits: u64, when: &str| Print::parse(id, &format!("{bits:016x}101020"), Some(when)).unwrap();
        let first = at(1, 0, "2024-04-05T20:00:00");
        assert!(first.alike(&at(2, 0xff, "2024-04-05T20:00:09"), Alike::Normal));
        assert!(!first.alike(&at(3, 0xff, "2022-04-24T03:16:00"), Alike::Normal));
        assert!(first.alike(&at(4, 0x7, "2022-04-24T03:16:00"), Alike::Normal), "a smaller export with a new date is still the same photo");
    }

    #[test]
    fn same_shape_in_another_colour_is_not_alike() {
        assert!(groups(vec![print(1, 5, "ff0000"), print(2, 5, "0000ff")], Alike::Normal).is_empty());
        assert_eq!(groups(vec![print(1, 5, "ff0000"), print(2, 4, "f80402")], Alike::Normal), vec![vec![1, 2]]);
    }

    #[test]
    fn a_large_library_is_grouped_quickly() {
        let mut x = 88172645463325252u64;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let mut all: Vec<Print> = (0..40_000)
            .map(|i| print(i, next(), &format!("{:06x}", next() & 0xffffff)))
            .collect();
        all.push(Print { id: 90_000, ..all[123] });
        let t = std::time::Instant::now();
        assert!(groups(all, Alike::Loose).contains(&vec![123, 90_000]));
        assert!(t.elapsed().as_secs() < 20, "took {:?}", t.elapsed());
    }
}
