//! Launcher self-update with `.download` / `.old` swap (spec 8.3); filled by the updater lane.

use std::path::Path;

use crate::error::{Error, Result};
use crate::events::{Cancel, Sink};
use crate::http::Http;
use crate::types::{LauncherEntry, SelfUpdateReport};

/// True only when the entry is newer than `current_version` and its sha256 differs from `current_exe_sha256`.
pub fn needs_update(_entry: &LauncherEntry, _current_version: &str, _current_exe_sha256: &str) -> Result<bool> {
    Err(Error::Unimplemented("selfupdate::needs_update"))
}

/// Download beside `exe`, verify, rename the running file to `<exe>.old`, move the new one in; rolls back on failure.
pub fn self_update(
    _http: &Http,
    _site_root: &str,
    _entry: &LauncherEntry,
    _exe: &Path,
    _sink: &dyn Sink,
    _cancel: &Cancel,
) -> Result<SelfUpdateReport> {
    Err(Error::Unimplemented("selfupdate::self_update"))
}

/// Remove `<exe>.old` left by a previous update; best effort.
pub fn cleanup_old(_exe: &Path) {}
