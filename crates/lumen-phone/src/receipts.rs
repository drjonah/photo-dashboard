//! Remembers checked copies between launches, one JSON line each.
//!
//! A receipt only says where to look. `remove` reads the copy again before
//! anything is deleted, so an old or edited file here can't cause a loss.

use crate::copy::Receipt;
use crate::Result;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::PathBuf;

pub struct Receipts {
    path: PathBuf,
    /// By phone and file. The newest copy wins.
    map: HashMap<(String, String), Receipt>,
}

impl Receipts {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        let data = match fs::read(&path) {
            Ok(d) => d,
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        // A crash can cut the last line short. Skipping it only means copying again.
        let map = data
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice::<Receipt>(line).ok())
            .map(|r| ((r.phone.clone(), r.file.clone()), r))
            .collect();
        Ok(Self { path, map })
    }

    pub fn add(&mut self, new: &[Receipt]) -> Result<()> {
        // The leading newline keeps a line cut short by a crash from spoiling this one.
        let mut buf = vec![b'\n'];
        for r in new {
            serde_json::to_writer(&mut buf, r).map_err(std::io::Error::from)?;
            buf.push(b'\n');
        }
        let mut f = OpenOptions::new().create(true).append(true).open(&self.path)?;
        f.write_all(&buf)?;
        f.sync_data()?;
        for r in new {
            self.map.insert((r.phone.clone(), r.file.clone()), r.clone());
        }
        Ok(())
    }

    /// The receipts for these phone files, skipping any without one.
    pub fn get<'a>(&self, phone: &str, files: impl IntoIterator<Item = &'a str>) -> Vec<Receipt> {
        files.into_iter().filter_map(|f| self.map.get(&(phone.to_string(), f.to_string())).cloned()).collect()
    }
}
