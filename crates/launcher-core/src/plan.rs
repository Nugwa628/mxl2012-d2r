//! Install plan: what to fetch, keep, remove and report as foreign (spec 7); filled by the manifest lane.

use std::path::Path;

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::events::{Cancel, Sink};
use crate::types::{InstallMode, InstallPlan, InstalledRecord, ReleaseManifest};

/// Removal only for files of the previous installed record that the release no longer lists; unknown files are foreign.
#[allow(clippy::too_many_arguments)]
pub fn make_plan(
    _manifest: &ReleaseManifest,
    _installed: Option<&InstalledRecord>,
    _install_dir: &Path,
    _brand: &Brand,
    _mode: InstallMode,
    _sink: &dyn Sink,
    _cancel: &Cancel,
) -> Result<InstallPlan> {
    Err(Error::Unimplemented("plan::make_plan"))
}
