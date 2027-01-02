//! What the person can change about how the engine works. Kept in the index, next to what it affects.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::db::Db;
use crate::error::{Error, Result};
use crate::phash::Alike;

pub const GB: u64 = 1_000_000_000;
const KEY: &str = "preferences";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// How close photos have to be to count as similar.
    pub similar: Alike,
    /// Read a drive again when it is plugged in, and when the app starts.
    pub read_on_connect: bool,
    /// Show screenshots among the photos. They can always be searched for.
    pub library_shots: bool,
    /// The most space small pictures may take, in bytes.
    pub previews: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { similar: Alike::Normal, read_on_connect: false, library_shots: true, previews: 3 * GB }
    }
}

impl Settings {
    /// Settings that can't be understood go back to how they started, rather than keep the library shut.
    pub fn load(db: &Db) -> Result<Self> {
        Ok(db.setting(KEY)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
    }

    pub fn save(&self, db: &Db) -> Result<()> {
        db.set_setting(KEY, &serde_json::to_string(self).map_err(|e| Error::msg(e.to_string()))?)
    }

    /// These settings with the ones in `change` replaced.
    pub fn with(&self, change: &Value) -> Result<Self> {
        let wrong = || Error::msg("That setting can't be changed to this.");
        let mut all = serde_json::to_value(self).map_err(|_| wrong())?;
        for (key, value) in change.as_object().ok_or_else(wrong)? {
            *all.get_mut(key).ok_or_else(wrong)? = value.clone();
        }
        let next: Self = serde_json::from_value(all).map_err(|_| wrong())?;
        if !(GB..=100 * GB).contains(&next.previews) {
            return Err(wrong());
        }
        Ok(next)
    }
}
