//! Length, size, date, place and camera from MOV and MP4 files, read straight from the
//! file's own index. No helper program is needed and only the index is read.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Index blocks are normally well under a few MB. Anything past this is not one.
const MAX_MOOV: u64 = 64 * 1024 * 1024;
/// Seconds from 1904, where QuickTime starts counting, to 1970.
const EPOCH_1904: i64 = 2_082_844_800;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Video {
    pub duration: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub taken: Option<String>,
    pub place: Option<(f64, f64)>,
    pub model: Option<String>,
    pub replaykit: bool,
}

pub fn read(path: &Path) -> Option<Video> {
    let mut f = File::open(path).ok()?;
    let end = f.metadata().ok()?.len();
    let mut at = 0u64;
    while at + 8 <= end {
        let mut head = [0u8; 16];
        f.seek(SeekFrom::Start(at)).ok()?;
        f.read_exact(&mut head[..8]).ok()?;
        let mut size = u32::from_be_bytes(head[..4].try_into().unwrap()) as u64;
        let mut skip = 8;
        if size == 1 {
            f.read_exact(&mut head[8..]).ok()?;
            size = u64::from_be_bytes(head[8..].try_into().unwrap());
            skip = 16;
        } else if size == 0 {
            size = end - at;
        }
        if size < skip {
            return None;
        }
        if &head[4..8] == b"moov" {
            if size > MAX_MOOV {
                return None;
            }
            let mut b = Vec::new();
            f.take(size - skip).read_to_end(&mut b).ok()?;
            return Some(moov(&b));
        }
        at = at.checked_add(size)?;
    }
    None
}

/// The boxes directly inside `b`.
fn boxes(b: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        let head = b.get(at..at.checked_add(8)?)?;
        let mut size = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
        let mut skip = 8;
        if size == 1 {
            size = usize::try_from(u64::from_be_bytes(b.get(at + 8..at + 16)?.try_into().unwrap())).ok()?;
            skip = 16;
        } else if size == 0 {
            size = b.len() - at;
        }
        if size < skip {
            return None;
        }
        let body = b.get(at + skip..at.checked_add(size)?)?;
        let name = head[4..8].try_into().unwrap();
        at += size;
        Some((name, body))
    })
}

fn child<'a>(b: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(b).find(|(n, _)| n == name).map(|(_, b)| b)
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

fn moov(b: &[u8]) -> Video {
    let mut out = Video::default();
    let mut made = None;
    if let Some(h) = child(b, b"mvhd") {
        let long = h.first() == Some(&1);
        let (created, scale, length) = if long {
            (u64_at(h, 4), u32_at(h, 20), u64_at(h, 24))
        } else {
            (u32_at(h, 4).map(u64::from), u32_at(h, 12), u32_at(h, 16).map(u64::from))
        };
        if let (Some(scale), Some(length)) = (scale, length) {
            if scale > 0 {
                out.duration = Some(length as f64 / scale as f64);
            }
        }
        made = created.map(|s| s as i64 - EPOCH_1904).filter(|s| *s > 86_400);
    }
    for (name, trak) in boxes(b) {
        if &name == b"trak" && out.width.is_none() {
            if let Some((w, h)) = child(trak, b"tkhd").and_then(shown_size) {
                (out.width, out.height) = (Some(w), Some(h));
            }
        }
    }
    let mut tags = Vec::new();
    if let Some(meta) = child(b, b"meta") {
        tags.extend(keyed(meta));
    }
    if let Some(udta) = child(b, b"udta") {
        tags.extend(user_data(udta));
        if let Some(meta) = child(udta, b"meta") {
            tags.extend(keyed(meta));
        }
    }
    let find = |names: &[&str]| {
        names.iter().find_map(|n| tags.iter().find(|(k, v)| k == n && !v.trim().is_empty())).map(|(_, v)| v.trim().to_string())
    };
    out.model = find(&["com.apple.quicktime.model", "©mod"]);
    out.place = find(&["com.apple.quicktime.location.ISO6709", "©xyz"]).and_then(|s| iso6709(&s));
    out.replaykit = tags.iter().any(|(k, v)| k.to_lowercase().contains("replaykit") || v.to_lowercase().contains("replaykit"));
    // The camera writes its own local time. The header only has UTC, so turn that into local time.
    out.taken = find(&["com.apple.quicktime.creationdate", "©day"])
        .and_then(|s| s.get(..19).map(str::to_string))
        .filter(|s| crate::events::parse_taken(s).is_some() && !s.starts_with("1904") && !s.starts_with("1970"))
        .or_else(|| made.and_then(crate::exif::local_iso));
    out
}

/// Width and height from a track header, swapped when the track is turned on its side.
fn shown_size(h: &[u8]) -> Option<(i64, i64)> {
    let m = if h.first() == Some(&1) { 52 } else { 40 };
    let fixed = |at| u32_at(h, at).map(|v| (v >> 16) as i64);
    let (w, t) = (fixed(m + 36)?, fixed(m + 40)?);
    if w == 0 || t == 0 {
        return None; // sound and metadata tracks have no picture
    }
    let sideways = u32_at(h, m)? == 0 && u32_at(h, m + 4)? != 0;
    Some(if sideways { (t, w) } else { (w, t) })
}

