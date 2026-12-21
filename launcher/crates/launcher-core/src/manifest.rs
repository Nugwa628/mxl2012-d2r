//! Release manifest v3 parsing and validation (spec 5).

use std::collections::HashSet;

use serde_json::Value;

use crate::brand::{is_safe_segment, is_sha256_hex, Brand};
use crate::channel::is_valid_version;
use crate::error::{Error, Result};
use crate::launch::is_player_data_path;
use crate::platform::platform_key;
use crate::types::{LauncherEntry, ManifestFile, ReleaseManifest, VerifyManifestReport, RULES_D2R, SCHEMA_VERSION};

const CLIENT_PREFIX: &str = "client/";
const MODS_PREFIX: &str = "client/mods/";
const BINARY_EXTENSIONS: &[&str] = &[".dll", ".exe", ".so", ".dylib"];

enum Problem {
    Schema(u32),
    Product(String),
    Path(String),
    Forbidden(String),
    Other(String),
}

impl Problem {
    fn message(&self, brand: &Brand) -> String {
        match self {
            Problem::Schema(found) => {
                format!("unsupported schema version {found} (this launcher reads {SCHEMA_VERSION})")
            }
            Problem::Product(found) => {
                format!("the manifest is for product '{found}', this launcher is for '{}'", brand.product_id)
            }
            Problem::Path(m) | Problem::Forbidden(m) | Problem::Other(m) => m.clone(),
        }
    }

    fn into_error(self, manifest: &ReleaseManifest, brand: &Brand) -> Error {
        match self {
            Problem::Schema(found) => Error::SchemaVersion {
                found,
                expected: SCHEMA_VERSION,
                launcher: usable_launcher_entry(manifest.launcher.get(platform_key())),
            },
            Problem::Product(found) => Error::ProductMismatch { found, expected: brand.product_id.clone() },
            Problem::Path(m) => Error::UnsafePath(m),
            Problem::Forbidden(m) => Error::ForbiddenContent(m),
            Problem::Other(m) => Error::Manifest(m),
        }
    }
}

/// Parse and fully validate: schema version, product, safe paths, hashes, counts, forbidden content, launch block.
pub fn parse_manifest(bytes: &[u8], brand: &Brand) -> Result<ReleaseManifest> {
    let value: Value = serde_json::from_slice(bytes).map_err(|e| Error::Manifest(format!("not valid JSON: {e}")))?;
    peek_schema(&value, brand)?;
    let manifest = deserialize(value)?;
    validate_manifest(&manifest, brand)?;
    Ok(manifest)
}

/// Validate an already parsed manifest.
pub fn validate_manifest(manifest: &ReleaseManifest, brand: &Brand) -> Result<()> {
    match collect_problems(manifest, brand).into_iter().next() {
        Some(problem) => Err(problem.into_error(manifest, brand)),
        None => Ok(()),
    }
}

/// Like `parse_manifest` but collects every problem (the `check-manifest` command).
pub fn check_manifest(bytes: &[u8], brand: &Brand) -> Result<VerifyManifestReport> {
    let value: Value = serde_json::from_slice(bytes).map_err(|e| Error::Manifest(format!("not valid JSON: {e}")))?;
    let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    match schema_version(&value)? {
        SCHEMA_VERSION => {}
        found => {
            return Ok(VerifyManifestReport {
                product: text("product"),
                version: text("version"),
                problems: vec![Problem::Schema(found).message(brand)],
                ..Default::default()
            });
        }
    }
    let manifest = deserialize(value)?;
    let problems = collect_problems(&manifest, brand).iter().map(|p| p.message(brand)).collect();
    Ok(VerifyManifestReport {
        product: manifest.product,
        version: manifest.version,
        complete: manifest.complete,
        file_count: manifest.file_count,
        total_size: manifest.total_size,
        problems,
    })
}

/// Port of `SafeRelativePath`: relative, `/` separators, safe segments, starts with `client/`.
pub fn validate_relative_path(path: &str) -> Result<()> {
    match path_reason(path, true) {
        Some(reason) => Err(Error::UnsafePath(format!("'{path}': {reason}"))),
        None => Ok(()),
    }
}

