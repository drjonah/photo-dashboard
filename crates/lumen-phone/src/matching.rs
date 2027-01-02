//! Is a phone photo already on a drive?
//!
//! A phone file never counts as the copy that makes a drive file safe to delete.

use crate::hash::quick_phone;
use crate::items::{is_video, split_name, Item};
use crate::{Phone, PhoneFile, Result};
use chrono::NaiveDateTime;
use serde::Serialize;
use std::collections::HashMap;

/// A row of the drive index.
#[derive(Debug, Clone)]
pub struct DriveFile {
    pub id: i64,
    pub name: String,
    pub size: u64,
    pub quick: Option<String>,
    /// Local time as indexed, `2026-08-01T14:03:22`.
    pub taken: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", content = "files", rename_all = "snake_case")]
pub enum Match {
    /// Name, size and moment agree, or size and sampled contents do. Not proof:
    /// only a full hash is, and `remove` asks for one.
    OnDrive(Vec<i64>),
    /// Same name and moment, different bytes. Often an old import that the
    /// phone converted from HEIC to JPEG.
    LooksAlike(Vec<i64>),
    PhoneOnly,
}

pub struct DriveIndex {
    files: Vec<DriveFile>,
    by_size: HashMap<u64, Vec<usize>>,
    by_stem: HashMap<String, Vec<usize>>,
}

impl DriveIndex {
    pub fn new(files: Vec<DriveFile>) -> Self {
        let mut by_size: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut by_stem: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            by_size.entry(f.size).or_default().push(i);
            by_stem.entry(split_name(&f.name).0.to_uppercase()).or_default().push(i);
        }
        Self { files, by_size, by_stem }
    }

    /// A photo is on a drive only if all its parts are. Edit notes don't count.
    pub fn find_item(&self, phone: &dyn Phone, item: &Item) -> Result<Match> {
        let mut same = Vec::new();
        let mut alike = Vec::new();
        for f in item.files.iter().filter(|f| split_name(&f.name).1 != "aae") {
            match self.find(phone, f)? {
                Match::OnDrive(ids) => same.extend(ids),
                Match::LooksAlike(ids) => alike.extend(ids),
                Match::PhoneOnly => return Ok(Match::PhoneOnly),
            }
        }
        Ok(match (same.is_empty(), alike.is_empty()) {
            (_, false) => Match::LooksAlike(alike),
            (false, true) => Match::OnDrive(same),
            (true, true) => Match::PhoneOnly,
        })
    }

    /// Reads from the phone only when a drive file has the same size but another
    /// name or moment, so a library that was copied before is matched at once.
    pub fn find(&self, phone: &dyn Phone, file: &PhoneFile) -> Result<Match> {
        let (stem, ext) = split_name(&file.name);
        if let Some(same) = self.by_size.get(&file.size) {
            let ids = self.ids(same, |d| {
                d.name.eq_ignore_ascii_case(&file.name) && moment_matches(file, d)
            });
            if !ids.is_empty() {
                return Ok(Match::OnDrive(ids));
            }
            if same.iter().any(|&i| self.files[i].quick.is_some()) {
                let quick = quick_phone(phone, file)?;
                let ids = self.ids(same, |d| d.quick.as_deref() == Some(&quick));
                if !ids.is_empty() {
                    return Ok(Match::OnDrive(ids));
                }
            }
        }
        if let Some(near) = self.by_stem.get(&stem.to_uppercase()) {
            let video = is_video(&ext);
            let ids = self.ids(near, |d| is_video(&split_name(&d.name).1) == video && moment_matches(file, d));
            if !ids.is_empty() {
                return Ok(Match::LooksAlike(ids));
            }
        }
        Ok(Match::PhoneOnly)
    }

    fn ids(&self, among: &[usize], keep: impl Fn(&DriveFile) -> bool) -> Vec<i64> {
        among.iter().map(|&i| &self.files[i]).filter(|d| keep(d)).map(|d| d.id).collect()
    }
}

fn moment_matches(file: &PhoneFile, d: &DriveFile) -> bool {
    file.taken.zip(d.taken.as_deref()).is_some_and(|(at, t)| same_moment(at, t))
}

/// The index stores local time without a zone, so allow any whole time zone
/// offset (they come in quarter hours) plus two seconds.
fn same_moment(at: f64, local: &str) -> bool {
    let Ok(t) = NaiveDateTime::parse_from_str(local, "%Y-%m-%dT%H:%M:%S") else { return false };
    let diff = (t.and_utc().timestamp() as f64 - at).abs();
    let off = diff % 900.0;
    diff <= 14.0 * 3600.0 + 2.0 && off.min(900.0 - off) <= 2.0
}