/// Apple's keyed metadata: a list of names, then values that refer to them by position.
fn keyed(meta: &[u8]) -> Vec<(String, String)> {
    // In MP4 this box starts with four bytes of flags. In QuickTime it does not.
    let meta = if child(meta, b"ilst").is_some() { meta } else { meta.get(4..).unwrap_or_default() };
    let mut names = Vec::new();
    if let Some(k) = child(meta, b"keys") {
        for (_, name) in boxes(k.get(8..).unwrap_or_default()) {
            names.push(String::from_utf8_lossy(name).into_owned());
        }
    }
    let mut out = Vec::new();
    for (id, body) in child(meta, b"ilst").into_iter().flat_map(boxes) {
        let n = u32::from_be_bytes(id) as usize;
        let name = match names.get(n.wrapping_sub(1)) {
            Some(name) => name.clone(),
            None => latin(&id),
        };
        if let Some(v) = child(body, b"data").and_then(|d| d.get(8..)) {
            out.push((name, String::from_utf8_lossy(v).into_owned()));
        }
    }
    out
}

/// The older tags: a length, a language, then the text.
fn user_data(udta: &[u8]) -> Vec<(String, String)> {
    boxes(udta)
        .filter(|(n, _)| n[0] == 0xa9)
        .filter_map(|(n, b)| {
            let len = u16::from_be_bytes(b.get(..2)?.try_into().ok()?) as usize;
            Some((latin(&n), String::from_utf8_lossy(b.get(4..4 + len)?).into_owned()))
        })
        .collect()
}

fn latin(b: &[u8]) -> String {
    b.iter().map(|c| *c as char).collect()
}

/// "+32.7157-117.1611+012/" to latitude and longitude.
fn iso6709(s: &str) -> Option<(f64, f64)> {
    let second = s.char_indices().skip(1).find(|(_, c)| matches!(c, '+' | '-'))?.0;
    let rest = &s[second..];
    let end = rest.char_indices().skip(1).find(|(_, c)| !c.is_ascii_digit() && *c != '.').map_or(rest.len(), |(i, _)| i);
    Some((s[..second].parse().ok()?, rest[..end].parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(name);
        b.extend(body);
        b
    }

    fn header(sideways: bool) -> Vec<u8> {
        let mut h = vec![0u8; 84];
        let m: [u32; 2] = if sideways { [0, 0x10000] } else { [0x10000, 0] };
        h[40..44].copy_from_slice(&m[0].to_be_bytes());
        h[44..48].copy_from_slice(&m[1].to_be_bytes());
        h[76..80].copy_from_slice(&(1920u32 << 16).to_be_bytes());
        h[80..84].copy_from_slice(&(1080u32 << 16).to_be_bytes());
        h
    }

    fn sample(sideways: bool) -> Vec<u8> {
        let mut mvhd = vec![0u8; 100];
        mvhd[12..16].copy_from_slice(&600u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&1500u32.to_be_bytes());
        let names = ["com.apple.quicktime.model", "com.apple.quicktime.location.ISO6709", "com.apple.quicktime.creationdate"];
        let values = ["iPhone 13 Pro", "+32.7157-117.1611+012.345/", "2022-07-04T18:30:00-0700"];
        let mut keys = vec![0u8; 8];
        let mut ilst = Vec::new();
        for (i, (n, v)) in names.iter().zip(values).enumerate() {
            keys.extend(bx(b"mdta", n.as_bytes()));
            let data = bx(b"data", &[&[0u8; 8][..], v.as_bytes()].concat());
            ilst.extend(bx(&(i as u32 + 1).to_be_bytes(), &data));
        }
        let meta = [bx(b"keys", &keys), bx(b"ilst", &ilst)].concat();
        let moov = [bx(b"mvhd", &mvhd), bx(b"trak", &bx(b"tkhd", &header(sideways))), bx(b"meta", &meta)].concat();
        [bx(b"ftyp", b"qt  "), bx(b"mdat", &[7u8; 5000]), bx(b"moov", &moov)].concat()
    }

    #[test]
    fn reads_what_an_iphone_writes() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.mov");
        std::fs::write(&p, sample(false)).unwrap();
        let v = read(&p).unwrap();
        assert_eq!(v.duration, Some(2.5));
        assert_eq!((v.width, v.height), (Some(1920), Some(1080)));
        assert_eq!(v.place, Some((32.7157, -117.1611)));
        assert_eq!(v.model.as_deref(), Some("iPhone 13 Pro"));
        assert_eq!(v.taken.as_deref(), Some("2022-07-04T18:30:00"));
        std::fs::write(&p, sample(true)).unwrap();
        assert_eq!((read(&p).unwrap().width, read(&p).unwrap().height), (Some(1080), Some(1920)));
    }

    #[test]
    fn cut_or_damaged_files_do_not_panic() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.mov");
        let good = sample(false);
        for cut in (0..good.len()).filter(|i| *i < 40 || *i > 5000) {
            std::fs::write(&p, &good[..cut]).unwrap();
            read(&p);
            let mut bad = good.clone();
            bad[cut] = 0xff;
            std::fs::write(&p, &bad).unwrap();
            read(&p);
        }
    }
}
