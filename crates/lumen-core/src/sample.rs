//! Three pretend drives full of painted landscapes, for trying Lumen without touching real photos.
//!
//! Everything is drawn here from numbers, with the camera, date and place a phone would write, so
//! trips, maps, duplicates, bursts and "on this day" all have something to show.

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::db::now;
use crate::decode::{write_jpeg, RgbImage};
use crate::engine::Engine;
use crate::error::Result;
use lumen_phone::folder::FolderPhone;
use crate::media::ffmpeg_bin;

type Rgb = [f32; 3];

fn hex(s: u32) -> Rgb {
    [((s >> 16) & 255) as f32 / 255.0, ((s >> 8) & 255) as f32 / 255.0, (s & 255) as f32 / 255.0]
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn rand(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263) ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}

fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (smooth(0.0, 1.0, x - xi), smooth(0.0, 1.0, y - yi));
    let (xi, yi) = (xi as i32, yi as i32);
    let top = rand(xi, yi, seed) * (1.0 - fx) + rand(xi + 1, yi, seed) * fx;
    let low = rand(xi, yi + 1, seed) * (1.0 - fx) + rand(xi + 1, yi + 1, seed) * fx;
    top * (1.0 - fy) + low * fy
}

fn fbm(x: f32, y: f32, seed: u32, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut f) = (0.0, 0.5, 1.0);
    for o in 0..octaves {
        sum += amp * noise(x * f, y * f, seed + o * 17);
        amp *= 0.5;
        f *= 2.03;
    }
    sum
}

/// Sky from top to horizon, far hills, near hills, and how dark it is.
struct Light {
    sky: [u32; 3],
    far: u32,
    near: u32,
    sun: u32,
    night: f32,
}

const LIGHTS: [Light; 7] = [
    Light { sky: [0x2b6cb0, 0x7db8e8, 0xe6f1f7], far: 0x8fb0c4, near: 0x27432f, sun: 0xfffbe8, night: 0.0 },
    Light { sky: [0x2e2a5e, 0xd4576b, 0xffc26b], far: 0x8a4a6b, near: 0x1d1426, sun: 0xffe9b0, night: 0.15 },
    Light { sky: [0x0a1030, 0x1a2a5a, 0x3b5488], far: 0x223056, near: 0x070b18, sun: 0xf3f4ff, night: 1.0 },
    Light { sky: [0x6c8ebf, 0xf2b5a7, 0xfde3c8], far: 0xb795a8, near: 0x3a3a52, sun: 0xfff3dc, night: 0.0 },
    Light { sky: [0x1b4f72, 0x48a9a6, 0xd4f1e4], far: 0x6fa79c, near: 0x12352c, sun: 0xffffff, night: 0.0 },
    Light { sky: [0x8a9ba8, 0xb9c4cb, 0xdfe5e8], far: 0xa3aeb5, near: 0x3c4a4c, sun: 0xf5f5f5, night: 0.0 },
    Light { sky: [0x3b1c4a, 0xb5446e, 0xff8a5c], far: 0x6d2f55, near: 0x180b1e, sun: 0xffd08a, night: 0.25 },
];

#[derive(Clone, Copy, PartialEq)]
enum Scene {
    Mountains,
    Lake,
    Sea,
    City,
    Dunes,
    Forest,
    Lanterns,
}

#[derive(Clone, Copy)]
struct Art {
    scene: Scene,
    light: usize,
    seed: u32,
    /// How far the camera moved, for bursts that are nearly the same photo.
    shift: f32,
    w: u32,
    h: u32,
}

fn sky(l: &Light, x: f32, y: f32, seed: u32, aspect: f32) -> Rgb {
    let (top, mid, low) = (hex(l.sky[0]), hex(l.sky[1]), hex(l.sky[2]));
    let mut c = if y < 0.55 { mix(top, mid, y / 0.55) } else { mix(mid, low, (y - 0.55) / 0.35) };
    let sx = 0.2 + 0.6 * rand(1, 2, seed);
    let sy = if l.night > 0.5 { 0.2 } else { 0.3 + 0.25 * rand(3, 4, seed) };
    let d = (((x - sx) * aspect).powi(2) + (y - sy).powi(2)).sqrt();
    c = mix(c, hex(l.sun), 0.45 * (-d * 5.5).exp());
    if l.night > 0.5 {
        let (gx, gy) = ((x * 260.0) as i32, (y * 200.0) as i32);
        if rand(gx, gy, seed) > 0.9965 {
            c = mix(c, [1.0; 3], 0.5 + 0.5 * rand(gy, gx, seed));
        }
    }
    c = mix(c, hex(l.sun), smooth(0.036, 0.032, d));
    let cloud = fbm(x * 3.2 * aspect, y * 9.0, seed + 5, 5);
    let bright = mix(low, [1.0; 3], 0.5 * (1.0 - l.night));
    mix(c, bright, smooth(0.5, 0.78, cloud) * 0.55 * (1.0 - l.night * 0.7) * smooth(0.75, 0.35, y))
}