/// The same rules for a site-relative path (objects, archive, launcher, channel manifest): no `client/` prefix needed.
pub fn validate_site_path(path: &str) -> Result<()> {
    match path_reason(path, false) {
        Some(reason) => Err(Error::UnsafePath(format!("'{path}': {reason}"))),
        None => Ok(()),
    }
}

/// A manifest with `complete: false` installs only from a channel other than `stable`.
pub fn installable_from_channel(manifest: &ReleaseManifest, channel: &str) -> bool {
    manifest.complete || channel != "stable"
}

fn path_reason(path: &str, client_only: bool) -> Option<String> {
    if path.is_empty() {
        return Some("empty path".to_string());
    }
    if path.contains('\\') {
        return Some("backslash separator".to_string());
    }
    if !client_only && path.contains('%') {
        return Some("percent-encoding is not allowed in site paths".to_string());
    }
    for segment in path.split('/') {
        if !is_safe_segment(segment) || is_padded_device_name(segment) {
            return Some(format!("segment '{segment}' is not allowed"));
        }
    }
    if client_only && !path.starts_with(CLIENT_PREFIX) {
        return Some("must be under client/".to_string());
    }
    None
}

/// Windows also treats `CON .txt` as the device.
fn is_padded_device_name(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or(segment).trim_end_matches(' ').to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

fn schema_version(value: &Value) -> Result<u32> {
    let object = value.as_object().ok_or_else(|| Error::Manifest("the manifest is not a JSON object".to_string()))?;
    object
        .get("schemaVersion")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| Error::Manifest("schemaVersion is missing or not a number".to_string()))
}

/// A wrong schema keeps the launcher entry (when it belongs to this product and is usable) so a self-update is still offered.
fn peek_schema(value: &Value, brand: &Brand) -> Result<()> {
    let found = schema_version(value)?;
    if found == SCHEMA_VERSION {
        return Ok(());
    }
    let launcher = extract_schema_launcher(value, brand)?;
    Err(Error::SchemaVersion { found, expected: SCHEMA_VERSION, launcher })
}

pub(crate) fn extract_schema_launcher(value: &Value, brand: &Brand) -> Result<Option<Box<LauncherEntry>>> {
    match value.get("product").and_then(Value::as_str) {
        Some(product) if product != brand.product_id => {
            return Err(Error::ProductMismatch { found: product.to_string(), expected: brand.product_id.clone() });
        }
        Some(_) => {}
        None => return Ok(None),
    }
    let entry = value
        .get("launcher")
        .and_then(|l| l.get(platform_key()))
        .and_then(|e| serde_json::from_value::<LauncherEntry>(e.clone()).ok());
    Ok(usable_launcher_entry(entry.as_ref()))
}

pub(crate) fn usable_launcher_entry(entry: Option<&LauncherEntry>) -> Option<Box<LauncherEntry>> {
    entry.filter(|e| launcher_entry_problem(e).is_none()).map(|e| Box::new(e.clone()))
}

fn deserialize(value: Value) -> Result<ReleaseManifest> {
    serde_json::from_value(value).map_err(|e| Error::Manifest(e.to_string()))
}

pub(crate) fn launcher_entry_problem(entry: &LauncherEntry) -> Option<String> {
    if !crate::selfupdate::is_valid_launcher_version(&entry.version) || !is_safe_segment(&entry.version) {
        return Some(format!("version '{}' is not a valid semver launcher version", entry.version));
    }
    if let Some(reason) = path_reason(&entry.path, false) {
        return Some(format!("path '{}': {reason}", entry.path));
    }
    if !is_sha256_hex(&entry.sha256) {
        return Some("sha256 must be 64 lower-case hex characters".to_string());
    }
    None
}

