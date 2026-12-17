//! Release manifest v3 parsing and validation (spec 5); filled by the manifest lane.

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::types::{ReleaseManifest, VerifyManifestReport};

/// Parse and fully validate: schema version, product, safe paths, hashes, counts, forbidden content, launch block.
pub fn parse_manifest(_bytes: &[u8], _brand: &Brand) -> Result<ReleaseManifest> {
    Err(Error::Unimplemented("manifest::parse_manifest"))
}

/// Validate an already parsed manifest.
pub fn validate_manifest(_manifest: &ReleaseManifest, _brand: &Brand) -> Result<()> {
    Err(Error::Unimplemented("manifest::validate_manifest"))
}

/// Like `parse_manifest` but collects every problem (the `check-manifest` command).
pub fn check_manifest(_bytes: &[u8], _brand: &Brand) -> Result<VerifyManifestReport> {
    Err(Error::Unimplemented("manifest::check_manifest"))
}

/// Port of `SafeRelativePath`: relative, `/` separators, safe segments, starts with `client/`.
pub fn validate_relative_path(_path: &str) -> Result<()> {
    Err(Error::Unimplemented("manifest::validate_relative_path"))
}

/// A manifest with `complete: false` installs only from a channel other than `stable`.
pub fn installable_from_channel(manifest: &ReleaseManifest, channel: &str) -> bool {
    manifest.complete || channel != "stable"
}