fn paint(a: &Art) -> RgbImage {
    let l = &LIGHTS[a.light % LIGHTS.len()];
    let aspect = a.w as f32 / a.h as f32;
    let (far, near) = (hex(l.far), hex(l.near));
    let horizon = match a.scene {
        Scene::Sea => 0.56,
        Scene::Lake => 0.62,
        _ => 2.0,
    };
    let layers = match a.scene {
        Scene::Mountains | Scene::Forest => 5,
        Scene::Lake => 3,
        Scene::Dunes => 4,
        Scene::Sea | Scene::City => 1,
        Scene::Lanterns => 0,
    };
    let part = |i: u32| if layers > 1 { i as f32 / (layers - 1) as f32 } else { 0.3 };
    // How high each ridge is at `ax`. Worked out once per column, not once per pixel.
    let ridge = |i: u32, ax: f32| -> f32 {
        let t = part(i);
        let base = match a.scene {
            Scene::Lake => 0.42 + 0.17 * t,
            Scene::Sea => 0.55,
            Scene::Dunes => 0.52 + 0.3 * t,
            _ => 0.42 + 0.46 * t,
        };
        let rough = match a.scene {
            Scene::Dunes => 0.16,
            Scene::Sea => 0.07,
            Scene::Forest => 0.2,
            _ => 0.34 - 0.16 * t,
        };
        let freq = if a.scene == Scene::Dunes { 0.9 } else { 1.5 + t };
        let octaves = if a.scene == Scene::Dunes { 1 } else { 6 };
        let mut top = base - rough * (fbm(ax * freq + i as f32 * 9.7, 0.5, a.seed + i * 31, octaves) - 0.35);
        if a.scene == Scene::Forest || (a.scene == Scene::Mountains && i >= 3) {
            // Pointed trees along the ridge.
            let n = 26.0 - 9.0 * t;
            let cell = (ax * n).floor();
            let inside = (ax * n - cell - 0.5).abs() * 2.0;
            top -= (1.0 - inside).max(0.0) * (0.035 + 0.05 * rand(cell as i32, i as i32, a.seed)) * (0.6 + t);
        }
        top
    };
    const MARGIN: f32 = 0.2;
    let per = a.w as f32 * 2.0 / aspect;
    let columns = ((aspect + 2.0 * MARGIN) * per) as usize;
    let ridges: Vec<Vec<f32>> = (0..layers).map(|i| (0..columns).map(|k| ridge(i, k as f32 / per - MARGIN)).collect()).collect();
    let land = |x: f32, y: f32| -> Rgb {
        let ax = (x + a.shift) * aspect;
        let column = (((ax + MARGIN) * per).max(0.0) as usize).min(columns - 1);
        // Only the nearest ridge that covers this spot can be seen.
        let front = (0..layers).rev().find(|i| y > ridges[*i as usize][column]);
        let mut c = match front {
            None => sky(l, x, y, a.seed, aspect),
            Some(i) => {
                let t = part(i);
                let top = ridges[i as usize][column];
                let sand = a.scene == Scene::Dunes;
                let (f, n) = if sand { (hex(0xe3b27a), hex(0x9c5a33)) } else { (far, near) };
                let mut shade = mix(f, n, t);
                let depth = ((y - top) * 6.0).min(1.0);
                shade = mix(shade, n, depth * 0.25);
                let grain = fbm(ax * 22.0, y * 30.0, a.seed + 90 + i, 3) - 0.45;
                shade = shade.map(|v| (v * (1.0 + grain * 0.35)).clamp(0.0, 1.0));
                // Snow on the far peaks.
                if a.scene != Scene::Forest && !sand && a.scene != Scene::Sea && i < 2 && l.night < 0.5 {
                    let snow = smooth(0.05, 0.0, y - top) * smooth(0.45, 0.6, fbm(ax * 9.0, y * 14.0, a.seed + 7, 4) + 0.15);
                    shade = mix(shade, [0.96, 0.97, 1.0], snow * 0.8);
                }
                mix(shade, hex(l.sky[2]), (1.0 - t) * 0.28 * smooth(0.25, 0.0, y - top - 0.05))
            }
        };
        if a.scene == Scene::City {
            for row in 0..3 {
                let n = 11.0 + row as f32 * 3.0;
                let cell = (ax * n + row as f32 * 0.37).floor();
                let tall = 0.72 - 0.06 * row as f32 - 0.34 * rand(cell as i32, row, a.seed) * (1.0 - 0.2 * row as f32) + 0.08 * row as f32;
                if y > tall {
                    let mut b = mix(far, near, 0.35 + 0.3 * row as f32);
                    let (wx, wy) = ((ax * n * 7.0) as i32, (y * 90.0) as i32);
                    let lit = rand(wx, wy, a.seed + 3) > if l.night > 0.1 { 0.62 } else { 0.9 };
                    if wx % 2 == 0 && wy % 2 == 0 && lit && y - tall > 0.012 {
                        b = mix(b, hex(0xffd98a), 0.35 + 0.5 * l.night.max(0.2));
                    }
                    c = b;
                }
            }
        }
        if a.scene == Scene::Lanterns {
            c = mix(hex(0x1a1020), hex(0x40203a), y);
            for i in 0..34 {
                let (px, py) = (rand(i, 1, a.seed) * aspect, rand(i, 2, a.seed));
                let r = 0.03 + 0.09 * rand(i, 3, a.seed);
                let d = ((ax - px).powi(2) + (y - py).powi(2)).sqrt();
                let warm = [hex(0xffb454), hex(0xff7a59), hex(0xffe0a3), hex(0xe85d75)][(i % 4) as usize];
                let glow = smooth(r, r * 0.82, d) * 0.42 + 0.12 * (-d / r * 1.2).exp();
                c = mix(c, warm, glow);
            }
        }
        c
    };
    let mut pixels = vec![0u8; (a.w * a.h * 3) as usize];
    for (i, px) in pixels.chunks_exact_mut(3).enumerate() {
        let (ix, iy) = (i as u32 % a.w, i as u32 / a.w);
        let (x, y) = (ix as f32 / a.w as f32, iy as f32 / a.h as f32);
        let mut c = if y > horizon {
            let depth = (y - horizon) / (1.0 - horizon);
            let wave = (fbm(x * 9.0 * aspect, y * 90.0 / (0.3 + depth), a.seed + 40, 3) - 0.45) * (0.015 + 0.05 * depth);
            let mirror = land(x + wave, (horizon - (y - horizon) * 0.85 + wave).clamp(0.0, horizon - 0.002));
            let water = mix(mirror, mix(hex(l.sky[0]), near, 0.35), 0.28 + 0.34 * depth);
            let glint = smooth(0.62, 0.8, fbm(x * 26.0 * aspect, y * 160.0 / (0.25 + depth), a.seed + 60, 2));
            let water = mix(water, hex(l.sun), glint * 0.22 * (1.0 - l.night * 0.6));
            if a.scene == Scene::Sea {
                // A beach along the bottom, with foam where the water ends.
                let shore = 0.9 + 0.05 * (fbm(x * 2.4, 3.0, a.seed + 77, 3) - 0.5) * 4.0 - 0.06 * x;
                let sand = mix(hex(0xd9b98c), near, 0.25 + 0.5 * l.night);
                let wet = mix(water, [1.0; 3], smooth(0.025, 0.0, (y - shore).abs()) * 0.55);
                if y > shore { mix(wet, sand, smooth(0.0, 0.02, y - shore)) } else { wet }
            } else {
                water
            }
        } else {
            land(x, y)
        };
        let edge = ((x - 0.5).powi(2) + (y - 0.5).powi(2)).sqrt();
        let grain = (rand(ix as i32, iy as i32, a.seed + 11) - 0.5) * 0.025;
        c = c.map(|v| v * (1.0 - 0.28 * smooth(0.45, 0.85, edge)) + grain);
        for k in 0..3 {
            px[k] = (c[k].clamp(0.0, 1.0) * 255.0) as u8;
        }
    }
    RgbImage { width: a.w, height: a.h, pixels }
}