fn collect_problems(manifest: &ReleaseManifest, brand: &Brand) -> Vec<Problem> {
    if manifest.schema_version != SCHEMA_VERSION {
        return vec![Problem::Schema(manifest.schema_version)];
    }
    let mut out = Vec::new();
    if manifest.product != brand.product_id {
        out.push(Problem::Product(manifest.product.clone()));
        return out;
    }
    if manifest.name.trim().is_empty() || manifest.name.chars().any(char::is_control) {
        out.push(Problem::Other("name must be non-empty text without control characters".to_string()));
    }
    if !is_valid_version(&manifest.version) || !is_safe_segment(&manifest.version) {
        out.push(Problem::Other(format!("version '{}' is not a valid release version", manifest.version)));
    }
    if let Some(min) = &manifest.launcher_min {
        if !is_valid_version(min) {
            out.push(Problem::Other(format!("launcherMin '{min}' is not a version")));
        }
    }
    let objects_base = manifest.objects_base.trim_end_matches('/');
    if objects_base.is_empty() {
        out.push(Problem::Other("objectsBase is required".to_string()));
    } else if let Some(reason) = path_reason(objects_base, false) {
        out.push(Problem::Path(format!("objectsBase '{}': {reason}", manifest.objects_base)));
    }
    if manifest.launch.rules != RULES_D2R {
        out.push(Problem::Other(format!("launch.rules must be \"{RULES_D2R}\", found \"{}\"", manifest.launch.rules)));
    }
    component_problems(manifest, brand, &mut out);
    file_problems(manifest, brand, &mut out);
    empty_dir_problems(manifest, brand, &mut out);
    if let Some(archive) = &manifest.archive {
        if !is_safe_segment(&archive.name) {
            out.push(Problem::Path(format!("archive name '{}' is not a safe file name", archive.name)));
        }
        if let Some(reason) = path_reason(&archive.path, false) {
            out.push(Problem::Path(format!("archive path '{}': {reason}", archive.path)));
        }
        if !is_sha256_hex(&archive.sha256) {
            out.push(Problem::Other("archive sha256 must be 64 lower-case hex characters".to_string()));
        }
    }
    for (platform, entry) in &manifest.launcher {
        if !is_safe_segment(platform) {
            out.push(Problem::Other(format!("launcher platform key '{platform}' is not valid")));
        }
        if let Some(problem) = launcher_entry_problem(entry) {
            let kind = if path_reason(&entry.path, false).is_some() { Problem::Path } else { Problem::Other };
            out.push(kind(format!("launcher[{platform}]: {problem}")));
        }
    }
    out
}

fn component_problems(manifest: &ReleaseManifest, brand: &Brand, out: &mut Vec<Problem>) {
    let components = &manifest.components;
    for (what, path) in [("client exe", &components.client.exe), ("server exe", &components.server.exe)] {
        match validate_relative_path(path) {
            Err(e) => out.push(Problem::Path(format!("components {what}: {e}"))),
            Ok(()) => {
                if let Some(reason) = path_forbidden(path, brand) {
                    out.push(Problem::Forbidden(format!("components {what} '{path}': {reason}")));
                }
            }
        }
    }
    for module in &components.mods {
        if !is_safe_segment(&module.id) {
            out.push(Problem::Other(format!("mod id '{}' is not a safe name", module.id)));
        }
        match validate_relative_path(&module.dir) {
            Err(e) => out.push(Problem::Path(format!("mod '{}' dir: {e}", module.id))),
            Ok(()) => {
                if let Some(reason) = path_forbidden(&module.dir, brand) {
                    out.push(Problem::Forbidden(format!("mod '{}' dir '{}': {reason}", module.id, module.dir)));
                }
            }
        }
    }
}

