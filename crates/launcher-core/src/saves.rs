//! Save copies under `<data>/save-copies/` (spec 12); filled by the saves-state lane.

use std::path::Path;
use std::time::SystemTime;

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::types::{BackupReason, SaveCopy};

/// Copy `client/d2r-saves` and `client/1.14d-saves` (and the brand's extra player data); `None` when there is nothing to copy.
pub fn backup(
    _install_dir: &Path,
    _data_dir: &Path,
    _brand: &Brand,
    _reason: &BackupReason,
    _at: SystemTime,
) -> Result<Option<SaveCopy>> {
    Err(Error::Unimplemented("saves::backup"))
}

/// Newest first; folders whose names do not start with a stamp are ignored.
pub fn list(_data_dir: &Path) -> Result<Vec<SaveCopy>> {
    Err(Error::Unimplemented("saves::list"))
}

/// Back up the current saves (`restore` kind), then copy the chosen folder back.
pub fn restore(_install_dir: &Path, _data_dir: &Path, _brand: &Brand, _name: &str, _at: SystemTime) -> Result<()> {
    Err(Error::Unimplemented("saves::restore"))
}
