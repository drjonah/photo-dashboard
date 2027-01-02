//! An iPhone connected by cable, as a photo source.
//!
//! Nothing here uses iCloud or the network. `Phone` is the seam: `mac` talks to
//! a real device through Apple's ImageCaptureCore, `folder` stands in for one
//! in tests. Blocking calls must run off the main thread.

pub mod copy;
pub mod folder;
pub mod hash;
pub mod items;
pub mod jobs;
#[cfg(target_os = "macos")]
pub mod mac;
pub mod matching;
pub mod receipts;
pub mod remove;

use serde::{Deserialize, Serialize};
use std::path::Path;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The iPhone was unplugged.")]
    Unplugged,
    #[error("Unlock the iPhone and tap Trust, then try again.")]
    Locked,
    #[error("The iPhone didn't answer in time.")]
    Timeout,
    #[error("That photo is no longer on the iPhone.")]
    Missing,
    #[error("There isn't enough room: {:.1} GB is needed and {:.1} GB is free.", *need as f64 / 1e9, *free as f64 / 1e9)]
    NoSpace { need: u64, free: u64 },
    #[error("{0}")]
    Refused(String),
    #[error("The iPhone reported an error: {0}")]
    Device(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhoneInfo {
    pub id: String,
    pub name: String,
    pub kind: String,
    /// The phone is locked or this Mac is not trusted yet.
    pub locked: bool,
    /// iCloud Photos blocks deleting over the cable.
    pub icloud_photos: bool,
    /// The phone says it accepts deletions.
    pub can_delete: bool,
    /// Files arrive as shot, not converted from HEIC to JPEG.
    pub originals: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhoneFile {
    /// Path on the phone, such as `100APPLE/IMG_0001.HEIC`.
    pub id: String,
    pub folder: String,
    pub name: String,
    pub size: u64,
    /// Seconds since 1970, when the phone reports a capture date.
    pub taken: Option<f64>,
    pub width: u32,
    pub height: u32,
    pub duration: f64,
}

pub trait Phone {
    fn info(&self) -> Result<PhoneInfo>;
    fn files(&self) -> Result<Vec<PhoneFile>>;
    /// A JPEG no larger than `max_pixels` on its long side.
    fn thumbnail(&self, id: &str, max_pixels: u32) -> Result<Vec<u8>>;
    fn read(&self, id: &str, offset: u64, len: u64) -> Result<Vec<u8>>;
    /// Writes the original to `dir/name`. `dir` must be empty and private to the caller.
    fn download(&self, id: &str, dir: &Path, name: &str) -> Result<()>;
    /// Permanent. Call `remove::remove_copied`, which checks the copies first.
    /// Returns the ids that the phone confirmed.
    fn delete(&self, ids: &[String]) -> Result<Vec<String>>;
}