/// A message thread, drawn with plain shapes.
fn screenshot(seed: u32) -> RgbImage {
    let (w, h) = (1179u32, 2556u32);
    let dark = seed % 2 == 0;
    let (bg, other, text) = if dark { ([12, 12, 14], [44, 44, 48], [90, 90, 96]) } else { ([250, 250, 252], [228, 229, 235], [188, 190, 200]) };
    let mut img = RgbImage { width: w, height: h, pixels: bg.repeat((w * h) as usize) };
    let mut block = |x: u32, y: u32, bw: u32, bh: u32, r: u32, c: [u8; 3]| {
        for yy in y..(y + bh).min(h) {
            for xx in x..(x + bw).min(w) {
                let dx = (x + r).saturating_sub(xx).max((xx + r + 1).saturating_sub(x + bw));
                let dy = (y + r).saturating_sub(yy).max((yy + r + 1).saturating_sub(y + bh));
                if dx * dx + dy * dy <= r * r {
                    let i = ((yy * w + xx) * 3) as usize;
                    img.pixels[i..i + 3].copy_from_slice(&c);
                }
            }
        }
    };
    block(70, 70, 150, 44, 20, text);
    block(950, 70, 160, 44, 20, text);
    block(515, 190, 150, 150, 75, other);
    let mut y = 430;
    for i in 0..9 {
        let mine = rand(i, 1, seed) > 0.45;
        let lines = 1 + (rand(i, 2, seed) * 3.0) as u32;
        let bw = 380 + (rand(i, 3, seed) * 420.0) as u32;
        let bh = 70 + lines * 52;
        let x = if mine { w - bw - 50 } else { 50 };
        block(x, y, bw, bh, 46, if mine { [38, 132, 255] } else { other });
        for n in 0..lines {
            let lw = if n + 1 == lines { bw * 5 / 9 } else { bw - 100 };
            block(x + 50, y + 46 + n * 52, lw, 22, 11, if mine { [190, 220, 255] } else { text });
        }
        y += bh + 34;
    }
    block(50, 2380, 1079, 100, 50, other);
    img
}

