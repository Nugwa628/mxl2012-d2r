//! Hashing and installed-file verification; filled by the manifest lane.

use std::path::Path;

use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::events::{Cancel, Sink};
use crate::types::InstalledRecord;

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Streaming sha256 of a file, checking `cancel` between chunks.
pub fn hash_file(_path: &Path, _cancel: &Cancel) -> Result<String> {
    Err(Error::Unimplemented("verify::hash_file"))
}

/// Compare the install folder with the record; returns one line per missing, resized or changed file.
pub fn verify_install(
    _install_dir: &Path,
    _record: &InstalledRecord,
    _sink: &dyn Sink,
    _cancel: &Cancel,
) -> Result<Vec<String>> {
    Err(Error::Unimplemented("verify::verify_install"))
}