fn file_problems(manifest: &ReleaseManifest, brand: &Brand, out: &mut Vec<Problem>) {
    let mut seen = HashSet::new();
    let mut total = Some(0u64);
    for file in &manifest.files {
        total = total.and_then(|t| t.checked_add(file.size));
        if let Err(e) = validate_relative_path(&file.path) {
            out.push(Problem::Path(e.to_string().trim_start_matches("unsafe path: ").to_string()));
            continue;
        }
        if !is_sha256_hex(&file.sha256) {
            out.push(Problem::Other(format!("{}: sha256 must be 64 lower-case hex characters", file.path)));
        }
        if !seen.insert(file.path.to_lowercase()) {
            out.push(Problem::Other(format!("duplicate path {}", file.path)));
        }
        if let Some(reason) = file_forbidden(file, brand) {
            out.push(Problem::Forbidden(format!("{}: {reason}", file.path)));
        }
    }
    let ancestors: HashSet<String> =
        manifest.files.iter().flat_map(|f| ancestor_dirs(&f.path.to_lowercase())).collect();
    for file in &manifest.files {
        if ancestors.contains(&file.path.to_lowercase()) {
            out.push(Problem::Other(format!("{} is both a file and a folder", file.path)));
        }
    }
    if manifest.file_count != manifest.files.len() as u64 {
        out.push(Problem::Other(format!(
            "fileCount {} does not match {} listed files",
            manifest.file_count,
            manifest.files.len()
        )));
    }
    match total {
        Some(sum) if sum == manifest.total_size => {}
        Some(sum) => out
            .push(Problem::Other(format!("totalSize {} does not match the listed files ({sum})", manifest.total_size))),
        None => out.push(Problem::Other("the listed file sizes overflow".to_string())),
    }
}

fn empty_dir_problems(manifest: &ReleaseManifest, brand: &Brand, out: &mut Vec<Problem>) {
    let files: HashSet<String> = manifest.files.iter().map(|f| f.path.to_lowercase()).collect();
    let file_ancestors: HashSet<String> =
        manifest.files.iter().flat_map(|f| ancestor_dirs(&f.path.to_lowercase())).collect();
    let mut seen = HashSet::new();
    for dir in &manifest.empty_dirs {
        if let Err(e) = validate_relative_path(dir) {
            out.push(Problem::Path(format!("emptyDirs: {e}")));
            continue;
        }
        let lower = dir.to_lowercase();
        if !seen.insert(lower.clone()) {
            out.push(Problem::Other(format!("duplicate emptyDirs entry {dir}")));
        }
        if let Some(reason) = path_forbidden(dir, brand) {
            out.push(Problem::Forbidden(format!("emptyDirs {dir}: {reason}")));
        }
        if files.contains(&lower) {
            out.push(Problem::Other(format!("emptyDirs entry {dir} is also a file")));
        }
        if file_ancestors.contains(&lower) {
            out.push(Problem::Other(format!("emptyDirs entry {dir} contains files")));
        }
        if ancestor_dirs(&lower).iter().any(|parent| files.contains(parent)) {
            out.push(Problem::Other(format!("emptyDirs entry {dir} lies inside a file")));
        }
    }
}

/// Every proper parent folder of a path, outermost first, not including `client` alone.
fn ancestor_dirs(path: &str) -> Vec<String> {
    path.match_indices('/').map(|(i, _)| path[..i].to_string()).collect()
}

/// Reasons that apply to files and folders alike: player data, `mods-state.json`, loader folders.
fn path_forbidden(path: &str, brand: &Brand) -> Option<String> {
    if is_player_data_path(path, brand) {
        return Some("player data is never shipped".to_string());
    }
    for segment in path.split('/') {
        let lower = segment.to_ascii_lowercase();
        if lower == "mods-state.json" {
            return Some("mods-state.json is player data".to_string());
        }
        if lower == "openloader" || lower == "d2rloader" || lower.starts_with("openloader") {
            return Some(format!("the loader folder '{segment}' is never shipped"));
        }
    }
    None
}

fn file_forbidden(file: &ManifestFile, brand: &Brand) -> Option<String> {
    if let Some(reason) = path_forbidden(&file.path, brand) {
        return Some(reason);
    }
    let lower = file.path.to_ascii_lowercase();
    if lower.starts_with(MODS_PREFIX) && BINARY_EXTENSIONS.iter().any(|ext| lower.ends_with(ext)) {
        return Some("a mod package must not ship binaries".to_string());
    }
    if lower.ends_with(".dll")
        && !brand.allowed_dlls.iter().any(|dll| dll.path.eq_ignore_ascii_case(&file.path) && dll.sha256 == file.sha256)
    {
        return Some("this DLL is not on the allow-list (path and sha256)".to_string());
    }
    None
}
