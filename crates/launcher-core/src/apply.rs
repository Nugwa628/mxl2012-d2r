//! Atomic apply with a rollback journal and the install marker (spec 8.3); filled by the updater lane.

use std::path::Path;

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::events::{Cancel, Sink};
use crate::types::{ApplyResult, InstallMarker, InstallPlan, InstalledRecord, ReleaseManifest};

pub const MARKER_FILE: &str = ".launcher-install.json";

pub fn read_marker(_install_dir: &Path) -> Result<Option<InstallMarker>> {
    Err(Error::Unimplemented("apply::read_marker"))
}

pub fn write_marker(_install_dir: &Path, _marker: &InstallMarker) -> Result<()> {
    Err(Error::Unimplemented("apply::write_marker"))
}

/// Move staged files in (journaled), create empty dirs, apply removals and return the record to store; rolls back on failure.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    _install_dir: &Path,
    _stage_dir: &Path,
    _plan: &InstallPlan,
    _manifest: &ReleaseManifest,
    _brand: &Brand,
    _marker: &InstallMarker,
    _sink: &dyn Sink,
    _cancel: &Cancel,
) -> Result<(ApplyResult, InstalledRecord)> {
    Err(Error::Unimplemented("apply::apply"))
}

/// Remove the files of the installed record (player data stays) and the marker.
pub fn remove_installed(_install_dir: &Path, _record: &InstalledRecord, _brand: &Brand, _sink: &dyn Sink) -> Result<()> {
    Err(Error::Unimplemented("apply::remove_installed"))
}
