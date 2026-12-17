//! Reader for the 7z subset the release packager writes (spec 8.4); filled by the sevenz lane.

use std::path::Path;

use crate::error::{Error, Result};
use crate::events::{Cancel, Sink};
use crate::types::ManifestFile;

/// Extract only the `wanted` entries (paths under `client/`) into `dest`, checking CRC32 and sha256; returns bytes written.
pub fn extract_selected(
    _archive: &Path,
    _dest: &Path,
    _wanted: &[ManifestFile],
    _sink: &dyn Sink,
    _cancel: &Cancel,
) -> Result<u64> {
    Err(Error::Unimplemented("sevenz::extract_selected"))
}
