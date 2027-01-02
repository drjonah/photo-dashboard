//! Read camera, dates, GPS and screenshot flags the same way the Python app does.

use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

pub const META: i64 = 2;

const SCREENS: &[(u32, u32)] = &[
    (640, 960), (640, 1136), (750, 1334), (828, 1792), (1080, 1920), (1125, 2436),
    (1242, 2208), (1242, 2688), (1080, 2340), (1170, 2532), (1284, 2778), (1179, 2556),
    (1290, 2796), (1206, 2622), (1320, 2868), (1260, 2736), (768, 1024), (1536, 2048),
    (1620, 2160), (1640, 2360), (1668, 2224), (1668, 2388), (2048, 2732), (1488, 2266),
];

fn shot_name() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)screen[ _-]?shot|screen[ _-]?recording|^rpreplay").unwrap())
}

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub duration: Option<f64>,
    pub taken: Option<String>,
    pub shot: bool,
    pub camera: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

pub fn info(path: &Path, ext: &str, mtime_ns: i64) -> Info {
    let mut d = if ext == ".aae" {
        Info::default()
    } else if matches!(ext, ".mov" | ".mp4" | ".m4v") {
        video_info(path)
    } else {
        photo_info(path, ext)
    };
    if d.taken.is_none() {
        d.taken = Some(mtime_iso(mtime_ns));
    }
    d
}

fn mtime_iso(mtime_ns: i64) -> String {
    let secs = mtime_ns / 1_000_000_000;
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|t| t.naive_local().format("%Y-%m-%dT%H:%M:%S").to_string())
        .unwrap_or_else(|| "1970-01-01T00:00:00".into())
}

fn photo_info(path: &Path, ext: &str) -> Info {
    let Ok(mut f) = std::fs::File::open(path) else { return Info::default() };
    use std::io::Read;
    let mut b = vec![0u8; 256 * 1024];
    let n = f.read(&mut b).unwrap_or(0);
    b.truncate(n);
    let mut w = None;
    let mut h = None;
    let tiff;
    if b.starts_with(b"\x89PNG\r\n\x1a\n") && b.len() >= 24 {
        w = Some(u32::from_be_bytes(b[16..20].try_into().unwrap()) as i64);
        h = Some(u32::from_be_bytes(b[20..24].try_into().unwrap()) as i64);
        tiff = find_slice(&b, b"eXIf").map(|k| b[k + 4..].to_vec()).unwrap_or_default();
    } else {
        let mut m = find_exif(&b);
        if m.is_none() && matches!(ext, ".heic" | ".heif") {
            let mut extra = vec![0u8; 4 * 1024 * 1024];
            let n = f.read(&mut extra).unwrap_or(0);
            extra.truncate(n);
            b.extend(extra);
            m = find_exif(&b);
        }
        tiff = m.map(|at| b[at..std::cmp::min(b.len(), at + 65536)].to_vec()).unwrap_or_default();
        if b.starts_with(&[0xff, 0xd8]) {
            if let Some((ww, hh)) = jpeg_size(&b) {
                w = Some(ww as i64);
                h = Some(hh as i64);
            }
        } else {
            let mut dims = Vec::new();
            let mut i = 0;
            while let Some(p) = find_from(&b, b"ispe", i) {
                if p + 16 <= b.len() {
                    let ww = u32::from_be_bytes(b[p + 8..p + 12].try_into().unwrap());
                    let hh = u32::from_be_bytes(b[p + 12..p + 16].try_into().unwrap());
                    dims.push((ww, hh));
                }
                i = p + 4;
            }
            if let Some((ww, hh)) = dims.into_iter().max_by_key(|d| d.0 as u64 * d.1 as u64) {
                w = Some(ww as i64);
                h = Some(hh as i64);
            }
        }
    }
    let ex = tiff_tags(&tiff);
    let tagged = ex.user_comment.to_lowercase().contains("screenshot")
        || (find_slice(&b, b"<exif:UserComment>").is_some() && find_slice(&b, b"Screenshot").is_some());
    let screen = match (w, h) {
        (Some(ww), Some(hh)) => {
            let pair = if ww < hh { (ww as u32, hh as u32) } else { (hh as u32, ww as u32) };
            SCREENS.contains(&pair)
        }
        _ => false,
    };
    let jpeg = matches!(ext, ".jpg" | ".jpeg");
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let shot = shot_name().is_match(name)
        || tagged
        || (screen
            && ex.make.is_none()
            && !(jpeg && ex.model.is_some())
            && (ext == ".png" || ex.datetime_original.is_none())
            && matches!(ext, ".png" | ".heic" | ".jpg" | ".jpeg"));
    let (lat, lon) = place(ex.lat, ex.lon);
    Info {
        width: w,
        height: h,
        duration: None,
        taken: ex.datetime_original.clone().or(ex.datetime.clone()),
        shot,
        camera: ex.model.clone().or(ex.make.clone()),
        lat,
        lon,
    }
}

