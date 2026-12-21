//! Channel file handling (`channels/<channel>.json`), site URLs, object paths and version order (spec 5).

use std::cmp::Ordering;
use std::collections::HashMap;

use semver::Version;

use crate::brand::{is_safe_segment, is_sha256_hex, Brand};
use crate::error::{Error, Result};
use crate::events::Cancel;
use crate::http::{join_url, Http};
pub use crate::manifest::installable_from_channel;
use crate::manifest::{extract_schema_launcher, launcher_entry_problem, parse_manifest, validate_site_path};
use crate::platform::platform_key;
use crate::types::{ChannelFile, ManifestFile, ReleaseManifest, SCHEMA_VERSION};
use crate::verify::sha256_hex;

const MAX_CHANNEL_BYTES: u64 = 1 << 20;
const MAX_MANIFEST_BYTES: u64 = 64 << 20;

/// Several manifest entries with the same sha256 are one download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectFetch {
    pub sha256: String,
    pub size: u64,
    pub paths: Vec<String>,
}

/// Site-relative path of a channel file.
pub fn channel_path(channel: &str) -> String {
    format!("channels/{channel}.json")
}

pub fn parse_channel(bytes: &[u8], brand: &Brand) -> Result<ChannelFile> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| Error::Manifest(format!("channel file is not valid JSON: {e}")))?;
    let found = value
        .get("schemaVersion")
        .and_then(serde_json::Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| Error::Manifest("channel file: schemaVersion is missing or not a number".to_string()))?;
    if found != SCHEMA_VERSION {
        let launcher = extract_schema_launcher(&value, brand)?;
        return Err(Error::SchemaVersion { found, expected: SCHEMA_VERSION, launcher });
    }
    let channel: ChannelFile =
        serde_json::from_value(value).map_err(|e| Error::Manifest(format!("channel file: {e}")))?;
    if channel.product != brand.product_id {
        return Err(Error::ProductMismatch { found: channel.product, expected: brand.product_id.clone() });
    }
    if !is_valid_version(&channel.version) || !is_safe_segment(&channel.version) {
        return Err(Error::Manifest(format!(
            "channel file: version '{}' is not a valid release version",
            channel.version
        )));
    }
    validate_site_path(&channel.manifest)?;
    if !is_sha256_hex(&channel.manifest_sha256) {
        return Err(Error::Manifest("channel file: manifestSha256 must be 64 lower-case hex characters".to_string()));
    }
    for (platform, entry) in &channel.launcher {
        if !is_safe_segment(platform) {
            return Err(Error::Manifest(format!("channel file: launcher platform key '{platform}' is not valid")));
        }
        if let Some(problem) = launcher_entry_problem(entry) {
            validate_site_path(&entry.path)?;
            return Err(Error::Manifest(format!("channel file: launcher[{platform}]: {problem}")));
        }
    }
    Ok(channel)
}

/// Check the downloaded manifest bytes against the channel file's hash, then parse and validate them.
pub fn manifest_from_channel(channel: &ChannelFile, manifest_bytes: &[u8], brand: &Brand) -> Result<ReleaseManifest> {
    let actual = sha256_hex(manifest_bytes);
    if actual != channel.manifest_sha256 {
        return Err(Error::HashMismatch {
            path: channel.manifest.clone(),
            expected: channel.manifest_sha256.clone(),
            actual,
        });
    }
    let manifest = parse_manifest(manifest_bytes, brand)?;
    if manifest.version != channel.version {
        return Err(Error::Manifest(format!(
            "the channel offers version {} but its manifest is version {}",
            channel.version, manifest.version
        )));
    }
    Ok(manifest)
}

/// Fetch the channel file and the manifest it names (hash checked); a schema mismatch still carries the launcher entry.
pub fn fetch_release(
    http: &Http,
    site: &str,
    channel: &str,
    brand: &Brand,
    cancel: &Cancel,
) -> Result<(ChannelFile, ReleaseManifest)> {
    let root = site_root(site)?;
    let channel_bytes = http.get_bytes(&join_url(&root, &channel_path(channel)), MAX_CHANNEL_BYTES, cancel)?;
    let channel_file = parse_channel(&channel_bytes, brand)?;
    let manifest_bytes = http.get_bytes(&resolve_url(&root, &channel_file.manifest), MAX_MANIFEST_BYTES, cancel)?;
    let manifest = match manifest_from_channel(&channel_file, &manifest_bytes, brand) {
        Ok(manifest) => manifest,
        Err(Error::SchemaVersion { found, expected, launcher }) => {
            let launcher = channel_file
                .launcher
                .get(platform_key())
                .map(|entry| Box::new(entry.clone()))
                .or(launcher);
            return Err(Error::SchemaVersion { found, expected, launcher });
        }
        Err(err) => return Err(err),
    };
    Ok((channel_file, manifest))
}

/// A site setting (URL or local folder) as a root URL ending in `/`; folders become `file://` URLs.
pub fn site_root(site: &str) -> Result<String> {
    let trimmed = site.trim_end_matches([' ', '\\']);
    if trimmed.trim().is_empty() {
        return Err(Error::Manifest("the site setting is empty".to_string()));
    }
    let has_scheme = ["http://", "https://", "file://"].iter().any(|p| trimmed.starts_with(p));
    let mut url = if has_scheme {
        trimmed.to_string()
    } else {
        let (prefix, rest) = match trimmed.strip_prefix("\\\\") {
            Some(unc) => ("file://", unc),
            None if trimmed.starts_with('/') => ("file://", trimmed),
            None => ("file:///", trimmed),
        };
        let mut folder = String::from(prefix);
        for c in rest.chars() {
            match c {
                '\\' => folder.push('/'),
                '%' | ' ' | '#' | '?' => folder.push_str(&format!("%{:02X}", c as u32)),
                other => folder.push(other),
            }
        }
        folder
    };
    if !url.ends_with('/') {
        url.push('/');
    }
    Ok(url)
}

