//! Read camera, dates, GPS and screenshot flags the same way the Python app does.

use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

/// Raise when more details are read, so a rescan fills them in for known files.
/// 3: GPS hemisphere, local file times, rotated sizes, RAW and native video details.
/// 4: whether the date is a guess, and dates in XMP.
pub const META: i64 = 4;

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
    /// Set when `taken` is a guess. See `dates`.
    pub dated: Option<&'static str>,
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
        d.dated = Some(crate::dates::FILE); // a better guess follows once its copies are known
    }
    d
}

fn mtime_iso(mtime_ns: i64) -> String {
    local_iso(mtime_ns.div_euclid(1_000_000_000)).unwrap_or_else(|| "1970-01-01T00:00:00".into())
}

/// Seconds since 1970 as local wall-clock time, the way cameras write it.
pub fn local_iso(secs: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%dT%H:%M:%S").to_string())
}

fn photo_info(path: &Path, ext: &str) -> Info {
    let Ok(mut f) = std::fs::File::open(path) else { return Info::default() };
    let mut b = read_up_to(&mut f, 256 * 1024);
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
            b.extend(read_up_to(&mut f, 4 * 1024 * 1024));
            m = find_exif(&b);
        }
        tiff = if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") {
            b.clone() // most RAW formats are TIFF files themselves
        } else {
            m.map(|at| b[at..std::cmp::min(b.len(), at + 65536)].to_vec()).unwrap_or_default()
        };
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
    let (lat, lon) = place(ex.lat.map(|v| if ex.south { -v } else { v }), ex.lon.map(|v| if ex.west { -v } else { v }));
    // JPEG and PNG sizes are read above. For the rest the system decoder knows best,
    // and it already accounts for a picture that is stored on its side.
    let shown = if jpeg || ext == ".png" { None } else { crate::decode::shown_size(path) };
    if let Some((ww, hh)) = shown {
        (w, h) = (Some(ww), Some(hh));
    } else if ex.orientation >= 5 {
        (w, h) = (h, w);
    }
    Info {
        width: w,
        height: h,
        duration: None,
        taken: ex.datetime_original.clone().or(ex.digitized.clone()).or_else(|| xmp_date(&b)).or(ex.datetime.clone()),
        dated: None,
        shot,
        camera: ex.model.clone().or(ex.make.clone()),
        lat,
        lon,
    }
}

fn video_info(path: &Path) -> Info {
    let v = crate::mp4::read(path).unwrap_or_default();
    let (lat, lon) = v.place.map(|(a, b)| place(Some(a), Some(b))).unwrap_or((None, None));
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    Info {
        width: v.width,
        height: v.height,
        duration: v.duration,
        taken: v.taken,
        dated: None,
        shot: shot_name().is_match(name) || v.replaykit,
        camera: v.model,
        lat,
        lon,
    }
}