fn video_info(path: &Path) -> Info {
    let mut out = Info::default();
    let ffprobe = crate::media::ffprobe_bin();
    let Ok(r) = std::process::Command::new(ffprobe)
        .args([
            "-v", "error", "-show_entries",
            "format=duration:format_tags:stream=codec_type,width,height",
            "-of", "json",
        ])
        .arg(path)
        .output()
    else {
        return out;
    };
    let d: serde_json::Value = serde_json::from_slice(&r.stdout).unwrap_or(serde_json::json!({}));
    if let Some(streams) = d.get("streams").and_then(|s| s.as_array()) {
        for s in streams {
            if s.get("codec_type").and_then(|v| v.as_str()) == Some("video") {
                if let Some(w) = s.get("width").and_then(|v| v.as_i64()) {
                    out.width = Some(w);
                    out.height = s.get("height").and_then(|v| v.as_i64());
                    break;
                }
            }
        }
    }
    if let Some(dur) = d.pointer("/format/duration").and_then(|v| v.as_str()).and_then(|s| s.parse().ok()) {
        out.duration = Some(dur);
    }
    let tags = d.pointer("/format/tags").cloned().unwrap_or(serde_json::json!({}));
    let tag = |k: &str| {
        tags.as_object().and_then(|m| {
            m.iter()
                .find(|(kk, _)| kk.eq_ignore_ascii_case(k))
                .and_then(|(_, v)| v.as_str().map(|s| s.to_string()))
        })
    };
    out.camera = tag("com.apple.quicktime.model").or_else(|| tag("model"));
    let where_ = tag("com.apple.quicktime.location.iso6709").or_else(|| tag("location")).unwrap_or_default();
    if let Some(caps) = Regex::new(r"([+-]\d+(?:\.\d+)?)([+-]\d+(?:\.\d+)?)").unwrap().captures(&where_) {
        let lat: f64 = caps[1].parse().unwrap_or(0.0);
        let lon: f64 = caps[2].parse().unwrap_or(0.0);
        let p = place(Some(lat), Some(lon));
        out.lat = p.0;
        out.lon = p.1;
    }
    if let Some(when) = tag("com.apple.quicktime.creationdate").or_else(|| tag("creation_time")) {
        if !when.starts_with("1904") && !when.starts_with("1970") {
            out.taken = Some(when.chars().take(19).collect());
        }
    }
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    out.shot = shot_name().is_match(name) || tags.to_string().to_lowercase().contains("replaykit");
    out
}

fn place(lat: Option<f64>, lon: Option<f64>) -> (Option<f64>, Option<f64>) {
    match (lat, lon) {
        (Some(lat), Some(lon))
            if lat.abs() <= 90.0 && lon.abs() <= 180.0 && !(lat == 0.0 && lon == 0.0) =>
        {
            (Some((lat * 1e6).round() / 1e6), Some((lon * 1e6).round() / 1e6))
        }
        _ => (None, None),
    }
}

fn find_exif(b: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i + 10 < b.len() {
        if let Some(p) = find_from(b, b"Exif\0\0", i) {
            let rest = &b[p + 6..];
            if rest.starts_with(b"II*\0") || rest.starts_with(b"MM\0*") {
                return Some(p + 6);
            }
            i = p + 6;
        } else {
            break;
        }
    }
    None
}

fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    while i + 9 < b.len() && b[i] == 0xff {
        let m = b[i + 1];
        if matches!(m, 0xc0 | 0xc1 | 0xc2) {
            let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
            let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
            return Some((w, h));
        }
        if i + 4 > b.len() {
            break;
        }
        let ln = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        i += 2 + ln;
    }
    None
}

#[derive(Default)]
struct Tags {
    make: Option<String>,
    model: Option<String>,
    datetime: Option<String>,
    datetime_original: Option<String>,
    user_comment: String,
    lat: Option<f64>,
    lon: Option<f64>,
}