/// Resolve a manifest reference against a base URL: absolute URLs stay, `/x` is host-relative, anything else base-relative.
pub fn resolve_url(base: &str, reference: &str) -> String {
    if ["http://", "https://", "file://"].iter().any(|p| reference.starts_with(p)) {
        return reference.to_string();
    }
    if reference.starts_with('/') {
        let host_end = base.find("://").and_then(|scheme| base[scheme + 3..].find('/').map(|i| scheme + 3 + i));
        return format!("{}{reference}", host_end.map_or(base, |end| &base[..end]));
    }
    let without_query = base.split(['?', '#']).next().unwrap_or(base);
    let dir_end = without_query.rfind('/').map_or(0, |i| i + 1);
    if dir_end == 0 {
        format!("{without_query}/{reference}")
    } else {
        format!("{}{reference}", &without_query[..dir_end])
    }
}

/// `<objectsBase><sha[0:2]>/<sha>`; the base gets its trailing `/` when missing.
pub fn object_path(objects_base: &str, sha256: &str) -> String {
    let base = if objects_base.ends_with('/') { objects_base.to_string() } else { format!("{objects_base}/") };
    format!("{base}{}/{sha256}", sha256.get(..2).unwrap_or(sha256))
}

/// Group files by content, in first-seen order; the first entry of a group decides its size.
pub fn group_objects(files: &[ManifestFile]) -> Vec<ObjectFetch> {
    let mut groups: Vec<ObjectFetch> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for file in files {
        let at = *index.entry(file.sha256.as_str()).or_insert_with(|| {
            groups.push(ObjectFetch { sha256: file.sha256.clone(), size: file.size, paths: Vec::new() });
            groups.len() - 1
        });
        groups[at].paths.push(file.path.clone());
    }
    groups
}

/// Semver when both sides are semver, else numeric core with optional pre-release prefix (`beta-1.0.0 < 1.0.0`) and suffix.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    if let (Ok(x), Ok(y)) =
        (Version::parse(a.trim_start_matches(['v', 'V'])), Version::parse(b.trim_start_matches(['v', 'V'])))
    {
        return x.cmp_precedence(&y);
    }
    let Some(pa) = parse_version(a) else {
        return match parse_version(b) {
            Some(_) => Ordering::Less,
            None => a.cmp(b),
        };
    };
    let Some(pb) = parse_version(b) else {
        return Ordering::Greater;
    };
    let major_a = pa.numbers.first().copied().unwrap_or(0);
    let major_b = pb.numbers.first().copied().unwrap_or(0);
    if major_a != major_b {
        return major_a.cmp(&major_b);
    }
    match (pa.prefix, pb.prefix) {
        (None, Some(_)) => return Ordering::Greater,
        (Some(_), None) => return Ordering::Less,
        (Some(xa), Some(xb)) => {
            let ord = cmp_ascii_ignore_case(xa, xb);
            if ord != Ordering::Equal {
                return ord;
            }
        }
        (None, None) => {}
    }
    for i in 1..pa.numbers.len().max(pb.numbers.len()) {
        let x = pa.numbers.get(i).copied().unwrap_or(0);
        let y = pb.numbers.get(i).copied().unwrap_or(0);
        if x != y {
            return x.cmp(&y);
        }
    }
    match (pa.suffix.is_empty(), pb.suffix.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => pa.suffix.cmp(pb.suffix),
    }
}

/// True for numeric versions (`1`, `1.2`, `v1.2.3-beta`) and prefixed pre-releases (`beta-1.0.0`, `alpha-1.0.0`, `rc-1.0.0`).
pub fn is_valid_version(version: &str) -> bool {
    parse_version(version).is_some()
}

struct ParsedVersion<'a> {
    prefix: Option<&'a str>,
    numbers: Vec<u64>,
    suffix: &'a str,
}

fn parse_version(version: &str) -> Option<ParsedVersion<'_>> {
    if !is_safe_segment(version) || version.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }
    let (prefix, mut rest) = if version.starts_with(['v', 'V'])
        && version.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
    {
        (None, &version[1..])
    } else if let Some((pfx, after)) = version.split_once('-') {
        if !pfx.is_empty()
            && pfx.bytes().all(|b| b.is_ascii_alphabetic())
            && after.as_bytes().first().is_some_and(u8::is_ascii_digit)
        {
            (Some(pfx), after)
        } else if version.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            (None, version)
        } else {
            return None;
        }
    } else if version.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        (None, version)
    } else {
        return None;
    };

    let mut numbers = Vec::new();
    while rest.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        numbers.push(rest[..digits].parse().unwrap_or(u64::MAX));
        rest = &rest[digits..];
        match rest.strip_prefix('.') {
            Some(after) if after.as_bytes().first().is_some_and(u8::is_ascii_digit) => rest = after,
            Some(_) => return None,
            None => break,
        }
    }
    if numbers.is_empty() || matches!(rest, "-" | "+") {
        return None;
    }
    Some(ParsedVersion { prefix, numbers, suffix: rest })
}

fn cmp_ascii_ignore_case(a: &str, b: &str) -> Ordering {
    a.bytes().map(|c| c.to_ascii_lowercase()).cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
}
