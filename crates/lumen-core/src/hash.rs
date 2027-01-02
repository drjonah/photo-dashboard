//! Content fingerprints. Quick hash only narrows the search; files are identical
//! only after a full SHA-256 match, which stays compatible with the Python index.

use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::error::Result;

pub const CHUNK: u64 = 64 * 1024;

pub fn quick_hash(path: &Path, size: u64) -> Result<String> {
    let mut h = Sha256::new();
    h.update(size.to_string().as_bytes());
    let mut f = File::open(path)?;
    let mut offsets = vec![0u64, size.saturating_div(2).saturating_sub(CHUNK / 2), size.saturating_sub(CHUNK)];
    offsets.sort_unstable();
    offsets.dedup();
    let mut buf = Vec::with_capacity(CHUNK as usize);
    for off in offsets {
        f.seek(SeekFrom::Start(off))?;
        buf.clear();
        (&f).take(CHUNK).read_to_end(&mut buf)?;
        h.update(&buf);
    }
    Ok(hex::encode(h.finalize()))
}

pub fn full_hash(path: &Path) -> Result<String> {
    full_hash_tick(path, |_| Ok(()))
}

pub fn full_hash_tick<F>(path: &Path, mut tick: F) -> Result<String>
where
    F: FnMut(usize) -> Result<()>,
{
    let mut h = Sha256::new();
    let mut f = File::open(path)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        tick(n)?;
    }
    Ok(hex::encode(h.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn quick_hash_ignores_middle_when_chunks_miss_it() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.bin");
        let b = dir.path().join("b.bin");
        let mut data = vec![0u8; 600_000];
        std::fs::write(&a, &data).unwrap();
        data[150_000] = 1;
        std::fs::write(&b, &data).unwrap();
        let ha = quick_hash(&a, 600_000).unwrap();
        let hb = quick_hash(&b, 600_000).unwrap();
        assert_eq!(ha, hb);
        assert_ne!(full_hash(&a).unwrap(), full_hash(&b).unwrap());
    }

    #[test]
    fn full_hash_matches_known_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x");
        let mut f = File::create(&p).unwrap();
        f.write_all(b"abc").unwrap();
        assert_eq!(
            full_hash(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