// ---- what a phone writes into a photo ----

fn exif(model: &str, when: NaiveDateTime, at: Option<(f64, f64)>) -> Vec<u8> {
    type Tag = (u16, u16, u32, Vec<u8>);
    fn text(s: &str) -> Vec<u8> {
        [s.as_bytes(), &[0]].concat()
    }
    fn dms(v: f64) -> Vec<u8> {
        let v = v.abs();
        let parts = [v as u32, 1, (v * 60.0 % 60.0) as u32, 1, (v * 3600.0 % 60.0 * 1000.0).round() as u32, 1000];
        parts.iter().flat_map(|n| n.to_be_bytes()).collect()
    }
    fn ifd(at: usize, tags: &[Tag]) -> Vec<u8> {
        let free = at + 2 + 12 * tags.len() + 4;
        let mut head = (tags.len() as u16).to_be_bytes().to_vec();
        let mut tail: Vec<u8> = Vec::new();
        for (tag, kind, n, val) in tags {
            head.extend(tag.to_be_bytes());
            head.extend(kind.to_be_bytes());
            head.extend(n.to_be_bytes());
            if val.len() <= 4 {
                head.extend(val);
                head.resize(head.len() + 4 - val.len(), 0);
            } else {
                head.extend(((free + tail.len()) as u32).to_be_bytes());
                tail.extend(val);
                if val.len() % 2 == 1 {
                    tail.push(0);
                }
            }
        }
        head.extend([0; 4]);
        head.extend(tail);
        head
    }
    let stamp = text(&when.format("%Y:%m:%d %H:%M:%S").to_string());
    let first = |sub: usize, gps: usize| {
        let mut tags: Vec<Tag> = vec![
            (0x010F, 2, 6, text("Apple")),
            (0x0110, 2, model.len() as u32 + 1, text(model)),
            (0x8769, 4, 1, (sub as u32).to_be_bytes().to_vec()),
        ];
        if at.is_some() {
            tags.push((0x8825, 4, 1, (gps as u32).to_be_bytes().to_vec()));
        }
        ifd(8, &tags)
    };
    let sub_at = 8 + first(0, 0).len();
    let sub = ifd(sub_at, &[(0x9003, 2, 20, stamp)]);
    let gps_at = sub_at + sub.len();
    let gps = at.map_or(vec![], |(lat, lon)| {
        let side = |neg: bool, a: &str, b: &str| text(if neg { b } else { a });
        ifd(
            gps_at,
            &[(1, 2, 2, side(lat < 0.0, "N", "S")), (2, 5, 3, dms(lat)), (3, 2, 2, side(lon < 0.0, "E", "W")), (4, 5, 3, dms(lon))],
        )
    });
    let body = [b"Exif\0\0MM\0*\0\0\0\x08".as_slice(), &first(sub_at, gps_at), &sub, &gps].concat();
    [&[0xff, 0xe1], ((body.len() + 2) as u16).to_be_bytes().as_slice(), &body].concat()
}

fn stamp(path: &Path, when: NaiveDateTime) -> Result<()> {
    let secs = when.and_local_timezone(chrono::Local).earliest().map(|t| t.timestamp()).unwrap_or(0).max(0) as u64;
    fs::File::options().write(true).open(path)?.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))?;
    Ok(())
}

fn add_exif(path: &Path, model: &str, when: NaiveDateTime, at: Option<(f64, f64)>) -> Result<()> {
    let b = fs::read(path)?;
    fs::write(path, [&b[..2], &exif(model, when, at), &b[2..]].concat())?;
    stamp(path, when)
}

struct Shot {
    path: PathBuf,
    art: Art,
    camera: &'static str,
    when: NaiveDateTime,
    at: Option<(f64, f64)>,
    quality: u8,
}

const HOME: (f64, f64) = (45.5231, -122.6765);

