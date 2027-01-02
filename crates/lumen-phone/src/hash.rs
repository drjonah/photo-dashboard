//! The same hashes as lumen-core's index, so phone files compare with drives.

use crate::{Error, Phone, PhoneFile, Result};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const CHUNK: u64 = 64 * 1024;

fn quick_with(size: u64, mut read: impl FnMut(u64, u64) -> Result<Vec<u8>>) -> Result<String> {
    let mut h = Sha256::new();
    h.update(size.to_string().as_bytes());
    let mut offsets = vec![0, (size / 2).saturating_sub(CHUNK / 2), size.saturating_sub(CHUNK)];
    offsets.sort_unstable();
    offsets.dedup();
    for off in offsets {
        h.update(read(off, CHUNK.min(size - off))?);
    }
    Ok(hex::encode(h.finalize()))
}

pub fn quick_file(path: &Path) -> Result<String> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    quick_with(size, |off, len| {
        let mut buf = vec![0; len as usize];
        f.seek(SeekFrom::Start(off))?;
        f.read_exact(&mut buf)?;
        Ok(buf)
    })
}

/// Reads at most three 64 KB pieces over the cable.
pub fn quick_phone(phone: &dyn Phone, file: &PhoneFile) -> Result<String> {
    quick_with(file.size, |off, len| {
        let data = phone.read(&file.id, off, len)?;
        if data.len() as u64 != len {
            return Err(Error::Device(format!("short read of {}", file.id)));
        }
        Ok(data)
    })
}

pub fn full_file(path: &Path) -> Result<String> {
    let mut h = Sha256::new();
    let mut f = File::open(path)?;
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(hex::encode(h.finalize()));
        }
        h.update(&buf[..n]);
    }
}
