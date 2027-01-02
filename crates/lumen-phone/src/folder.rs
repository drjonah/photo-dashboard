//! A folder that behaves like a phone, for tests and sample mode.

use crate::{Error, Phone, PhoneFile, PhoneInfo, Result};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct FolderPhone {
    pub root: PathBuf,
    pub info: PhoneInfo,
    /// Makes a small JPEG of a file. Gives the file itself unless set.
    pub preview: fn(&Path, u32) -> Result<Vec<u8>>,
    /// Width, height and seconds of a file. Zeros unless set.
    pub measure: fn(&Path) -> (u32, u32, f64),
}

impl FolderPhone {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            info: PhoneInfo {
                id: "sample".into(),
                name: "Sample iPhone".into(),
                kind: "iPhone".into(),
                locked: false,
                icloud_photos: false,
                can_delete: true,
                originals: true,
            },
            preview: |path, _| Ok(fs::read(path)?),
            measure: |_| (0, 0, 0.0),
        }
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        let p = self.root.join(id);
        if id.split('/').any(|s| s == "..") || !p.is_file() {
            return Err(Error::Missing);
        }
        Ok(p)
    }
}

impl Phone for FolderPhone {
    fn info(&self) -> Result<PhoneInfo> {
        Ok(self.info.clone())
    }

    fn files(&self) -> Result<Vec<PhoneFile>> {
        let mut out = Vec::new();
        for dir in fs::read_dir(&self.root)? {
            let dir = dir?;
            if !dir.file_type()?.is_dir() {
                continue;
            }
            let folder = dir.file_name().to_string_lossy().into_owned();
            for e in fs::read_dir(dir.path())? {
                let e = e?;
                let name = e.file_name().to_string_lossy().into_owned();
                let meta = e.metadata()?;
                let (width, height, duration) = (self.measure)(&e.path());
                let taken = meta.modified()?.duration_since(std::time::UNIX_EPOCH).ok();
                out.push(PhoneFile {
                    id: format!("{folder}/{name}"),
                    folder: folder.clone(),
                    name,
                    size: meta.len(),
                    taken: taken.map(|d| d.as_secs() as f64),
                    width,
                    height,
                    duration,
                });
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    fn thumbnail(&self, id: &str, max_pixels: u32) -> Result<Vec<u8>> {
        (self.preview)(&self.path(id)?, max_pixels)
    }

    fn read(&self, id: &str, offset: u64, len: u64) -> Result<Vec<u8>> {
        let mut f = fs::File::open(self.path(id)?)?;
        f.seek(SeekFrom::Start(offset))?;
        let mut buf = Vec::new();
        f.take(len).read_to_end(&mut buf)?;
        Ok(buf)
    }

    fn download(&self, id: &str, dir: &Path, name: &str) -> Result<()> {
        fs::copy(self.path(id)?, dir.join(name))?;
        Ok(())
    }

    fn delete(&self, ids: &[String]) -> Result<Vec<String>> {
        let mut gone = Vec::new();
        for id in ids {
            fs::remove_file(self.path(id)?)?;
            gone.push(id.clone());
        }
        Ok(gone)
    }
}