/// A run of photos in one place over a few days.
struct Stay {
    folder: &'static str,
    start: (i32, u32, u32),
    days: i64,
    per_day: i64,
    at: (f64, f64),
    camera: &'static str,
    scenes: &'static [(Scene, usize)],
}

fn shots(main: &Path, travel: &Path, today: NaiveDate) -> Vec<Shot> {
    use Scene::*;
    let stays = [
        Stay { folder: "Photos/2022/San Diego", start: (2022, 11, 10), days: 4, per_day: 6, at: (32.7157, -117.1611), camera: "iPhone 13 Pro", scenes: &[(Sea, 1), (Sea, 0), (City, 1), (Sea, 6), (Dunes, 3)] },
        Stay { folder: "Photos/2023/Iceland", start: (2023, 9, 3), days: 6, per_day: 5, at: (64.1466, -21.9426), camera: "iPhone 13 Pro", scenes: &[(Mountains, 4), (Lake, 5), (Mountains, 2), (Lake, 4), (Sea, 5)] },
        Stay { folder: "Photos/2025/Sydney", start: (2025, 1, 18), days: 5, per_day: 5, at: (-33.8688, 151.2093), camera: "iPhone 15 Pro", scenes: &[(Sea, 0), (City, 3), (Sea, 4), (City, 1), (Sea, 6)] },
        Stay { folder: "Photos/2021", start: (2021, 3, 2), days: 9, per_day: 2, at: HOME, camera: "iPhone 11", scenes: &[(Forest, 0), (Lake, 3), (Forest, 5), (Mountains, 1)] },
        Stay { folder: "Photos/2023/Spring", start: (2023, 4, 8), days: 14, per_day: 2, at: HOME, camera: "iPhone 13 Pro", scenes: &[(Forest, 4), (Lake, 0), (City, 5), (Forest, 3), (Mountains, 0)] },
        Stay { folder: "Photos/2024/Autumn", start: (2024, 10, 5), days: 12, per_day: 3, at: HOME, camera: "iPhone 15 Pro", scenes: &[(Forest, 6), (Mountains, 3), (Lake, 1), (City, 2), (Forest, 1)] },
    ];
    let japan = Stay { folder: "Japan 2024", start: (2024, 4, 2), days: 7, per_day: 6, at: (35.6895, 139.6917), camera: "iPhone 15 Pro", scenes: &[(City, 2), (Mountains, 3), (Lanterns, 0), (Lake, 3), (Forest, 0), (City, 6)] };
    let mut out = Vec::new();
    let mut n = 1200;
    for (root, s) in stays.iter().map(|s| (main, s)).chain([(travel, &japan)]) {
        let first = NaiveDate::from_ymd_opt(s.start.0, s.start.1, s.start.2).unwrap();
        for i in 0..s.days * s.per_day {
            n += 1;
            let (scene, light) = s.scenes[i as usize % s.scenes.len()];
            let hour = 8 + (i % s.per_day) * 11 / s.per_day.max(1);
            let when = first.and_hms_opt(hour as u32, (i * 17 % 60) as u32, (i * 7 % 60) as u32).unwrap() + Duration::days(i / s.per_day);
            let (w, h) = match n % 7 {
                0 | 3 => (1512, 2016),
                5 => (2208, 1242),
                _ => (2016, 1512),
            };
            let spread = if s.at == HOME { 0.03 } else { 0.06 + 0.1 * (i / s.per_day) as f64 };
            let off = |k: i32| (rand(n, k, 5) as f64 - 0.5) * spread;
            out.push(Shot {
                path: root.join(s.folder).join(format!("IMG_{n}.JPG")),
                art: Art { scene, light, seed: n as u32 * 7, shift: 0.0, w, h },
                camera: s.camera,
                when,
                at: Some((s.at.0 + off(1), s.at.1 + off(2))),
                quality: 90,
            });
        }
    }
    // A party: warm lights, minutes apart, and two bursts of nearly the same photo.
    let party = NaiveDate::from_ymd_opt(2024, 6, 15).unwrap().and_hms_opt(20, 5, 0).unwrap();
    for i in 0..14i64 {
        n += 1;
        let burst = match i {
            2..=5 => Some(0),
            9..=11 => Some(1),
            _ => None,
        };
        let seed = burst.map_or(n as u32, |b| 9000 + b);
        let mins = burst.map_or(i * 9, |b| 20 + b as i64 * 60);
        out.push(Shot {
            path: main.join(format!("Photos/2024/Party/IMG_{n}.JPG")),
            art: Art { scene: Lanterns, light: 0, seed, shift: if burst.is_some() { i as f32 * 0.0012 } else { 0.0 }, w: 2016, h: 1512 },
            camera: "iPhone 15 Pro",
            when: party + Duration::minutes(mins) + Duration::seconds(i),
            at: Some(HOME),
            quality: if burst.is_some() { 80 + i as u8 } else { 90 },
        });
    }
    // The same sunset a few times over, as people do.
    for i in 0..4i64 {
        n += 1;
        out.push(Shot {
            path: main.join(format!("Photos/2023/Sunset/IMG_{n}.JPG")),
            art: Art { scene: Sea, light: 1, seed: 4242, shift: i as f32 * 0.0015, w: 2016, h: 1512 },
            camera: "iPhone 13 Pro",
            when: NaiveDate::from_ymd_opt(2023, 8, 12).unwrap().and_hms_opt(20, 31, i as u32 * 3).unwrap(),
            at: Some((45.8918, -123.9615)),
            quality: 88 + i as u8,
        });
    }
    // This day in earlier years.
    for back in 1..5 {
        for i in 0..3u32 {
            n += 1;
            let year = today.year() - back;
            let day = NaiveDate::from_ymd_opt(year, today.month(), today.day()).unwrap_or(NaiveDate::from_ymd_opt(year, 2, 28).unwrap());
            out.push(Shot {
                path: main.join(format!("Photos/{year}/IMG_{n}.JPG")),
                art: Art { scene: [Mountains, City, Lake][i as usize], light: (back as usize + i as usize) % 7, seed: n as u32, shift: 0.0, w: 2016, h: 1512 },
                camera: if back > 2 { "iPhone 13 Pro" } else { "iPhone 15 Pro" },
                when: day.and_hms_opt(10 + i * 4, 12, 0).unwrap(),
                at: Some(HOME),
                quality: 90,
            });
        }
    }
    // Saved pictures: no camera, no place.
    for i in 0..6i64 {
        out.push(Shot {
            path: main.join(format!("Downloads/wallpaper-{}.jpg", i + 1)),
            art: Art { scene: [Dunes, Mountains, Lake][i as usize % 3], light: i as usize, seed: 700 + i as u32, shift: 0.0, w: 2400, h: 1350 },
            camera: "",
            when: NaiveDate::from_ymd_opt(2022, 2, 3).unwrap().and_hms_opt(12, 0, 0).unwrap() + Duration::days(i * 40),
            at: None,
            quality: 92,
        });
    }
    out
}

