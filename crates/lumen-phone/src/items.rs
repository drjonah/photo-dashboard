//! Groups the phone's files into the photos a person sees.
//!
//! `IMG_0001.HEIC`, its Live Photo clip `IMG_0001.MOV`, its edit
//! `IMG_E0001.JPG` and the edit notes `IMG_0001.AAE` are one item.

use crate::PhoneFile;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// The id of the main file.
    pub id: String,
    pub files: Vec<PhoneFile>,
    pub live: bool,
    pub edited: bool,
    pub size: u64,
    pub taken: Option<f64>,
}

impl Item {
    /// A video on its own, not the clip of a Live Photo.
    pub fn video(&self) -> bool {
        is_video(&split_name(&self.files[0].name).1)
    }
}

pub fn split_name(name: &str) -> (&str, String) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, ext.to_lowercase()),
        _ => (name, String::new()),
    }
}

/// `IMG_E0001` is the edited version of `IMG_0001`.
fn base_stem(stem: &str) -> String {
    let up = stem.to_uppercase();
    match up.strip_prefix("IMG_E") {
        Some(n) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => format!("IMG_{n}"),
        _ => up,
    }
}

pub(crate) fn is_video(ext: &str) -> bool {
    matches!(ext, "mov" | "mp4" | "m4v")
}

fn rank(f: &PhoneFile) -> (u8, String) {
    let (stem, ext) = split_name(&f.name);
    let edit = base_stem(stem) != stem.to_uppercase();
    let kind = match ext.as_str() {
        "aae" => 4,
        e if is_video(e) => 2,
        _ => 0,
    };
    (kind + edit as u8, f.name.clone())
}

pub fn group(files: &[PhoneFile]) -> Vec<Item> {
    let mut by_key: BTreeMap<(String, String), Vec<PhoneFile>> = BTreeMap::new();
    for f in files {
        let (stem, _) = split_name(&f.name);
        by_key.entry((f.folder.clone(), base_stem(stem))).or_default().push(f.clone());
    }
    let mut out: Vec<Item> = by_key
        .into_values()
        .map(|mut files| {
            files.sort_by_key(rank);
            let has = |want: fn(&str) -> bool| files.iter().any(|f| want(&split_name(&f.name).1));
            let still = has(|e| !is_video(e) && e != "aae");
            Item {
                id: files[0].id.clone(),
                live: still && has(is_video),
                edited: files.iter().any(|f| {
                    let (stem, ext) = split_name(&f.name);
                    ext == "aae" || base_stem(stem) != stem.to_uppercase()
                }),
                size: files.iter().map(|f| f.size).sum(),
                taken: files.iter().find_map(|f| f.taken),
                files,
            }
        })
        .collect();
    let when = |i: &Item| i.taken.unwrap_or(f64::MIN);
    out.sort_by(|a, b| when(b).total_cmp(&when(a)).then_with(|| a.id.cmp(&b.id)));
    out
}
