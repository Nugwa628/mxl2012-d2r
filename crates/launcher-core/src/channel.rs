//! Channel file handling (`channels/<channel>.json`); filled by the manifest lane.

use crate::brand::Brand;
use crate::error::{Error, Result};
use crate::events::Cancel;
use crate::http::Http;
use crate::types::{ChannelFile, ReleaseManifest};

/// Site-relative path of a channel file.
pub fn channel_path(channel: &str) -> String {
    format!("channels/{channel}.json")
}

pub fn parse_channel(_bytes: &[u8], _brand: &Brand) -> Result<ChannelFile> {
    Err(Error::Unimplemented("channel::parse_channel"))
}

/// Fetch the channel file and the manifest it names (hash checked); a schema mismatch still carries the launcher entry.
pub fn fetch_release(
    _http: &Http,
    _site: &str,
    _channel: &str,
    _brand: &Brand,
    _cancel: &Cancel,
) -> Result<(ChannelFile, ReleaseManifest)> {
    Err(Error::Unimplemented("channel::fetch_release"))
}