fn ff(args: &[&std::ffi::OsStr]) -> bool {
    Command::new(ffmpeg_bin()).args(["-v", "error", "-y"]).args(args).status().is_ok_and(|s| s.success())
}

/// A slow zoom over a still. Skipped when ffmpeg isn't installed.
fn film(still: &Path, to: &Path, secs: u32, shot: &Shot) -> Result<()> {
    let filter = format!("scale=1600:-2,zoompan=z='1+0.0015*on':d={}:s=1280x960:fps=30", secs * 30);
    let secs = secs.to_string();
    let (lat, lon) = shot.at.unwrap_or(HOME);
    let place = format!("com.apple.quicktime.location.ISO6709={lat:+08.4}{lon:+09.4}+010.000/");
    let model = format!("com.apple.quicktime.model={}", shot.camera);
    let date = format!("com.apple.quicktime.creationdate={}-0700", shot.when.format("%Y-%m-%dT%H:%M:%S"));
    let args: Vec<&std::ffi::OsStr> = vec![
        "-i".as_ref(), still.as_os_str(), "-vf".as_ref(), filter.as_ref(), "-t".as_ref(), secs.as_ref(),
        "-c:v".as_ref(), "h264".as_ref(), "-pix_fmt".as_ref(), "yuv420p".as_ref(), "-movflags".as_ref(), "use_metadata_tags+faststart".as_ref(),
        "-metadata".as_ref(), place.as_ref(), "-metadata".as_ref(), model.as_ref(), "-metadata".as_ref(), date.as_ref(),
        to.as_os_str(),
    ];
    if ff(&args) {
        stamp(to, shot.when)?;
    }
    Ok(())
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to.parent().unwrap_or(to))?;
    fs::copy(from, to)?;
    let t = fs::metadata(from)?.modified()?;
    fs::File::options().write(true).open(to)?.set_modified(t)?;
    Ok(())
}