fn tiff_tags(b: &[u8]) -> Tags {
    let mut out = Tags::default();
    if b.len() < 8 {
        return out;
    }
    let le = &b[..2] == b"II";
    let u16_at = |off: usize| -> Option<u16> {
        let s = b.get(off..off + 2)?;
        Some(if le {
            u16::from_le_bytes(s.try_into().ok()?)
        } else {
            u16::from_be_bytes(s.try_into().ok()?)
        })
    };
    let u32_at = |off: usize| -> Option<u32> {
        let s = b.get(off..off + 4)?;
        Some(if le {
            u32::from_le_bytes(s.try_into().ok()?)
        } else {
            u32::from_be_bytes(s.try_into().ok()?)
        })
    };
    let ifd0 = u32_at(4).unwrap_or(0) as usize;
    parse_ifd(b, ifd0, 0, le, &u16_at, &u32_at, &mut out);
    if let (Some(lat), Some(ns)) = (out.lat, ()) {
        let _ = ns;
        let _ = lat;
    }
    out
}

fn parse_ifd(
    b: &[u8],
    off: usize,
    depth: u8,
    le: bool,
    u16_at: &dyn Fn(usize) -> Option<u16>,
    u32_at: &dyn Fn(usize) -> Option<u32>,
    out: &mut Tags,
) {
    let Some(n) = u16_at(off) else { return };
    for i in 0..n as usize {
        let p = off + 2 + i * 12;
        let Some(tag) = u16_at(p) else { continue };
        let Some(typ) = u16_at(p + 2) else { continue };
        let Some(count) = u32_at(p + 4) else { continue };
        let sizes = match typ {
            1 | 2 | 7 => 1,
            3 => 2,
            4 | 9 => 4,
            5 | 10 => 8,
            _ => 1,
        };
        let ln = sizes * count as usize;
        let at = if ln <= 4 { p + 8 } else { u32_at(p + 8).unwrap_or(0) as usize };
        if depth == 2 {
            if tag == 1 || tag == 3 {
                let ch = b.get(at).copied().unwrap_or(b'N') as char;
                if tag == 1 && ch.eq_ignore_ascii_case(&'S') {
                    if let Some(v) = out.lat {
                        out.lat = Some(-v.abs());
                    }
                }
                if tag == 3 && ch.eq_ignore_ascii_case(&'W') {
                    if let Some(v) = out.lon {
                        out.lon = Some(-v.abs());
                    }
                }
            } else if (tag == 2 || tag == 4) && typ == 5 && count == 3 {
                if let Some(v) = dms(b, at, le) {
                    if tag == 2 {
                        out.lat = Some(v);
                    } else {
                        out.lon = Some(v);
                    }
                }
            }
        } else if tag == 0x8825 && depth == 0 {
            if let Some(gps) = u32_at(p + 8) {
                parse_ifd(b, gps as usize, 2, le, u16_at, u32_at, out);
            }
        } else if tag == 0x8769 && depth == 0 {
            if let Some(exif) = u32_at(p + 8) {
                parse_ifd(b, exif as usize, 1, le, u16_at, u32_at, out);
            }
        } else if matches!(tag, 0x010F | 0x0110 | 0x0132 | 0x9003 | 0x9286) {
            let end = (at + ln.min(200)).min(b.len());
            if at < b.len() {
                let s = String::from_utf8_lossy(&b[at..end])
                    .replace('\0', "")
                    .trim()
                    .to_string();
                match tag {
                    0x010F => out.make = Some(s),
                    0x0110 => out.model = Some(s),
                    0x0132 => out.datetime = exif_date(&s),
                    0x9003 => out.datetime_original = exif_date(&s),
                    0x9286 => out.user_comment = s,
                    _ => {}
                }
            }
        }
    }
}

fn dms(b: &[u8], at: usize, le: bool) -> Option<f64> {
    let mut vals = [0f64; 3];
    for i in 0..3 {
        let o = at + i * 8;
        let num = read_u32(b, o, le)? as f64;
        let den = read_u32(b, o + 4, le)? as f64;
        vals[i] = if den == 0.0 { 0.0 } else { num / den };
    }
    Some(vals[0] + vals[1] / 60.0 + vals[2] / 3600.0)
}

fn read_u32(b: &[u8], off: usize, le: bool) -> Option<u32> {
    let s = b.get(off..off + 4)?;
    Some(if le {
        u32::from_le_bytes(s.try_into().ok()?)
    } else {
        u32::from_be_bytes(s.try_into().ok()?)
    })
}

fn exif_date(s: &str) -> Option<String> {
    let t = s.get(..19)?;
    chrono::NaiveDateTime::parse_from_str(t, "%Y:%m:%d %H:%M:%S")
        .ok()
        .map(|d| d.format("%Y-%m-%dT%H:%M:%S").to_string())
}

fn find_slice(b: &[u8], pat: &[u8]) -> Option<usize> {
    find_from(b, pat, 0)
}

fn find_from(b: &[u8], pat: &[u8], start: usize) -> Option<usize> {
    b[start..].windows(pat.len()).position(|w| w == pat).map(|i| i + start)
}
