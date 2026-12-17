//! Object and archive downloads with resume, retry and verification (spec 8.3); filled by the updater lane.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::events::{Cancel, Sink};
use crate::http::Http;
use crate::types::{ArchiveInfo, ManifestFile};

/// Fetch every file as `<site_root><objects_base><sha[0:2]>/<sha>` into `dest/<sha[0:2]>/<sha>`; returns bytes downloaded.
pub fn download_objects(
    _http: &Http,
    _site_root: &str,
    _objects_base: &str,
    _files: &[ManifestFile],
    _dest: &Path,
    _sink: &dyn Sink,
    _cancel: &Cancel,
) -> Result<u64> {
    Err(Error::Unimplemented("download::download_objects"))
}

/// Fetch the release archive into `dest_dir`; returns its path.
pub fn download_archive(
    _http: &Http,
    _site_root: &str,
    _archive: &ArchiveInfo,
    _dest_dir: &Path,
    _sink: &dyn Sink,
    _cancel: &Cancel,
) -> Result<PathBuf> {
    Err(Error::Unimplemented("download::download_archive"))
}