/// Draw the pretend drives under `dir`, unless they are there already.
pub fn build(dir: &Path) -> Result<[(PathBuf, &'static str); 3]> {
    let (main, old, travel) = (dir.join("Main library"), dir.join("Old Seagate"), dir.join("Travel SSD"));
    let out = [(main.clone(), "Main library"), (old.clone(), "Old Seagate"), (travel.clone(), "Travel SSD")];
    if dir.join("ready").exists() {
        return Ok(out);
    }
    for (p, _) in &out {
        let _ = fs::remove_dir_all(p);
        fs::create_dir_all(p)?;
    }
    let all = shots(&main, &travel, chrono::Local::now().date_naive());
    all.par_iter().try_for_each(|s| -> Result<()> {
        fs::create_dir_all(s.path.parent().unwrap_or(&main))?;
        write_jpeg(&s.path, &paint(&s.art), s.quality)?;
        if s.camera.is_empty() {
            stamp(&s.path, s.when)
        } else {
            add_exif(&s.path, s.camera, s.when, s.at)
        }
    })?;
    (0..9u32).into_par_iter().try_for_each(|i| -> Result<()> {
        let path = main.join(format!("Photos/Screenshots/IMG_{}.PNG", 4100 + i));
        fs::create_dir_all(path.parent().unwrap_or(&main))?;
        let img = screenshot(i + 1);
        image::save_buffer(&path, &img.pixels, img.width, img.height, image::ExtendedColorType::Rgb8)
            .map_err(|e| crate::error::Error::msg(e.to_string()))?;
        let day = NaiveDate::from_ymd_opt(2023, 11, 5).unwrap().and_hms_opt(9, i, 0).unwrap();
        stamp(&path, day + Duration::days(i as i64 * 23))
    })?;
    // Live photos and videos.
    let pick = |folder: &'static str| all.iter().filter(move |s| s.path.to_string_lossy().contains(folder));
    for s in pick("Iceland").step_by(6).take(3).chain(pick("Japan").step_by(9).take(3)) {
        film(&s.path, &s.path.with_extension("MOV"), 2, s)?;
    }
    for (i, s) in pick("Sydney").step_by(7).chain(pick("San Diego").step_by(11)).take(5).enumerate() {
        let video = s.path.with_file_name(format!("IMG_{}.MOV", 5200 + i));
        film(&s.path, &video, 9 + i as u32, s)?;
        // Some were sent to someone, which made them smaller.
        if i < 2 && video.is_file() {
            let sent = old.join(format!("WhatsApp Video/VID-WA{:04}.mp4", 31 + i));
            fs::create_dir_all(sent.parent().unwrap_or(&old))?;
            if ff(&["-i".as_ref(), video.as_os_str(), "-vf".as_ref(), "scale=640:-2".as_ref(), "-map_metadata".as_ref(), "-1".as_ref(), sent.as_os_str()]) {
                stamp(&sent, s.when + Duration::days(1))?;
            }
        }
    }
    // An old phone backup that repeats most of two folders, a second copy of half of Japan, and a
    // few pictures saved twice.
    for s in pick("San Diego").chain(pick("Photos/2021")) {
        copy(&s.path, &old.join("iPhone Backup 2022/DCIM/100APPLE").join(s.path.file_name().unwrap_or_default()))?;
    }
    for s in pick("Japan").take(20) {
        copy(&s.path, &main.join("Photos/2024/Japan").join(s.path.file_name().unwrap_or_default()))?;
    }
    for s in pick("wallpaper").take(3) {
        copy(&s.path, &old.join("Misc").join(s.path.file_name().unwrap_or_default()))?;
    }
    portraits(&main.join("Photos/People"))?;
    together(&main.join("Photos/People"))?;
    // Real photos from the repository, when it is there, so search by content can be tried.
    let media = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../photocleanup/sample_media");
    for (name, as_name, day, at) in [
        ("boarding_pass.jpg", "IMG_6001.JPG", (2022, 11, 10), (32.7338, -117.1933)),
        ("beach_sunset_child.jpg", "IMG_6002.JPG", (2023, 8, 12), (45.8918, -123.9615)),
        ("golden_dog.jpg", "IMG_6003.JPG", (2023, 4, 11), HOME),
        ("red_apple.jpg", "IMG_6004.JPG", (2024, 10, 9), HOME),
    ] {
        if media.join(name).is_file() {
            let to = main.join("Photos/Favorites").join(as_name);
            copy(&media.join(name), &to)?;
            let when = NaiveDate::from_ymd_opt(day.0, day.1, day.2).unwrap().and_hms_opt(7, 40, 0).unwrap();
            add_exif(&to, "iPhone 13 Pro", when, Some(at))?;
        }
    }
    fs::write(dir.join("ready"), now())?;
    Ok(out)
}

/// Made-up people, so that naming them can be tried. See NOTICE.txt beside them.
const PEOPLE: [(&str, [&[u8]; 5]); 4] = {
    macro_rules! five {
        ($name:literal) => {
            ($name, [
                include_bytes!(concat!("../data/people/", $name, "-1.jpg")),
                include_bytes!(concat!("../data/people/", $name, "-2.jpg")),
                include_bytes!(concat!("../data/people/", $name, "-3.jpg")),
                include_bytes!(concat!("../data/people/", $name, "-4.jpg")),
                include_bytes!(concat!("../data/people/", $name, "-5.jpg")),
            ])
        };
    }
    [five!("anna"), five!("omar"), five!("lena"), five!("theo")]
};

/// Each of them on five days of their own.
fn portraits(to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for (n, (_, photos)) in PEOPLE.iter().enumerate() {
        for (i, photo) in photos.iter().enumerate() {
            let at = to.join(format!("IMG_{}.JPG", 7001 + i * PEOPLE.len() + n));
            fs::write(&at, photo)?;
            let day = NaiveDate::from_ymd_opt(2024, 1 + 2 * i as u32, 3 + 5 * n as u32).unwrap();
            add_exif(&at, "iPhone 13 Pro", day.and_hms_opt(11 + n as u32, 5 * i as u32, 0).unwrap(), Some(HOME))?;
        }
    }
    Ok(())
}

/// Three shots of three people, and someone blinks in two of them.
const TOGETHER: [&[u8]; 3] = [
    include_bytes!("../data/together/together-1.jpg"),
    include_bytes!("../data/together/together-2.jpg"),
    include_bytes!("../data/together/together-3.jpg"),
];

fn together(to: &Path) -> Result<()> {
    for (i, photo) in TOGETHER.iter().enumerate() {
        let at = to.join(format!("IMG_{}.JPG", 7051 + i));
        fs::write(&at, photo)?;
        let day = NaiveDate::from_ymd_opt(2024, 8, 17).unwrap();
        add_exif(&at, "iPhone 13 Pro", day.and_hms_opt(16, 20, 4 + 2 * i as u32).unwrap(), Some(HOME))?;
    }
    Ok(())
}

/// A pretend iPhone: a trip that is on the drives already, a few photos that were converted on the
/// way to them, and new ones that are nowhere else.
pub fn phone(dir: &Path) -> Result<FolderPhone> {
    let root = dir.join("phone");
    let phone = FolderPhone::new(&root);
    if root.join("ready").exists() {
        return Ok(phone);
    }
    let _ = fs::remove_dir_all(&root);
    let drives = dir.join("drives");
    let now = chrono::Local::now().naive_local();
    let all = shots(&drives.join("Main library"), &drives.join("Travel SSD"), now.date());
    let (old, new) = (root.join("100APPLE"), root.join("101APPLE"));
    fs::create_dir_all(&old)?;
    fs::create_dir_all(&new)?;
    for s in all.iter().filter(|s| s.path.to_string_lossy().contains("Iceland")) {
        for path in [s.path.clone(), s.path.with_extension("MOV")].iter().filter(|p| p.is_file()) {
            copy(path, &old.join(path.file_name().unwrap_or_default()))?;
        }
    }
    for s in all.iter().filter(|s| s.path.to_string_lossy().contains("Sydney")).take(8) {
        let to = old.join(s.path.file_name().unwrap_or_default());
        write_jpeg(&to, &paint(&s.art), 96)?;
        add_exif(&to, s.camera, s.when, s.at)?;
    }
    let scenes = [(Scene::Lake, 1), (Scene::City, 4), (Scene::Forest, 2), (Scene::Sea, 3), (Scene::Mountains, 5)];
    (0..34i32).into_par_iter().try_for_each(|i| -> Result<()> {
        let (scene, light) = scenes[i as usize % scenes.len()];
        let (w, h) = if i % 3 == 0 { (1512, 2016) } else { (2016, 1512) };
        let s = Shot {
            path: new.join(format!("IMG_{}.JPG", 7301 + i)),
            art: Art { scene, light, seed: 31_000 + i as u32 * 7, shift: 0.0, w, h },
            camera: "iPhone 15 Pro",
            when: now - Duration::minutes(90 + i64::from(i) * 430),
            at: Some(HOME),
            quality: 90,
        };
        write_jpeg(&s.path, &paint(&s.art), s.quality)?;
        add_exif(&s.path, s.camera, s.when, s.at)?;
        match i % 12 {
            1 => film(&s.path, &s.path.with_extension("MOV"), 2, &s),
            7 => film(&s.path, &new.join(format!("IMG_{}.MOV", 7401 + i)), 11, &s),
            _ => Ok(()),
        }
    })?;
    fs::write(root.join("ready"), crate::db::now())?;
    Ok(phone)
}

/// A sample library kept entirely inside `dir`.
pub fn open_sample(dir: &Path) -> Result<Engine> {
    let drives = build(&dir.join("drives"))?;
    let engine = Engine::open_with(dir.join("library"), true)?;
    if engine.drive_list()?.is_empty() {
        for (path, name) in &drives {
            let id = engine.add_drive(path, Some(name))?["id"].as_i64().unwrap_or(0);
            engine.scan(id)?;
        }
    }
    // Drawn while the library is already open, and then it is "plugged in".
    let (later, dir) = (engine.clone(), dir.to_path_buf());
    std::thread::spawn(move || {
        if let Ok(phone) = phone(&dir) {
            later.pretend_phone(phone);
        }
    });
    Ok(engine)
}
