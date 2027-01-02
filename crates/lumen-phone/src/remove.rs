//! Deletes photos from the phone.
//!
//! Cable deletion is permanent and skips Recently Deleted, so every file needs a
//! copy on a drive that is re-read and matched right before the phone is asked.

use crate::copy::Receipt;
use crate::hash::{full_file, quick_file, quick_phone};
use crate::items::Item;
use crate::{Error, Phone, Result};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Removed {
    /// Ids of files that the phone confirmed deleted.
    pub deleted: Vec<String>,
    /// Ids of files still on the phone, with the reason.
    pub kept: Vec<(String, String)>,
}

pub fn remove_copied(phone: &dyn Phone, items: &[Item], receipts: &[Receipt]) -> Result<Removed> {
    let info = phone.info()?;
    if info.locked {
        return Err(Error::Locked);
    }
    if info.icloud_photos {
        return Err(Error::Refused("iCloud Photos is on, so the iPhone blocks deleting over the cable.".into()));
    }
    if !info.can_delete {
        return Err(Error::Refused("This iPhone doesn't allow deleting over the cable.".into()));
    }

    let copies: HashMap<&str, &Receipt> =
        receipts.iter().filter(|r| r.phone == info.id).map(|r| (r.file.as_str(), r)).collect();
    let current: HashMap<String, u64> = phone.files()?.into_iter().map(|f| (f.id, f.size)).collect();
    let mut out = Removed::default();
    let mut ready = Vec::new();
    for item in items {
        // A Live Photo or edit goes as a whole or not at all.
        let bad = item.files.iter().find_map(|f| {
            let verdict = match (current.get(&f.id), copies.get(f.id.as_str())) {
                (None, _) => Err(Error::Missing),
                (Some(size), _) if *size != f.size => {
                    Err(Error::Refused("It changed on the iPhone since it was listed.".into()))
                }
                (_, None) => Err(Error::Refused("It has no checked copy on a drive.".into())),
                (_, Some(r)) => verify(phone, f, r),
            };
            verdict.err()
        });
        match bad {
            Some(Error::Unplugged) => return Err(Error::Unplugged),
            Some(e) => out.kept.extend(item.files.iter().map(|f| (f.id.clone(), e.to_string()))),
            None => ready.extend(item.files.iter().map(|f| f.id.clone())),
        }
    }
    if ready.is_empty() {
        return Ok(out);
    }
    let gone: HashSet<String> = phone.delete(&ready)?.into_iter().collect();
    for id in ready {
        if gone.contains(&id) {
            out.deleted.push(id);
        } else {
            out.kept.push((id, "The iPhone did not confirm the deletion.".into()));
        }
    }
    Ok(out)
}

fn verify(phone: &dyn Phone, f: &crate::PhoneFile, r: &Receipt) -> Result<()> {
    let gone = || Error::Refused("Its copy on the drive is missing or changed.".into());
    let meta = std::fs::symlink_metadata(&r.path).map_err(|_| gone())?;
    if !meta.is_file() || meta.len() != f.size || full_file(&r.path)? != r.sha256 {
        return Err(gone());
    }
    // File names repeat after 9999 photos, so the phone's file must still be the one copied.
    if quick_file(&r.path)? != quick_phone(phone, f)? {
        return Err(Error::Refused("It changed on the iPhone since it was copied.".into()));
    }
    Ok(())
}