fn read_up_to(f: &mut std::fs::File, n: u64) -> Vec<u8> {
    use std::io::Read;
    let mut b = Vec::new();
    let _ = f.take(n).read_to_end(&mut b);
    b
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
    digitized: Option<String>,
    user_comment: String,
    lat: Option<f64>,
    lon: Option<f64>,
    south: bool,
    west: bool,
    orientation: u16,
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
        let ln = (count as usize).saturating_mul(sizes);
        let at = if ln <= 4 { p + 8 } else { u32_at(p + 8).unwrap_or(0) as usize };
        if depth == 2 {
            // The hemisphere comes before the number it applies to, so keep both
            // and put them together once the whole block has been read.
            if tag == 1 {
                out.south = matches!(b.get(at), Some(b'S' | b's'));
            } else if tag == 3 {
                out.west = matches!(b.get(at), Some(b'W' | b'w'));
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
        } else if tag == 0x0112 && depth == 0 {
            out.orientation = u16_at(p + 8).unwrap_or(1);
        } else if matches!(tag, 0x010F | 0x0110 | 0x0132 | 0x9003 | 0x9004 | 0x9286) {
            let end = at.saturating_add(ln.min(200)).min(b.len());
            if at < b.len() {
                let s = String::from_utf8_lossy(&b[at..end])
                    .replace('\0', "")
                    .trim()
                    .to_string();
                if s.is_empty() {
                    continue;
                }
                match tag {
                    0x010F => out.make = Some(s),
                    0x0110 => out.model = Some(s),
                    0x0132 => out.datetime = exif_date(&s),
                    0x9003 => out.datetime_original = exif_date(&s),
                    0x9004 => out.digitized = exif_date(&s),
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

/// Apps that drop the EXIF block often leave the date in XMP, as an element or an attribute.
fn xmp_date(b: &[u8]) -> Option<String> {
    ["exif:DateTimeOriginal", "photoshop:DateCreated"].iter().find_map(|key| {
        let rest = &b[find_slice(b, key.as_bytes())? + key.len()..];
        let skip = if rest.starts_with(b">") { 1 } else { 2 };
        let text = std::str::from_utf8(rest.get(skip..skip + 19)?).ok()?;
        chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").ok().map(|_| text.to_string())
    })
}

fn find_slice(b: &[u8], pat: &[u8]) -> Option<usize> {
    memchr::memmem::find(b, pat)
}

fn find_from(b: &[u8], pat: &[u8], start: usize) -> Option<usize> {
    memchr::memmem::find(b.get(start..)?, pat).map(|i| i + start)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small EXIF block as an iPhone writes it: hemisphere first, then the degrees.
    fn exif(lat: (u8, [u32; 3]), lon: (u8, [u32; 3]), orientation: u16) -> Vec<u8> {
        let mut t = b"MM\0*\0\0\0\x08".to_vec();
        let be = |v: u32| v.to_be_bytes();
        let entry = |tag: u16, typ: u16, n: u32, val: [u8; 4]| {
            let mut e = tag.to_be_bytes().to_vec();
            e.extend(typ.to_be_bytes());
            e.extend(be(n));
            e.extend(val);
            e
        };
        let gps_at = 8 + 2 + 2 * 12 + 4;
        t.extend(2u16.to_be_bytes());
        t.extend(entry(0x0112, 3, 1, [(orientation >> 8) as u8, orientation as u8, 0, 0]));
        t.extend(entry(0x8825, 4, 1, be(gps_at)));
        t.extend(be(0));
        let vals = gps_at + 2 + 4 * 12 + 4;
        t.extend(4u16.to_be_bytes());
        t.extend(entry(1, 2, 2, [lat.0, 0, 0, 0]));
        t.extend(entry(2, 5, 3, be(vals)));
        t.extend(entry(3, 2, 2, [lon.0, 0, 0, 0]));
        t.extend(entry(4, 5, 3, be(vals + 24)));
        t.extend(be(0));
        for v in lat.1.into_iter().chain(lon.1) {
            t.extend(be(v));
            t.extend(be(1));
        }
        t
    }

    #[test]
    fn west_and_south_are_negative() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.jpg");
        let write = |tiff: Vec<u8>| {
            let mut b = vec![0xff, 0xd8, 0xff, 0xe1];
            b.extend(((tiff.len() + 8) as u16).to_be_bytes());
            b.extend(b"Exif\0\0");
            b.extend(tiff);
            // SOF0 with a 4000 x 3000 picture
            b.extend([0xff, 0xc0, 0, 17, 8, 0x0b, 0xb8, 0x0f, 0xa0, 3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
            std::fs::write(&p, b).unwrap();
            info(&p, ".jpg", 0)
        };
        let san_diego = write(exif((b'N', [32, 42, 56]), (b'W', [117, 9, 53]), 1));
        assert_eq!((san_diego.lat, san_diego.lon), (Some(32.715556), Some(-117.164722)));
        assert_eq!((san_diego.width, san_diego.height), (Some(4000), Some(3000)));
        let sydney = write(exif((b'S', [33, 52, 0]), (b'E', [151, 12, 0]), 6));
        assert!(sydney.lat.unwrap() < 0.0 && sydney.lon.unwrap() > 0.0);
        assert_eq!((sydney.width, sydney.height), (Some(3000), Some(4000)), "portrait photos are tall");
    }

    #[test]
    fn broken_blocks_do_not_panic() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.jpg");
        let good = exif((b'N', [1, 2, 3]), (b'W', [4, 5, 6]), 1);
        for cut in 0..good.len() {
            let mut b = vec![0xff, 0xd8];
            b.extend(b"Exif\0\0");
            b.extend(&good[..cut]);
            std::fs::write(&p, &b).unwrap();
            info(&p, ".jpg", 0);
            let mut noisy = good.clone();
            noisy[cut] = 0xff;
            std::fs::write(&p, [&b"\xff\xd8Exif\0\0"[..], &noisy].concat()).unwrap();
            info(&p, ".jpg", 0);
        }
    }
}
