//! `launcher.json` state and the single-instance lock; filled by the saves-state lane.

use std::path::Path;

use crate::error::{Error, Result};
use crate::types::LauncherState;

/// Held for the lifetime of a `Launcher`; released on drop.
pub struct Lock {
    _private: (),
}

/// Fails with `Error::LockBusy` when another process holds `<data>/launcher.lock`.
pub fn acquire_lock(_data_dir: &Path) -> Result<Lock> {
    Err(Error::Unimplemented("state::acquire_lock"))
}

/// A missing file gives the default state; unknown keys are kept for `save_state`.
pub fn load_state(_data_dir: &Path) -> Result<LauncherState> {
    Err(Error::Unimplemented("state::load_state"))
}

/// Atomic write (temp file and rename).
pub fn save_state(_data_dir: &Path, _state: &LauncherState) -> Result<()> {
    Err(Error::Unimplemented("state::save_state"))
}
