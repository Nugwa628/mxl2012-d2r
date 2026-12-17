//! Linux prefix bootstrap, Battle.net installer and desktop entry (spec 8.2); filled by the linux-setup lane.

use std::path::{Path, PathBuf};

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::events::Sink;
use crate::types::{PrefixReport, PrefixSetupRequest, Runner};

/// Bootstrap a fresh prefix (`wineboot -u` through the runner), then link or copy an existing D2R; `LAUNCHER_PREFIX_LAYOUT_ONLY=1` only makes the folders.
pub fn setup_prefix(
    _brand: &Brand,
    _data_dir: &Path,
    _req: &PrefixSetupRequest,
    _sink: &dyn Sink,
) -> Result<PrefixReport> {
    Err(Error::Unimplemented("prefix_setup::setup_prefix"))
}

/// Start `Battle.net-Setup.exe` inside the prefix; returns the pid.
pub fn start_battlenet_installer(_prefix: &Path, _runner: &Runner, _installer: &Path) -> Result<u32> {
    Err(Error::Unimplemented("prefix_setup::start_battlenet_installer"))
}

/// Write `~/.local/share/applications/<productId>-launcher.desktop` for `exe`; returns its path.
pub fn write_desktop_entry(_brand: &Brand, _exe: &Path) -> Result<PathBuf> {
    Err(Error::Unimplemented("prefix_setup::write_desktop_entry"))
}
