//! Long work over many photos, with progress, a stop switch and partial results.

use crate::copy::{check_space, copy_item, Receipt};
use crate::items::Item;
use crate::matching::{DriveIndex, Match};
use crate::{Error, Phone, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Default)]
pub struct Copied {
    /// Keep these even when `stopped` is set: the copies are checked and on the drive.
    pub receipts: Vec<Receipt>,
    /// Ids of photos that could not be copied, with the reason.
    pub failed: Vec<(String, Error)>,
    /// Why the job ended early, such as an unplugged phone.
    pub stopped: Option<Error>,
}

/// Copies photos one at a time. One bad photo doesn't end the job.
/// `progress` gets the bytes finished so far and the total.
pub fn copy_all(
    phone: &dyn Phone,
    items: &[Item],
    dest: &Path,
    stop: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Copied {
    let mut out = Copied::default();
    if let Err(e) = check_space(items, dest) {
        out.stopped = Some(e);
        return out;
    }
    let total = items.iter().map(|i| i.size).sum();
    let mut done = 0;
    for item in items {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match copy_item(phone, item, dest) {
            Ok(r) => out.receipts.extend(r),
            Err(e) if ends_job(&e) => {
                out.stopped = Some(e);
                break;
            }
            Err(e) => out.failed.push((item.id.clone(), e)),
        }
        done += item.size;
        progress(done, total);
    }
    out
}

/// Finds which photos are on the drives, giving each answer as it is known.
pub fn match_all(
    phone: &dyn Phone,
    items: &[Item],
    index: &DriveIndex,
    stop: &AtomicBool,
    mut found: impl FnMut(&Item, Match),
) -> Result<()> {
    for item in items {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match index.find_item(phone, item) {
            Ok(m) => found(item, m),
            Err(e) if ends_job(&e) => return Err(e),
            // Unknown must read as "not on a drive".
            Err(_) => found(item, Match::PhoneOnly),
        }
    }
    Ok(())
}

fn ends_job(e: &Error) -> bool {
    use std::io::ErrorKind::*;
    match e {
        Error::Unplugged | Error::Locked | Error::NoSpace { .. } => true,
        Error::Io(e) => matches!(e.kind(), StorageFull | ReadOnlyFilesystem | PermissionDenied | NotFound),
        _ => false,
    }
}
